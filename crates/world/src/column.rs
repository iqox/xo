use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use bytes::BytesMut;
use xo_binary::Writer;
use xo_nbt::NbtTag;
use xo_protocol::{LevelChunk, PLAINS_BIOME, SUB_CHUNKS_PER_COLUMN};

use crate::biomes::Biomes;
use crate::block_data::{BlockData, placed_at, visible_block_data};
use crate::block_set::BlockSet;
use crate::sub_chunk::{BLOCKS_PER_SUB_CHUNK, PlacedBlock, SUB_CHUNK_VERSION, SubChunk};
use crate::world::{MAX_Y, MIN_Y};

#[derive(Clone, Debug)]
pub struct Column {
    pub(crate) air: u32,
    pub(crate) sub_chunks: [Option<Arc<SubChunk>>; SUB_CHUNKS_PER_COLUMN],
    pub(crate) second_layer: [Option<Arc<SubChunk>>; SUB_CHUNKS_PER_COLUMN],
    pub(crate) biomes: Biomes,
    pub(crate) block_data: BlockData,
    pub(crate) entities: Vec<Arc<NbtTag>>,
    pub(crate) pending: BTreeSet<[i32; 3]>,
    unconnected: Vec<[i32; 3]>,
    protected: bool,
    packet: OnceLock<LevelChunk>,
    holders: OnceLock<(BlockSet, u32)>,
}

