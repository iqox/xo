use std::collections::BTreeMap;

use bytes::BytesMut;
use xo_binary::Writer;
use xo_protocol::{LevelChunk, PLAINS_BIOME, SUB_CHUNKS_PER_COLUMN};

use crate::sub_chunk::{BLOCKS_PER_SUB_CHUNK, write_sub_chunk};

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;
pub const PLATFORM_Y: i32 = 63;
pub const PLATFORM_CHUNK_RADIUS: i32 = 1;
pub const MAX_EDITED_BLOCKS: usize = 65_536;

const REPEAT_PREVIOUS_BIOMES: u8 = 0xff;
const NETWORK_FLAG: u8 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WorldError {
    #[error("block position {0:?} is outside the world height")]
    OutOfBounds([i32; 3]),
    #[error("more than {MAX_EDITED_BLOCKS} edited blocks")]
    TooManyEdits,
}

#[derive(Clone, Debug)]
pub struct World {
    air: u32,
    floor: u32,
    edits: BTreeMap<[i32; 2], BTreeMap<[i32; 3], u32>>,
    edited: usize,
}

impl World {
    #[must_use]
    pub fn flat(air: u32, floor: u32) -> Self {
        Self {
            air,
            floor,
            edits: BTreeMap::new(),
            edited: 0,
        }
    }

    #[must_use]
    pub fn air(&self) -> u32 {
        self.air
    }

    #[must_use]
    pub fn block(&self, position: [i32; 3]) -> u32 {
        self.edits
            .get(&column_of(position))
            .and_then(|column| column.get(&position))
            .copied()
            .unwrap_or_else(|| self.generated(position))
    }

    pub fn set(&mut self, position: [i32; 3], block: u32) -> Result<(), WorldError> {
        if !(MIN_Y..=MAX_Y).contains(&position[1]) {
            return Err(WorldError::OutOfBounds(position));
        }
        let generated = self.generated(position);
        let key = column_of(position);
        if block == generated {
            if let Some(column) = self.edits.get_mut(&key) {
                if column.remove(&position).is_some() {
                    self.edited -= 1;
                }
                if column.is_empty() {
                    self.edits.remove(&key);
                }
            }
            return Ok(());
        }
        let column = self.edits.entry(key).or_default();
        if !column.contains_key(&position) {
            if self.edited >= MAX_EDITED_BLOCKS {
                if column.is_empty() {
                    self.edits.remove(&key);
                }
                return Err(WorldError::TooManyEdits);
            }
            self.edited += 1;
        }
        column.insert(position, block);
        Ok(())
    }

    #[must_use]
    pub fn column(&self, x: i32, z: i32) -> LevelChunk {
        let sub_chunks: Vec<Option<Vec<u32>>> = (0..SUB_CHUNKS_PER_COLUMN)
            .map(|index| self.sub_chunk_blocks(x, z, index))
            .collect();
        let count = sub_chunks
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |index| index + 1);
        let mut payload = BytesMut::new();
        let mut writer = Writer::new(&mut payload);
        for (index, blocks) in sub_chunks.iter().take(count).enumerate() {
            let air = [self.air];
            let blocks = blocks.as_deref().unwrap_or(&air);
            let index = i8::try_from(index as i32 + (MIN_Y >> 4)).unwrap_or(0);
            write_sub_chunk(&mut writer, index, blocks);
        }
        writer.write_u8(NETWORK_FLAG);
        writer.write_var_i32(PLAINS_BIOME);
        for _ in 1..SUB_CHUNKS_PER_COLUMN {
            writer.write_u8(REPEAT_PREVIOUS_BIOMES);
        }
        writer.write_u8(0);
        LevelChunk {
            x,
            z,
            sub_chunk_count: u32::try_from(count).unwrap_or(0),
            payload: payload.freeze(),
        }
    }

    fn generated(&self, [x, y, z]: [i32; 3]) -> u32 {
        let on_platform = y == PLATFORM_Y
            && (-PLATFORM_CHUNK_RADIUS..=PLATFORM_CHUNK_RADIUS).contains(&(x >> 4))
            && (-PLATFORM_CHUNK_RADIUS..=PLATFORM_CHUNK_RADIUS).contains(&(z >> 4));
        if on_platform { self.floor } else { self.air }
    }

    fn sub_chunk_blocks(&self, chunk_x: i32, chunk_z: i32, index: usize) -> Option<Vec<u32>> {
        let base_y = MIN_Y + 16 * i32::try_from(index).ok()?;
        let edited = self.edits.get(&[chunk_x, chunk_z]).is_some_and(|column| {
            column
                .keys()
                .any(|position| (base_y..base_y + 16).contains(&position[1]))
        });
        let platform = (base_y..base_y + 16).contains(&PLATFORM_Y)
            && (-PLATFORM_CHUNK_RADIUS..=PLATFORM_CHUNK_RADIUS).contains(&chunk_x)
            && (-PLATFORM_CHUNK_RADIUS..=PLATFORM_CHUNK_RADIUS).contains(&chunk_z);
        if !edited && !platform {
            return None;
        }
        let mut blocks = vec![self.air; BLOCKS_PER_SUB_CHUNK];
        let mut any_solid = false;
        for (slot, block) in blocks.iter_mut().enumerate() {
            let local = i32::try_from(slot).ok()?;
            let position = [
                (chunk_x << 4) + (local >> 8),
                base_y + (local & 0xf),
                (chunk_z << 4) + ((local >> 4) & 0xf),
            ];
            *block = self.block(position);
            any_solid |= *block != self.air;
        }
        any_solid.then_some(blocks)
    }
}

fn column_of([x, _, z]: [i32; 3]) -> [i32; 2] {
    [x >> 4, z >> 4]
}
