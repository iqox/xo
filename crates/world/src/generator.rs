use crate::column::Column;
use crate::world::{MAX_Y, MIN_Y};

pub trait Generator: Send + Sync + 'static {
    fn column(&self, seed: u64, position: [i32; 2]) -> Column;
}

#[derive(Clone, Debug)]
pub struct FlatGenerator {
    air: u32,
    column: Column,
}

impl FlatGenerator {
    #[must_use]
    pub fn new(air: u32, layers: &[u32]) -> Self {
        let mut column = Column::empty(air);
        for (y, block) in (MIN_Y..=MAX_Y).zip(layers) {
            for local in 0..256 {
                column.set([local >> 4, y, local & 15], *block);
            }
        }
        Self {
            air,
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
}