impl Column {
    #[must_use]
    pub fn empty(air: u32) -> Self {
        Self {
            air,
            sub_chunks: [const { None }; SUB_CHUNKS_PER_COLUMN],
            second_layer: [const { None }; SUB_CHUNKS_PER_COLUMN],
            biomes: Biomes::plains(),
            block_data: BlockData::default(),
            entities: Vec::new(),
            pending: BTreeSet::new(),
            unconnected: Vec::new(),
            protected: false,
            packet: OnceLock::new(),
            holders: OnceLock::new(),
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

    #[must_use]
    pub fn second_layer(&self, position: [i32; 3]) -> Option<u32> {
        let (index, slot) = locate(position)?;
        Some(self.second_layer[index].as_ref()?.block(slot))
    }

    #[must_use]
    pub fn biome(&self, position: [i32; 3]) -> u32 {
        locate(position)
            .map(|(index, slot)| self.biomes.get(index, slot))
            .unwrap_or_else(|| PLAINS_BIOME.cast_unsigned())
    }

    pub fn set_biome(&mut self, position: [i32; 3], biome: u32) -> bool {
        if i32::try_from(biome).is_err() {
            return false;
        }
        let Some((index, slot)) = locate(position) else {
            return false;
        };
        if !self.biomes.set(index, slot, biome) {
            return false;
        }
        self.packet = OnceLock::new();
        true
    }

    pub fn paint_biomes(&mut self, biome_at: impl Fn([i32; 2]) -> u32) -> bool {
        let squares = (0..16).flat_map(|x| (0..16).map(move |z| [x, z]));
        let biomes: Vec<u32> = squares.map(biome_at).collect();
        if biomes.iter().any(|biome| i32::try_from(*biome).is_err()) {
            return false;
        }
        self.biomes.paint(&biomes);
        self.packet = OnceLock::new();
        true
    }

    #[must_use]
    pub fn unknown_blocks(&self) -> BTreeSet<&str> {
        let layers = self.sub_chunks.iter().chain(&self.second_layer).flatten();
        let placed = layers.flat_map(|layer| layer.palette()).flatten();
        let unknown = placed.filter_map(|placed| placed.unknown.as_ref());
        unknown.map(|state| state.name.as_str()).collect()
    }

    #[must_use]
    pub fn highest_block(&self, x: i32, z: i32) -> Option<i32> {
        (MIN_Y..=MAX_Y)
            .rev()
            .find(|y| self.block([x, *y, z]) != self.air)
    }

    #[must_use]
    pub fn block_data(&self, position: [i32; 3]) -> Option<&Arc<NbtTag>> {
        self.block_data.get(position)
    }

    pub(crate) fn all_block_data(&self) -> impl Iterator<Item = (&[i32; 3], &Arc<NbtTag>)> {
        self.block_data.iter()
    }

    pub(crate) fn set_block_data(&mut self, position: [i32; 3], data: NbtTag) -> bool {
        let Some(data) = placed_at(data, position) else {
            return false;
        };
        let visible = visible_block_data(&data);
        let previous = self.block_data.insert(position, data);
        if previous.is_none_or(|previous| visible_block_data(&previous) != visible) {
            self.packet = OnceLock::new();
        }
        true
    }

    pub(crate) fn clear_block_data(&mut self, position: [i32; 3]) -> bool {
        if self.block_data.remove(position).is_none() {
            return false;
        }
        self.packet = OnceLock::new();
        true
    }

    #[must_use]
    pub fn entities(&self) -> &[Arc<NbtTag>] {
        &self.entities
    }

    pub(crate) fn set_entities(&mut self, entities: Vec<Arc<NbtTag>>) -> bool {
        if self.entities == entities {
            return false;
        }
        self.entities = entities;
        true
    }

    #[must_use]
    pub fn pending(&self) -> &BTreeSet<[i32; 3]> {
        &self.pending
    }

    pub(crate) fn set_pending(&mut self, pending: BTreeSet<[i32; 3]>) -> bool {
        let changed = self.pending != pending;
        self.pending = pending;
        changed
    }

    pub fn set(&mut self, position: [i32; 3], block: u32) -> bool {
        if self.block(position) == block {
            return false;
        }
        self.block_data.remove(position);
        self.set_state(position, block)
    }

    pub(crate) fn set_state(&mut self, position: [i32; 3], block: u32) -> bool {
        if self.block(position) == block {
            return false;
        }
        let covered = if block == self.air {
            self.uncover(position)
        } else {
            None
        };
        self.put(position, covered.unwrap_or_else(|| block.into()))
    }

    pub(crate) fn cover(&mut self, position: [i32; 3], block: u32) -> bool {
        if block == self.air {
            return self.drain(position).is_some();
        }
        if self.second_layer(position) == Some(block) {
            return false;
        }
        let Some((index, slot)) = locate(position) else {
            return false;
        };
        let layer =
            self.second_layer[index].get_or_insert_with(|| Arc::new(SubChunk::filled(self.air)));
        Arc::make_mut(layer).set(slot, block);
        self.packet = OnceLock::new();
        true
    }

    pub fn drain(&mut self, position: [i32; 3]) -> Option<u32> {
        self.uncover(position).map(|covered| covered.block)
    }

    fn uncover(&mut self, position: [i32; 3]) -> Option<PlacedBlock> {
        let (index, slot) = locate(position)?;
        let layer = self.second_layer[index].as_mut()?;
        let covered = layer.placed(slot).clone();
        if covered.block == self.air {
            return None;
        }
        Arc::make_mut(layer).set(slot, self.air);
        self.packet = OnceLock::new();
        Some(covered)
    }

    pub(crate) fn pick_blocks(
        &self,
        per_sub_chunk: u8,
        wanted: &BlockSet,
        next: &mut dyn FnMut() -> usize,
    ) -> Vec<([i32; 3], u32)> {
        let mut picked = Vec::new();
        let (known, holders) = self
            .holders
            .get_or_init(|| (wanted.clone(), self.sub_chunks_with(wanted)));
        let holders = if known.is_same(wanted) {
            *holders
        } else {
            self.sub_chunks_with(wanted)
        };
        if holders == 0 {
            return picked;
        }
        let bases = (MIN_Y..).step_by(16);
        for (index, (sub_chunk, base)) in self.sub_chunks.iter().zip(bases).enumerate() {
            let Some(sub_chunk) = sub_chunk.as_ref().filter(|_| holders >> index & 1 == 1) else {
                continue;
            };
            for _ in 0..per_sub_chunk {
                let slot = next() % BLOCKS_PER_SUB_CHUNK;
                let block = sub_chunk.block(slot);
                let [x, y, z] = [slot >> 8, slot & 15, slot >> 4 & 15]
                    .map(|axis| i32::try_from(axis).unwrap_or_default());
                if wanted.contains(block) {
                    picked.push(([x, base + y, z], block));
                }
            }
        }
        picked
    }

    fn sub_chunks_with(&self, wanted: &BlockSet) -> u32 {
        let holds = |sub_chunk: &Option<Arc<SubChunk>>| {
            let placed = sub_chunk.iter().flat_map(|sub_chunk| sub_chunk.palette());
            placed.flatten().any(|placed| wanted.contains(placed.block))
        };
        let found = self.sub_chunks.iter().map(holds).enumerate();
        found.fold(0, |all, (index, holds)| all | u32::from(holds) << index)
    }

    pub(crate) fn add_unconnected(&mut self, layer: &SubChunk, base: i32, completed: &[bool]) {
        if !completed.contains(&true) {
            return;
        }
        let blocks = (0..16).flat_map(|x| (0..256).map(move |rest| [x, rest & 15, rest >> 4]));
        let found = blocks.enumerate().filter_map(|(slot, [x, y, z])| {
            let is_completed = completed.get(layer.index(slot)).copied().unwrap_or(false);
            is_completed.then_some([x, base + y, z])
        });
        self.unconnected.extend(found);
    }

    pub fn take_unconnected(&mut self) -> Vec<[i32; 3]> {
        std::mem::take(&mut self.unconnected)
    }

    fn put(&mut self, position: [i32; 3], placed: PlacedBlock) -> bool {
        let Some((index, slot)) = locate(position) else {
            return false;
        };
        let sub_chunk = Arc::make_mut(
            self.sub_chunks[index].get_or_insert_with(|| Arc::new(SubChunk::filled(self.air))),
        );
        let is_air = placed.block == self.air;
        sub_chunk.set(slot, placed);
        if is_air && sub_chunk.is_filled_with(self.air) {
            self.sub_chunks[index] = None;
        }
        self.packet = OnceLock::new();
        self.holders = OnceLock::new();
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
            .zip(&self.second_layer)
            .rposition(|(first, second)| first.is_some() || second.is_some())
            .map_or(0, |index| index + 1);
        let mut payload = BytesMut::new();
        let mut writer = Writer::new(&mut payload);
        let empty = Arc::new(SubChunk::filled(self.air));
        let layers = self.sub_chunks.iter().zip(&self.second_layer);
        for ((first, second), index) in layers.take(count).zip(MIN_Y >> 4..) {
            writer.write_u8(SUB_CHUNK_VERSION);
            writer.write_u8(1 + u8::from(second.is_some()));
            writer.write_i8(i8::try_from(index).unwrap_or(0));
            first.as_ref().unwrap_or(&empty).write(&mut writer);
            if let Some(second) = second {
                second.write(&mut writer);
            }
        }
        self.biomes.write(&mut writer);
        writer.write_u8(0);
        self.block_data.write_visible(&mut writer);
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
