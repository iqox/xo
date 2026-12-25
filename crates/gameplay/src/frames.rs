use xo_player::{Control, Module};

pub struct Frames;

#[must_use]
pub fn module() -> Frames {
    Frames
}

impl Module for Frames {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.open_frames();
    }
}
