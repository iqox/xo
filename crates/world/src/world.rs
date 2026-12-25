use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::LevelChunk;

use crate::block_set::BlockSet;
use crate::column::Column;

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WorldError {
    #[error("block position {0:?} is outside the world height")]
    OutOfBounds([i32; 3]),
    #[error("column {0:?} is not loaded")]
    NotLoaded([i32; 2]),
    #[error("column {0:?} is protected")]
    Protected([i32; 2]),
}

#[derive(Clone, Debug)]
struct LoadedColumn {
    column: Column,
    revision: u64,
    saved: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SavedColumn {
    pub position: [i32; 2],
    pub revision: u64,
}

#[derive(Clone, Debug)]
pub struct UnsavedColumn {
    pub position: [i32; 2],
    pub revision: u64,
    pub column: Column,
}

impl UnsavedColumn {
    #[must_use]
    pub fn saved(&self) -> SavedColumn {
        SavedColumn {
            position: self.position,
            revision: self.revision,
        }
    }
}

#[derive(Clone, Debug)]
pub struct World {
    air: u32,
    generated: Column,
    columns: BTreeMap<[i32; 2], LoadedColumn>,
}

impl World {
    #[must_use]
    pub fn flat(air: u32, layers: &[u32]) -> Self {
        let mut generated = Column::empty(air);
        for (y, block) in (MIN_Y..=MAX_Y).zip(layers) {
            for local in 0..256 {
                generated.set([local >> 4, y, local & 15], *block);
            }
        }
        Self {
            air,
            generated: generated.encoded(),
            columns: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn air(&self) -> u32 {
        self.air
    }

    #[must_use]
    pub fn is_loaded(&self, position: [i32; 2]) -> bool {
        self.columns.contains_key(&position)
    }

    #[must_use]
    pub fn loaded_columns(&self) -> usize {
        self.columns.len()
    }

    pub fn positions(&self) -> impl Iterator<Item = [i32; 2]> {
        self.columns.keys().copied()
    }

    #[must_use]
    pub fn is_editable(&self, position: [i32; 2]) -> bool {
        self.columns
            .get(&position)
            .is_some_and(|loaded| !loaded.column.is_protected())
    }

    pub fn load(&mut self, position: [i32; 2], column: Column) {
        self.columns.entry(position).or_insert(LoadedColumn {
            column,
            revision: 0,
            saved: 0,
        });
    }

    pub fn unload_unused(&mut self, used: &BTreeSet<[i32; 2]>) {
        self.columns
            .retain(|position, loaded| loaded.revision != loaded.saved || used.contains(position));
    }

    #[must_use]
    pub fn unsaved_columns(&self) -> Vec<UnsavedColumn> {
        self.columns
            .iter()
            .filter(|(_, loaded)| loaded.revision != loaded.saved)
            .map(|(position, loaded)| UnsavedColumn {
                position: *position,
                revision: loaded.revision,
                column: loaded.column.clone(),
            })
            .collect()
    }

    pub fn mark_saved(&mut self, saved: &[SavedColumn]) {
        for SavedColumn { position, revision } in saved {
            if let Some(loaded) = self.columns.get_mut(position) {
                loaded.saved = *revision;
            }
        }
    }

    #[must_use]
    pub fn block(&self, position: [i32; 3]) -> Option<u32> {
        let loaded = self.columns.get(&column_position(position))?;
        Some(loaded.column.block(position))
    }

    pub fn pick_blocks(
        &self,
        per_sub_chunk: u8,
        wanted: &BlockSet,
        limit: usize,
        next: &mut dyn FnMut() -> usize,
    ) -> Vec<([i32; 3], u32)> {
        let mut picked = Vec::new();
        if self.columns.is_empty() || wanted.is_empty() {
            return picked;
        }
        let first = next() % self.columns.len();
        let columns = self.columns.iter().skip(first);
        for ([x, z], loaded) in columns.chain(self.columns.iter().take(first)) {
            if loaded.column.is_protected() {
                continue;
            }
            let found = loaded.column.pick_blocks(per_sub_chunk, wanted, next);
            let found = found.into_iter().map(|([local_x, y, local_z], block)| {
                ([x << 4 | local_x, y, z << 4 | local_z], block)
            });
            picked.extend(found.take(limit - picked.len()));
            if picked.len() == limit {
                break;
            }
        }
        picked
    }

    #[must_use]
    pub fn column(&self, position: [i32; 2]) -> Option<&Column> {
        self.columns.get(&position).map(|loaded| &loaded.column)
    }

    #[must_use]
    pub fn second_layer(&self, position: [i32; 3]) -> Option<u32> {
        let loaded = self.columns.get(&column_position(position))?;
        loaded.column.second_layer(position)
    }

    pub fn take_unconnected(&mut self, [x, z]: [i32; 2]) -> Vec<[i32; 3]> {
        self.columns
            .get_mut(&[x, z])
            .map(|loaded| loaded.column.take_unconnected())
            .unwrap_or_default()
            .into_iter()
            .map(|[local_x, y, local_z]| [x << 4 | local_x, y, z << 4 | local_z])
            .collect()
    }

    pub fn set(&mut self, position: [i32; 3], block: u32) -> Result<(), WorldError> {
        self.edit(position, |column| column.set(position, block))
    }

    pub fn set_state(&mut self, position: [i32; 3], block: u32) -> Result<(), WorldError> {
        self.edit(position, |column| column.set_state(position, block))
    }

    #[must_use]
    pub fn block_data(&self, position: [i32; 3]) -> Option<&Arc<NbtTag>> {
        let loaded = self.columns.get(&column_position(position))?;
        loaded.column.block_data(position)
    }

    pub fn set_block_data(&mut self, position: [i32; 3], data: NbtTag) -> Result<(), WorldError> {
        self.edit(position, |column| column.set_block_data(position, data))
    }

    pub fn clear_block_data(&mut self, position: [i32; 3]) -> Result<(), WorldError> {
        self.edit(position, |column| column.clear_block_data(position))
    }

    #[must_use]
    pub fn entities(&self, position: [i32; 2]) -> &[Arc<NbtTag>] {
        self.columns
            .get(&position)
            .map_or(&[], |loaded| loaded.column.entities())
    }

    pub fn set_entities(
        &mut self,
        position: [i32; 2],
        entities: Vec<Arc<NbtTag>>,
    ) -> Result<(), WorldError> {
        self.edit_column(position, |column| column.set_entities(entities))
    }

    pub fn set_second_layer(&mut self, position: [i32; 3], block: u32) -> Result<(), WorldError> {
        self.edit(position, |column| column.cover(position, block))
    }

    pub fn drain(&mut self, position: [i32; 3]) -> Result<(), WorldError> {
        self.edit(position, |column| column.drain(position).is_some())
    }

    fn edit(
        &mut self,
        position: [i32; 3],
        change: impl FnOnce(&mut Column) -> bool,
    ) -> Result<(), WorldError> {
        if !(MIN_Y..=MAX_Y).contains(&position[1]) {
            return Err(WorldError::OutOfBounds(position));
        }
        self.edit_column(column_position(position), change)
    }

    fn edit_column(
        &mut self,
        key: [i32; 2],
        change: impl FnOnce(&mut Column) -> bool,
    ) -> Result<(), WorldError> {
        let loaded = self
            .columns
            .get_mut(&key)
            .ok_or(WorldError::NotLoaded(key))?;
        if loaded.column.is_protected() {
            return Err(WorldError::Protected(key));
        }
        if change(&mut loaded.column) {
            loaded.revision += 1;
        }
        Ok(())
    }

    #[must_use]
    pub fn packet(&self, [x, z]: [i32; 2]) -> Option<LevelChunk> {
        Some(self.columns.get(&[x, z])?.column.packet(x, z))
    }

    #[must_use]
    pub fn generate(&self, [x, z]: [i32; 2]) -> Column {
        if x.checked_mul(16).is_none() || z.checked_mul(16).is_none() {
            return Column::empty(self.air);
        }
        self.generated.clone()
    }
}

#[must_use]
pub fn column_position([x, _, z]: [i32; 3]) -> [i32; 2] {
    [x >> 4, z >> 4]
}
