use crate::column::Column;
use crate::world::{MAX_Y, MIN_Y};

pub trait Generator: Send + Sync + 'static {
    fn column(&self, seed: u64, position: [i32; 2]) -> Column;

    fn spawn(&self, _seed: u64) -> [i32; 3] {
        [0, MAX_Y + 1, 0]
    }

    fn version(&self) -> u32 {
        0
    }
}

#[derive(Clone, Debug)]
pub struct FlatGenerator {
    air: u32,
    top: i32,
    column: Column,
}

impl FlatGenerator {
    #[must_use]
    pub fn new(air: u32, layers: &[u32]) -> Self {
        let mut column = Column::empty(air);
        let mut top = MIN_Y;
        for (y, block) in (MIN_Y..=MAX_Y).zip(layers) {
            top = y + 1;
            for local in 0..256 {
                column.set([local >> 4, y, local & 15], *block);
            }
        }
        Self {
            air,
            top,
            column: column.encoded(),
        }
    }
}

impl Generator for FlatGenerator {
    fn column(&self, _seed: u64, [x, z]: [i32; 2]) -> Column {
        if x.checked_mul(16).is_none() || z.checked_mul(16).is_none() {
            return Column::empty(self.air);
        }
        self.column.clone()
    }

    fn spawn(&self, _seed: u64) -> [i32; 3] {
        [0, self.top, 0]
    }
}
