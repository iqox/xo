use xo_player::{Combat, Control, Module};

#[derive(Debug)]
pub struct Fighting;

#[must_use]
pub fn module() -> Fighting {
    Fighting
}

impl Module for Fighting {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
    }
}
