use serde::Deserialize;
use xo_player::{Combat, Control, HARM_PER_BLOCK, Module, Setup, SetupError};

const GENTLE_FALL: f32 = 4.0;
const DEFAULT_OPTIONS: &str = include_str!("../data/combat.toml");

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    safe_fall: f32,
    fall_damage: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            safe_fall: GENTLE_FALL,
            fall_damage: HARM_PER_BLOCK,
        }
    }
}

#[derive(Debug, Default)]
pub struct Fighting {
    rules: Combat,
}

#[must_use]
pub fn module() -> Fighting {
    Fighting::default()
}

impl Fighting {
    fn read_options(&mut self, level: &Control<'_, Self>) {
        let options = level
            .options::<Options>()
            .map_or_else(Options::default, |options| *options);
        self.rules = Combat::default().falls(options.safe_fall, options.fall_damage);
    }
}

impl Module for Fighting {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options::<Options>("combat", DEFAULT_OPTIONS)
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.read_options(level);
        level.set_combat(self.rules);
    }

    fn reloaded(&mut self, level: &mut Control<'_, Self>) {
        let is_ours = level.combat() == Some(self.rules);
        self.read_options(level);
        if is_ours {
            level.set_combat(self.rules);
        }
    }
}
