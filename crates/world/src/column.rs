use std::sync::{Arc, OnceLock};

use bytes::BytesMut;
use xo_binary::Writer;
use xo_protocol::{LevelChunk, PLAINS_BIOME, SUB_CHUNKS_PER_COLUMN};

use crate::sub_chunk::SubChunk;
use crate::world::{MAX_Y, MIN_Y};

pub(crate) const REPEAT_PREVIOUS_BIOMES: u8 = 0xff;
const NETWORK_FLAG: u8 = 1;

#[derive(Clone, Debug)]
pub struct Column {
    pub(crate) air: u32,
    pub(crate) sub_chunks: [Option<Arc<SubChunk>>; SUB_CHUNKS_PER_COLUMN],
    protected: bool,
    packet: OnceLock<LevelChunk>,
}

impl Column {
    #[must_use]
    pub fn empty(air: u32) -> Self {
        Self {
            air,
            sub_chunks: [const { None }; SUB_CHUNKS_PER_COLUMN],
            protected: false,
            packet: OnceLock::new(),
        }
    }

    #[must_use]
    pub fn protect(self) -> Self {
        Self {
            protected: true,
            ..self
        }
    }

    #[must_use]
    pub fn is_protected(&self) -> bool {
        self.protected
    }

    #[must_use]
    pub fn block(&self, position: [i32; 3]) -> u32 {
        locate(position)
            .and_then(|(index, slot)| Some(self.sub_chunks[index].as_ref()?.block(slot)))
            .unwrap_or(self.air)
    }

    pub fn set(&mut self, position: [i32; 3], block: u32) -> bool {
        let Some((index, slot)) = locate(position) else {
            return false;
        };
        if self.block(position) == block {
            return false;
        }
        let sub_chunk = Arc::make_mut(
            self.sub_chunks[index].get_or_insert_with(|| Arc::new(SubChunk::filled(self.air))),
        );
        sub_chunk.set(slot, block);
        if block == self.air && sub_chunk.is_filled_with(self.air) {
            self.sub_chunks[index] = None;
        }
        self.packet = OnceLock::new();
        true
    }

    #[must_use]
    pub fn packet(&self, x: i32, z: i32) -> LevelChunk {
        let packet = self.packet.get_or_init(|| self.encode());
        LevelChunk {
            x,
            z,
            ..packet.clone()
        }
    }

    pub(crate) fn encoded(self) -> Self {
        Self {
            packet: OnceLock::from(self.encode()),
            ..self
        }
    }

    fn encode(&self) -> LevelChunk {
        let count = self
            .sub_chunks
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |index| index + 1);
        let mut payload = BytesMut::new();
        let mut writer = Writer::new(&mut payload);
        let empty = Arc::new(SubChunk::filled(self.air));
        for (sub_chunk, index) in self.sub_chunks.iter().take(count).zip(MIN_Y >> 4..) {
            let sub_chunk = sub_chunk.as_ref().unwrap_or(&empty);
            sub_chunk.write(&mut writer, i8::try_from(index).unwrap_or(0));
        }
        writer.write_u8(NETWORK_FLAG);
        writer.write_var_i32(PLAINS_BIOME);
        for _ in 1..SUB_CHUNKS_PER_COLUMN {
            writer.write_u8(REPEAT_PREVIOUS_BIOMES);
        }
        writer.write_u8(0);
        LevelChunk {
            x: 0,
            z: 0,
            sub_chunk_count: u32::try_from(count).unwrap_or(0),
            payload: payload.freeze(),
        }
    }
}

fn locate([x, y, z]: [i32; 3]) -> Option<(usize, usize)> {
    if !(MIN_Y..=MAX_Y).contains(&y) {
        return None;
    }
    let index = usize::try_from((y - MIN_Y) >> 4).ok()?;
    let slot = usize::try_from((x & 15) << 8 | (z & 15) << 4 | (y & 15)).ok()?;
    Some((index, slot))
}
