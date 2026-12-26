use serde::Deserialize;
use xo_player::{
    Cause, Combat, Control, Damage, HARM_PER_BLOCK, Level, Module, PlayerId, Setup, SetupError,
    seconds,
};
use xo_protocol::Enchantment;

const GENTLE_FALL: f32 = 4.0;
const FIRE_PER_LEVEL: u64 = seconds(4);
const THORNS_PER_LEVEL: f64 = 0.15;
const MOST_THORNS: f64 = 4.0;
const THORNS: Cause = Cause::Other("thorns");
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

    fn hurt(&mut self, level: &mut Control<'_, Self>, id: PlayerId, damage: &Damage) {
        let Cause::Attack(attacker) = damage.cause else {
            return;
        };
        let weapon = damage.weapon.as_ref();
        let fire = weapon.map_or(0, |item| item.enchantment_level(Enchantment::FireAspect));
        if fire > 0
            && let Some(mut player) = level.player(id)
        {
            player.ignite(FIRE_PER_LEVEL * u64::from(fire));
        }
        let pricks = prick(level, id);
        if pricks > 0.0
            && let Some(mut player) = level.player(attacker)
        {
            player.hurt(pricks, THORNS);
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
fn prick(level: &mut Control<'_, Fighting>, id: PlayerId) -> f32 {
    let session = Level::player(level, id);
    let thorns = session.map_or([0; 4], |session| {
        let armour = session.inventory().armour();
        armour.map(|piece| piece.stack.enchantment_level(Enchantment::Thorns))
    });
    let mut pricks = 0.0;
    for piece in thorns.into_iter().filter(|piece| *piece > 0) {
        if level.roll() < f64::from(piece) * THORNS_PER_LEVEL {
            pricks += (level.roll() * MOST_THORNS).floor() as f32 + 1.0;
        }
    }
    pricks
}
