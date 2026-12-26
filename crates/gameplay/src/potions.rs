use xo_player::{Cause, Effect, PlayerControl};

const WATER_COLOUR: [u8; 3] = [56, 93, 198];
const NIGHT_VISION_COLOUR: [u8; 3] = [31, 31, 161];
const INVISIBILITY_COLOUR: [u8; 3] = [127, 131, 146];
const LEAPING_COLOUR: [u8; 3] = [34, 255, 76];
const FIRE_RESISTANCE_COLOUR: [u8; 3] = [228, 154, 58];
const SWIFTNESS_COLOUR: [u8; 3] = [124, 175, 198];
const SLOWNESS_COLOUR: [u8; 3] = [90, 108, 129];
const WATER_BREATHING_COLOUR: [u8; 3] = [46, 82, 153];
const HEALING_COLOUR: [u8; 3] = [248, 36, 35];
const HARMING_COLOUR: [u8; 3] = [67, 10, 9];
const POISON_COLOUR: [u8; 3] = [78, 147, 49];
const REGENERATION_COLOUR: [u8; 3] = [205, 92, 171];
const STRENGTH_COLOUR: [u8; 3] = [147, 36, 35];
const WEAKNESS_COLOUR: [u8; 3] = [72, 77, 72];
const WITHER_COLOUR: [u8; 3] = [53, 42, 39];
const TURTLE_MASTER_COLOUR: [u8; 3] = [153, 69, 166];
const SLOW_FALLING_COLOUR: [u8; 3] = [255, 239, 209];

const LINGERING_DURATION_SCALE: f32 = 0.25;
const LINGERING_INSTANT_SCALE: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
pub(crate) enum PotionAction {
    Effects(&'static [(Effect, u8, u16)]),
    Heal(f32),
    Harm(f32),
}

#[derive(Clone, Copy)]
pub(crate) struct PotionSpec {
    pub(crate) colour: [u8; 3],
    pub(crate) action: Option<PotionAction>,
}

pub(crate) const fn potion_spec(id: u32) -> PotionSpec {
    match id {
        5 => PotionSpec {
            colour: NIGHT_VISION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::NightVision, 1, 3_600)])),
        },
        6 => PotionSpec {
            colour: NIGHT_VISION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::NightVision, 1, 9_600)])),
        },
        7 => PotionSpec {
            colour: INVISIBILITY_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Invisibility, 1, 3_600)])),
        },
        8 => PotionSpec {
            colour: INVISIBILITY_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Invisibility, 1, 9_600)])),
        },
        9 => PotionSpec {
            colour: LEAPING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::JumpBoost, 1, 3_600)])),
        },
        10 => PotionSpec {
            colour: LEAPING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::JumpBoost, 1, 9_600)])),
        },
        11 => PotionSpec {
            colour: LEAPING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::JumpBoost, 2, 1_800)])),
        },
        12 => PotionSpec {
            colour: FIRE_RESISTANCE_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::FireResistance, 1, 3_600)])),
        },
        13 => PotionSpec {
            colour: FIRE_RESISTANCE_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::FireResistance, 1, 9_600)])),
        },
        14 => PotionSpec {
            colour: SWIFTNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Speed, 1, 3_600)])),
        },
        15 => PotionSpec {
            colour: SWIFTNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Speed, 1, 9_600)])),
        },
        16 => PotionSpec {
            colour: SWIFTNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Speed, 2, 1_800)])),
        },
        17 => PotionSpec {
            colour: SLOWNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Slowness, 1, 1_800)])),
        },
        18 => PotionSpec {
            colour: SLOWNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Slowness, 1, 4_800)])),
        },
        19 => PotionSpec {
            colour: WATER_BREATHING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::WaterBreathing, 1, 3_600)])),
        },
        20 => PotionSpec {
            colour: WATER_BREATHING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::WaterBreathing, 1, 9_600)])),
        },
        21 => PotionSpec {
            colour: HEALING_COLOUR,
            action: Some(PotionAction::Heal(4.0)),
        },
        22 => PotionSpec {
            colour: HEALING_COLOUR,
            action: Some(PotionAction::Heal(8.0)),
        },
        23 => PotionSpec {
            colour: HARMING_COLOUR,
            action: Some(PotionAction::Harm(6.0)),
        },
        24 => PotionSpec {
            colour: HARMING_COLOUR,
            action: Some(PotionAction::Harm(12.0)),
        },
        25 => PotionSpec {
            colour: POISON_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Poison, 1, 900)])),
        },
        26 => PotionSpec {
            colour: POISON_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Poison, 1, 2_400)])),
        },
        27 => PotionSpec {
            colour: POISON_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Poison, 2, 450)])),
        },
        28 => PotionSpec {
            colour: REGENERATION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Regeneration, 1, 900)])),
        },
        29 => PotionSpec {
            colour: REGENERATION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Regeneration, 1, 2_400)])),
        },
        30 => PotionSpec {
            colour: REGENERATION_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Regeneration, 2, 450)])),
        },
        31 => PotionSpec {
            colour: STRENGTH_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Strength, 1, 3_600)])),
        },
        32 => PotionSpec {
            colour: STRENGTH_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Strength, 1, 9_600)])),
        },
        33 => PotionSpec {
            colour: STRENGTH_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Strength, 2, 1_800)])),
        },
        34 => PotionSpec {
            colour: WEAKNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Weakness, 1, 1_800)])),
        },
        35 => PotionSpec {
            colour: WEAKNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Weakness, 1, 4_800)])),
        },
        36 => PotionSpec {
            colour: WITHER_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Wither, 2, 800)])),
        },
        37 => PotionSpec {
            colour: TURTLE_MASTER_COLOUR,
            action: Some(PotionAction::Effects(&[
                (Effect::Slowness, 4, 400),
                (Effect::Resistance, 3, 400),
            ])),
        },
        38 => PotionSpec {
            colour: TURTLE_MASTER_COLOUR,
            action: Some(PotionAction::Effects(&[
                (Effect::Slowness, 4, 800),
                (Effect::Resistance, 3, 800),
            ])),
        },
        39 => PotionSpec {
            colour: TURTLE_MASTER_COLOUR,
            action: Some(PotionAction::Effects(&[
                (Effect::Slowness, 6, 400),
                (Effect::Resistance, 4, 400),
            ])),
        },
        40 => PotionSpec {
            colour: SLOW_FALLING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::SlowFalling, 1, 1_800)])),
        },
        41 => PotionSpec {
            colour: SLOW_FALLING_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::SlowFalling, 1, 4_800)])),
        },
        42 => PotionSpec {
            colour: SLOWNESS_COLOUR,
            action: Some(PotionAction::Effects(&[(Effect::Slowness, 4, 400)])),
        },
        _ => PotionSpec {
            colour: WATER_COLOUR,
            action: None,
        },
    }
}

