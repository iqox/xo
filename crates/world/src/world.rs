use std::collections::{BTreeMap, BTreeSet};

use xo_protocol::LevelChunk;

use crate::column::Column;

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;
pub const FLOOR_Y: i32 = 63;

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
    floor: [u32; 2],
    columns: BTreeMap<[i32; 2], LoadedColumn>,
}

impl World {
    #[must_use]
    pub fn flat(air: u32, floor: [u32; 2]) -> Self {
        Self {
            air,
            floor,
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
        let loaded = self.columns.get(&column_of(position))?;
        Some(loaded.column.block(position))
    }

    pub fn set(&mut self, position: [i32; 3], block: u32) -> Result<(), WorldError> {
        if !(MIN_Y..=MAX_Y).contains(&position[1]) {
            return Err(WorldError::OutOfBounds(position));
        }
        let key = column_of(position);
        let loaded = self
            .columns
            .get_mut(&key)
            .ok_or(WorldError::NotLoaded(key))?;
        if loaded.column.is_protected() {
            return Err(WorldError::Protected(key));
        }
        if loaded.column.set(position, block) {
            loaded.revision += 1;
        }
        Ok(())
    }

    #[must_use]
    pub fn packet(&self, [x, z]: [i32; 2]) -> Option<LevelChunk> {
        Some(self.columns.get(&[x, z])?.column.packet(x, z))
    }

    #[must_use]
    pub fn floor(&self, chunk_x: i32, chunk_z: i32) -> u32 {
        let parity = usize::from((chunk_x ^ chunk_z) & 1 != 0);
        self.floor[parity]
    }

    #[must_use]
    pub fn generate(&self, [x, z]: [i32; 2]) -> Column {
        let mut column = Column::empty(self.air);
        if x.checked_mul(16).is_none() || z.checked_mul(16).is_none() {
            return column;
        }
        let floor = self.floor(x, z);
        for local in 0..256 {
            column.set([local >> 4, FLOOR_Y, local & 15], floor);
        }
        column
    }
}

fn column_of([x, _, z]: [i32; 3]) -> [i32; 2] {
    [x >> 4, z >> 4]
}
