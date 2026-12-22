use xo_protocol::BlockPalette;
use xo_world::World;

use crate::placement::is_replaceable;

#[derive(Clone, Copy, Debug)]
pub struct Terrain<'a> {
    pub world: &'a World,
    pub palette: &'a BlockPalette,
}

impl<'a> Terrain<'a> {
    #[must_use]
    pub fn block(&self, position: [i32; 3]) -> Option<u32> {
        self.world.block(position)
    }

    #[must_use]
    pub fn name_of(&self, block: u32) -> Option<&'a str> {
        self.palette.state(block).map(|state| state.name.as_str())
    }

    #[must_use]
    pub fn name_at(&self, position: [i32; 3]) -> Option<&'a str> {
        self.name_of(self.block(position)?)
    }

    #[must_use]
    pub fn is_replaceable(&self, position: [i32; 3]) -> bool {
        let block = self.block(position);
        block.is_some_and(|block| is_replaceable(self.palette, block))
    }
}
