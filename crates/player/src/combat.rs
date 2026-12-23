use xo_protocol::{ArmourTable, ItemStack};

use crate::hit::{PUSH, REACH};
use crate::level::PlayerId;
use crate::mining::enchantment_level;

pub const ATTACK_DELAY_TICKS: u64 = 10;

const PROTECTION: i16 = 0;
const FEATHER_FALLING: i16 = 2;
const PROTECTION_WEIGHT: f32 = 0.75;
const FEATHER_FALLING_WEIGHT: f32 = 2.5;
const PROTECTION_LIMIT: f32 = 25.0;
const AVERAGE_PROTECTION: f32 = 0.75;
const MOST_POINTS: f32 = 20.0;
const REDUCTION_PER_POINT: f32 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combat {
    pub(crate) delay: u64,
    pub(crate) push: [f32; 2],
    pub(crate) reach: f32,
    pub(crate) has_fall_damage: bool,
    pub(crate) keeps_items: bool,
    pub(crate) respawns_at_once: bool,
}

impl Default for Combat {
    fn default() -> Self {
        Self {
            delay: ATTACK_DELAY_TICKS,
            push: [PUSH, PUSH],
            reach: REACH,
            has_fall_damage: true,
            keeps_items: false,
            respawns_at_once: false,
        }
    }
}

impl Combat {
    #[must_use]
    pub fn delay(self, ticks: u64) -> Self {
        Self {
            delay: ticks,
            ..self
        }
    }

    #[must_use]
    pub fn push(self, horizontal: f32, vertical: f32) -> Self {
        Self {
            push: [horizontal, vertical],
            ..self
        }
    }

    #[must_use]
    pub fn reach(self, blocks: f32) -> Self {
        Self {
            reach: blocks,
            ..self
        }
    }

    #[must_use]
    pub fn fall_damage(self, has_fall_damage: bool) -> Self {
        Self {
            has_fall_damage,
            ..self
        }
    }

    #[must_use]
    pub fn keep_items(self, keeps_items: bool) -> Self {
        Self {
            keeps_items,
            ..self
        }
    }

    #[must_use]
    pub fn instant_respawn(self, respawns_at_once: bool) -> Self {
        Self {
            respawns_at_once,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    Attack(PlayerId),
    Fall,
    Void,
    Other(&'static str),
}

impl Cause {
    #[must_use]
    pub const fn attacker(self) -> Option<PlayerId> {
        match self {
            Self::Attack(attacker) => Some(attacker),
            Self::Fall | Self::Void | Self::Other(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Damage {
    pub amount: f32,
    pub cause: Cause,
    pub is_critical: bool,
    pub push: Option<[f32; 3]>,
    pub immunity: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Death {
    pub cause: Cause,
    pub killer: Option<PlayerId>,
    pub message: Option<String>,
    pub keeps_items: bool,
    pub respawns_at_once: bool,
    pub drops: Vec<ItemStack>,
    pub respawn: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Harm {
    Given {
        amount: f32,
        cause: Cause,
    },
    Suffered {
        base: f32,
        power: f32,
        cause: Cause,
        is_critical: bool,
        push: Option<[f32; 3]>,
    },
    Death,
}

pub(crate) fn resisted<'a>(
    amount: f32,
    cause: Cause,
    armour: impl Iterator<Item = &'a ItemStack>,
    table: &ArmourTable,
) -> f32 {
    let weights: &[(i16, f32)] = match cause {
        Cause::Attack(_) => &[(PROTECTION, PROTECTION_WEIGHT)],
        Cause::Fall => &[
            (PROTECTION, PROTECTION_WEIGHT),
            (FEATHER_FALLING, FEATHER_FALLING_WEIGHT),
        ],
        Cause::Void | Cause::Other(_) => return amount,
    };
    let mut points = 0.0;
    let mut protection = 0.0;
    for piece in armour {
        let Some(numbers) = table.piece(piece.network_id) else {
            continue;
        };
        points += f32::from(numbers.defence);
        for (enchantment, weight) in weights {
            let level = f32::from(enchantment_level(piece, *enchantment));
            if level > 0.0 {
                protection += ((6.0 + level * level) * weight / 3.0).floor();
            }
        }
    }
    let points = match cause {
        Cause::Attack(_) => f32::min(points, MOST_POINTS),
        _ => 0.0,
    };
    let protection = (protection.min(PROTECTION_LIMIT) * AVERAGE_PROTECTION).ceil();
    let protection = protection.min(MOST_POINTS);
    amount * (1.0 - points * REDUCTION_PER_POINT) * (1.0 - protection * REDUCTION_PER_POINT)
}
