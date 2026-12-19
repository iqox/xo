use std::collections::BTreeMap;

use xo_protocol::LevelChunk;

use crate::column::Column;

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 319;
pub const FLOOR_Y: i32 = 63;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WorldError {
    #[error("block position {0:?} is outside the world height")]
    OutOfBounds([i32; 3]),
}

#[derive(Clone, Debug)]
pub struct World {
    air: u32,
    floor: [u32; 2],
    edited: BTreeMap<[i32; 2], Column>,
}

impl World {
    #[must_use]
    pub fn flat(air: u32, floor: [u32; 2]) -> Self {
        Self {
            air,
            floor,
            edited: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn air(&self) -> u32 {
        self.air
    }

    #[must_use]
    pub fn block(&self, position: [i32; 3]) -> u32 {
        let [x, y, z] = position;
        match self.edited.get(&column_of(position)) {
            Some(column) => column.block(position),
            None if y == FLOOR_Y => self.floor(x >> 4, z >> 4),
            None => self.air,
        }
    }

    pub fn set(&mut self, position: [i32; 3], block: u32) -> Result<(), WorldError> {
        if !(MIN_Y..=MAX_Y).contains(&position[1]) {
            return Err(WorldError::OutOfBounds(position));
        }
        if self.block(position) == block {
            return Ok(());
        }
        let key = column_of(position);
        let mut column = match self.edited.remove(&key) {
            Some(column) => column,
            None => self.generate(key[0], key[1]),
        };
        column.set(position, block);
        self.edited.insert(key, column);
        Ok(())
    }

    #[must_use]
    pub fn column(&self, x: i32, z: i32) -> LevelChunk {
        match self.edited.get(&[x, z]) {
            Some(column) => column.packet(x, z),
            None => self.generate(x, z).packet(x, z),
        }
    }

    #[must_use]
    pub fn floor(&self, chunk_x: i32, chunk_z: i32) -> u32 {
        let parity = usize::from((chunk_x ^ chunk_z) & 1 != 0);
        self.floor[parity]
    }

    #[must_use]
    pub fn generate(&self, x: i32, z: i32) -> Column {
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