pub(crate) fn apply_action(
    player: &mut PlayerControl<'_>,
    cause: Cause,
    action: Option<PotionAction>,
    scale: f32,
) {
    apply_scaled(player, cause, action, scale, scale);
}

pub(crate) fn apply_lingering(player: &mut PlayerControl<'_>, cause: Cause, action: PotionAction) {
    apply_scaled(
        player,
        cause,
        Some(action),
        LINGERING_DURATION_SCALE,
        LINGERING_INSTANT_SCALE,
    );
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn apply_scaled(
    player: &mut PlayerControl<'_>,
    cause: Cause,
    action: Option<PotionAction>,
    duration_scale: f32,
    instant_scale: f32,
) {
    match action {
        Some(PotionAction::Effects(effects)) => {
            for &(effect, amplifier, ticks) in effects {
                let duration = (f32::from(ticks) * duration_scale).round().max(0.0) as u64;
                if duration > 0 {
                    strengthen(player, effect, amplifier, duration);
                }
            }
        }
        Some(PotionAction::Heal(amount)) => {
            player.heal(amount * instant_scale);
        }
        Some(PotionAction::Harm(amount)) => {
            player.hurt(amount * instant_scale, cause);
        }
        None => {}
    }
}

pub(crate) fn strengthen(player: &mut PlayerControl<'_>, effect: Effect, level: u8, ticks: u64) {
    let active = player.session().and_then(|session| session.effect(effect));
    let is_weaker =
        active.is_some_and(|active| (active.level, u64::from(active.ticks)) > (level, ticks));
    if !is_weaker {
        player.add_effect(effect, level, ticks);
    }
}
