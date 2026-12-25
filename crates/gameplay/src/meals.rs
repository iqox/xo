use std::collections::BTreeMap;

use xo_player::{Cause, Control, Effect, Hunger, Level, Module, PlaySession, PlayerId, Sound};
use xo_protocol::ItemStack;

use crate::potions::{apply_action, potion_spec, strengthen};

type Gain = (Effect, u8, u64);

const FIRE_IMMUNE: Gain = (Effect::FireResistance, 1, 6_000);
const UPSET_STOMACH: &[Gain] = &[(Effect::Hunger, 1, 600)];
const CHORUS_REACH: i32 = 8;
const CHORUS_TRIES: u8 = 16;
const TELEPORT_SOUND: &str = "mob.endermen.portal";
const FILLING_STEW: Hunger = Hunger {
    food: 6,
    saturation: 12.0,
    exhaustion: 0.0,
};

#[derive(Clone, Copy, Debug)]
enum Meal {
    Gives(f64, &'static [Gain]),
    CuresPoison,
    CuresAll,
    Teleports,
    Drink,
    Stew,
}

const MEALS: [(&str, Meal); 12] = [
    (
        "golden_apple",
        Meal::Gives(
            1.0,
            &[
                (Effect::Regeneration, 2, 100),
                (Effect::Absorption, 1, 2_400),
            ],
        ),
    ),
    (
        "enchanted_golden_apple",
        Meal::Gives(
            1.0,
            &[
                (Effect::Regeneration, 2, 600),
                (Effect::Absorption, 4, 2_400),
                (Effect::Resistance, 1, 6_000),
                FIRE_IMMUNE,
            ],
        ),
    ),
    ("rotten_flesh", Meal::Gives(0.8, UPSET_STOMACH)),
    ("chicken", Meal::Gives(0.3, UPSET_STOMACH)),
    (
        "poisonous_potato",
        Meal::Gives(0.6, &[(Effect::Poison, 1, 100)]),
    ),
    ("spider_eye", Meal::Gives(1.0, &[(Effect::Poison, 1, 100)])),
    (
        "pufferfish",
        Meal::Gives(
            1.0,
            &[
                (Effect::Hunger, 3, 300),
                (Effect::Nausea, 2, 300),
                (Effect::Poison, 4, 1_200),
            ],
        ),
    ),
    ("honey_bottle", Meal::CuresPoison),
    ("milk_bucket", Meal::CuresAll),
    ("chorus_fruit", Meal::Teleports),
    ("potion", Meal::Drink),
    ("suspicious_stew", Meal::Stew),
];

#[derive(Debug, Default)]
pub struct Meals {
    meals: BTreeMap<i32, Meal>,
}

#[must_use]
pub fn module() -> Meals {
    Meals::default()
}

impl Module for Meals {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        for (name, meal) in MEALS {
            if let Some(item) = level.item(name, 1) {
                self.meals.insert(item.network_id, meal);
            }
        }
    }

    fn consumed(&mut self, level: &mut Control<'_, Self>, id: PlayerId, stack: &ItemStack) {
        let Some(meal) = self.meals.get(&stack.network_id).copied() else {
            return;
        };
        match meal {
            Meal::Gives(chance, gains) => {
                if level.roll() < chance {
                    give(level, id, gains);
                }
            }
            Meal::Teleports => wander(level, id),
            Meal::Stew => serve(level, id, stack.metadata),
            Meal::CuresPoison => {
                if let Some(mut player) = level.player(id) {
                    player.remove_effect(Effect::Poison);
                }
            }
            Meal::CuresAll => {
                if let Some(mut player) = level.player(id) {
                    player.clear_effects();
                }
            }
            Meal::Drink => {
                if let Some(mut player) = level.player(id) {
                    let action = potion_spec(stack.metadata).action;
                    apply_action(&mut player, Cause::Other("magic"), action, 1.0);
                }
            }
        }
    }
}

fn give(level: &mut Control<'_, Meals>, id: PlayerId, gains: &[Gain]) {
    if let Some(mut player) = level.player(id) {
        for &(effect, strength, ticks) in gains {
            strengthen(&mut player, effect, strength, ticks);
        }
    }
}

fn serve(level: &mut Control<'_, Meals>, id: PlayerId, flower: u32) {
    let gain = match flower {
        0 => (Effect::NightVision, 1, 80),
        1 => (Effect::JumpBoost, 1, 80),
        2 => (Effect::Weakness, 1, 140),
        3 => (Effect::Blindness, 1, 120),
        4 => (Effect::Poison, 1, 200),
        5 | 6 => return fill(level, id),
        7 => (Effect::FireResistance, 1, 40),
        8 => (Effect::Regeneration, 1, 120),
        9 => (Effect::Wither, 1, 120),
        _ => return,
    };
    give(level, id, &[gain]);
}

fn fill(level: &mut Control<'_, Meals>, id: PlayerId) {
    if let Some(mut player) = level.player(id)
        && let Some(hunger) = player.session().map(PlaySession::hunger)
    {
        player.set_hunger(Hunger {
            food: hunger.food.saturating_add(FILLING_STEW.food),
            saturation: hunger.saturation + FILLING_STEW.saturation,
            ..hunger
        });
    }
}

fn wander(level: &mut Control<'_, Meals>, id: PlayerId) {
    let Some(from) = Level::player(level, id).map(PlaySession::position) else {
        return;
    };
    let Some(place) = (0..CHORUS_TRIES).find_map(|_| landing(level, from)) else {
        return;
    };
    let sound = Sound::new(TELEPORT_SOUND);
    if level
        .player(id)
        .is_some_and(|mut player| player.teleport(place))
    {
        level.play_sound(&sound, from);
        level.play_sound(&sound, place);
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn landing(level: &mut Control<'_, Meals>, from: [f32; 3]) -> Option<[f32; 3]> {
    let span = f64::from(2 * CHORUS_REACH + 1);
    let mut place = from.map(|axis| {
        let step = (level.roll() * span) as i32 - CHORUS_REACH;
        (axis.floor() as i32).saturating_add(step)
    });
    for _ in 0..=2 * CHORUS_REACH {
        let above = |up: i32| Some([place[0], place[1].checked_add(up)?, place[2]]);
        if is_solid(level, above(-1)?)? {
            let is_open = is_empty(level, place) && is_empty(level, above(1)?);
            let [x, y, z] = place.map(|axis| axis as f32);
            return is_open.then_some([x + 0.5, y, z + 0.5]);
        }
        place = above(-1)?;
    }
    None
}

fn is_solid(level: &Level, position: [i32; 3]) -> Option<bool> {
    let block = level.terrain().block(position)?;
    Some(level.has_collision(block))
}

fn is_empty(level: &Level, position: [i32; 3]) -> bool {
    let name = level.terrain().name_at(position);
    let is_liquid = name.is_some_and(|name| name.ends_with("water") || name.ends_with("lava"));
    !is_liquid && is_solid(level, position) == Some(false)
}
