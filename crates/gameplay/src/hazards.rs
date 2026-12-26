use xo_player::{Cause, Control, Effect, FULL_AIR, Level, Module, PlaySession, PlayerId, seconds};
use xo_protocol::{Enchantment, GameMode};

const HALF_WIDTH: f32 = 0.3;
const INSET: f32 = 0.001;
const UNDER_THE_FEET: f32 = 0.05;
const EYES_FROM_THE_TOP: f32 = 0.18;
const ASLEEP_HEIGHT: f32 = 0.2;
const TICKS_BETWEEN_HURTS: u8 = 10;
const TICKS_WITHOUT_AIR: u8 = 20;
const AIR_PER_TICK: u16 = 5;
const FLAMES: u64 = seconds(8);
const CONTACT: Cause = Cause::Other("cactus");
const DROWNING: Cause = Cause::Other("drowning");
const SUFFOCATION: Cause = Cause::Other("suffocation");
const DROWNING_DAMAGE: f32 = 2.0;
pub(crate) const SEE_THROUGH: [&str; 3] = ["glass", "leaves", "ice"];

pub struct Hazards;

#[must_use]
pub fn module() -> Hazards {
    Hazards
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Exposure {
    rest: u8,
    without_air: u8,
    last: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
struct Harm {
    amount: f32,
    cause: Cause,
    ignites: bool,
}

impl Harm {
    const fn new(amount: f32, cause: Cause) -> Self {
        Self {
            amount,
            cause,
            ignites: false,
        }
    }

    const fn igniting(self) -> Self {
        Self {
            ignites: true,
            ..self
        }
    }
}

impl Module for Hazards {
    type Player = Exposure;

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        for id in level.players() {
            touch(level, id);
            breathe(level, id);
        }
    }
}

fn touch(level: &mut Control<'_, Hazards>, id: PlayerId) {
    let Some(session) = Level::player(level, id).filter(|session| is_mortal(session)) else {
        return;
    };
    let position = session.position();
    let Some(exposure) = level.data(id) else {
        return;
    };
    let is_still = std::mem::replace(&mut exposure.last, position) == position;
    exposure.rest = exposure.rest.saturating_sub(1);
    let is_resting = exposure.rest > 0;
    let Some(session) = Level::player(level, id) else {
        return;
    };
    let Some(harm) = worst(level, session, is_still) else {
        return;
    };
    let amount = session.resist(harm.amount, harm.cause);
    if !is_resting && let Some(exposure) = level.data(id) {
        exposure.rest = TICKS_BETWEEN_HURTS;
    }
    if let Some(mut player) = level.player(id) {
        if harm.ignites {
            player.ignite(FLAMES);
        }
        if !is_resting {
            player.hurt(amount, harm.cause);
        }
    }
}

fn worst(level: &Level, session: &PlaySession, is_still: bool) -> Option<Harm> {
    let [x, y, z] = session.position();
    let low = [x - HALF_WIDTH, y, z - HALF_WIDTH].map(|axis| cell(axis + INSET));
    let high = [
        x + HALF_WIDTH - INSET,
        y + height(session) - INSET,
        z + HALF_WIDTH - INSET,
    ]
    .map(cell);
    let columns = (low[0]..=high[0]).flat_map(|x| (low[2]..=high[2]).map(move |z| (x, z)));
    let inside = columns.flat_map(|(x, z)| (low[1]..=high[1]).map(move |y| [x, y, z]));
    let touched = inside.filter_map(|place| harm_inside(level, place, is_still));
    let has_cold_feet = session.pose().sneaking || has_frost_walker(session);
    let floor = [x, y - UNDER_THE_FEET, z].map(cell);
    let burnt = (!has_cold_feet && level.terrain().name_at(floor) == Some("minecraft:magma"))
        .then_some(Harm::new(1.0, Cause::Fire));
    let buried = is_buried(level, eyes(session)).then_some(Harm::new(1.0, SUFFOCATION));
    let is_fireproof = session.effect_level(Effect::FireResistance) > 0;
    touched
        .chain(burnt)
        .chain(buried)
        .filter(|harm| !is_fireproof || harm.cause != Cause::Fire)
        .max_by(|one, other| one.amount.total_cmp(&other.amount))
}

fn harm_inside(level: &Level, place: [i32; 3], is_still: bool) -> Option<Harm> {
    let block = level.terrain().block(place)?;
    let is_lit = || level.block_property(block, "extinguished") != Some(1);
    match level.terrain().name_of(block)? {
        "minecraft:lava" | "minecraft:flowing_lava" => Some(Harm::new(4.0, Cause::Fire).igniting()),
        "minecraft:fire" => Some(Harm::new(1.0, Cause::Fire).igniting()),
        "minecraft:soul_fire" => Some(Harm::new(2.0, Cause::Fire).igniting()),
        "minecraft:campfire" => is_lit().then_some(Harm::new(1.0, Cause::Fire)),
        "minecraft:soul_campfire" => is_lit().then_some(Harm::new(2.0, Cause::Fire)),
        "minecraft:cactus" => Some(Harm::new(1.0, CONTACT)),
        "minecraft:sweet_berry_bush" => {
            let has_thorns = level.block_property(block, "growth") > Some(0);
            (has_thorns && !is_still).then_some(Harm::new(1.0, CONTACT))
        }
        _ => None,
    }
}

fn breathe(level: &mut Control<'_, Hazards>, id: PlayerId) {
    let Some(session) = Level::player(level, id) else {
        return;
    };
    let is_mortal = is_mortal(session);
    let air = session.air();
    let is_under = is_water(level, eyes(session));
    if !is_mortal || !is_under || session.effect_level(Effect::WaterBreathing) > 0 {
        if air < FULL_AIR
            && let Some(mut player) = level.player(id)
        {
            player.set_air(air.saturating_add(AIR_PER_TICK));
        }
        if let Some(exposure) = level.data(id) {
            exposure.without_air = 0;
        }
        return;
    }
    let [helmet, ..] = session.inventory().armour();
    let respiration = helmet.stack.enchantment_level(Enchantment::Respiration);
    if level.roll() * (f64::from(respiration) + 1.0) >= 1.0 {
        return;
    }
    if air > 0 {
        if let Some(mut player) = level.player(id) {
            player.set_air(air - 1);
        }
        return;
    }
    let Some(exposure) = level.data(id) else {
        return;
    };
    exposure.without_air += 1;
    if exposure.without_air >= TICKS_WITHOUT_AIR {
        exposure.without_air = 0;
        if let Some(mut player) = level.player(id) {
            player.hurt(DROWNING_DAMAGE, DROWNING);
        }
    }
}

fn is_mortal(session: &PlaySession) -> bool {
    session.is_alive()
        && matches!(
            session.game_mode(),
            GameMode::Survival | GameMode::Adventure
        )
}

fn has_frost_walker(session: &PlaySession) -> bool {
    let [.., boots] = session.inventory().armour();
    boots.stack.enchantment_level(Enchantment::FrostWalker) > 0
}

fn is_buried(level: &Level, place: [i32; 3]) -> bool {
    let Some(block) = level.terrain().block(place) else {
        return false;
    };
    let name = level.terrain().name_of(block).unwrap_or_default();
    level.is_full_block(block) && !SEE_THROUGH.iter().any(|clear| name.contains(clear))
}

fn is_water(level: &Level, place: [i32; 3]) -> bool {
    let world = level.world();
    let layers = [world.block(place), world.second_layer(place)];
    let mut names = layers
        .into_iter()
        .flatten()
        .filter_map(|block| level.terrain().name_of(block));
    names.any(|name| matches!(name, "minecraft:water" | "minecraft:flowing_water"))
}

fn eyes(session: &PlaySession) -> [i32; 3] {
    let [x, y, z] = session.position();
    [x, y + height(session) - EYES_FROM_THE_TOP, z].map(cell)
}

fn height(session: &PlaySession) -> f32 {
    if session.bed().is_some() {
        ASLEEP_HEIGHT
    } else {
        session.pose().height()
    }
}

#[allow(clippy::cast_possible_truncation)]
fn cell(axis: f32) -> i32 {
    axis.floor() as i32
}
