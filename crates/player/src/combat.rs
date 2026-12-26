use xo_protocol::{ArmourTable, Enchantment, ItemStack};

use crate::hit::{PUSH, REACH};
use crate::level::PlayerId;

pub const ATTACK_DELAY_TICKS: u64 = 10;
pub const SAFE_FALL: f32 = 3.0;
pub const HARM_PER_BLOCK: f32 = 1.0;

const PROTECTION_WEIGHT: f32 = 0.75;
const FIRE_PROTECTION_WEIGHT: f32 = 1.25;
const FEATHER_FALLING_WEIGHT: f32 = 2.5;
const BLAST_PROTECTION_WEIGHT: f32 = 1.5;
const PROJECTILE_PROTECTION_WEIGHT: f32 = 1.5;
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
    pub(crate) safe_fall: f32,
    pub(crate) harm_per_block: f32,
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
            safe_fall: SAFE_FALL,
            harm_per_block: HARM_PER_BLOCK,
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
    pub fn falls(self, safe_blocks: f32, harm_per_block: f32) -> Self {
        Self {
            safe_fall: safe_blocks.max(0.0),
            harm_per_block: harm_per_block.max(0.0),
            ..self
        }
    }

    pub(crate) fn harm_of_fall(self, blocks: f32) -> f32 {
        let harm = (blocks - self.safe_fall) * self.harm_per_block;
        if self.has_fall_damage {
            harm.ceil().max(0.0)
        } else {
            0.0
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
    Projectile(Option<PlayerId>),
    Explosion(Option<PlayerId>),
    Fire,
    Fall,
    Void,
    Other(&'static str),
}

pub(crate) const POISON: Cause = Cause::Other("poison");
pub(crate) const WITHER: Cause = Cause::Other("wither");
const CACTUS: Cause = Cause::Other("cactus");
const DROWNING: Cause = Cause::Other("drowning");
const SUFFOCATION: Cause = Cause::Other("suffocation");

impl Cause {
    #[must_use]
    pub const fn attacker(self) -> Option<PlayerId> {
        match self {
            Self::Attack(attacker) => Some(attacker),
            Self::Projectile(attacker) | Self::Explosion(attacker) => attacker,
            Self::Fire | Self::Fall | Self::Void | Self::Other(_) => None,
        }
    }

    pub(crate) fn is_resisted(self) -> bool {
        match self {
            Self::Void => false,
            Self::Other(_) => matches!(self, CACTUS | DROWNING | SUFFOCATION),
            _ => true,
        }
    }

    fn meets_armour(self) -> bool {
        matches!(
            self,
            Self::Attack(_) | Self::Projectile(_) | Self::Explosion(_) | Self::Fire | CACTUS
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Damage {
    pub amount: f32,
    pub cause: Cause,
    pub weapon: Option<ItemStack>,
    pub is_critical: bool,
    pub push: Option<[f32; 3]>,
    pub immunity: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Death {
    pub cause: Cause,
    pub weapon: Option<ItemStack>,
    pub killer: Option<PlayerId>,
    pub message: Option<String>,
    pub keeps_items: bool,
    pub respawns_at_once: bool,
    pub drops: Vec<ItemStack>,
    pub respawn: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Harm {
    Given {
        amount: f32,
        cause: Cause,
        weapon: Option<ItemStack>,
        push: Option<[f32; 3]>,
    },
    Suffered {
        base: f32,
        power: f32,
        cause: Cause,
        weapon: Option<ItemStack>,
        is_critical: bool,
        push: Option<[f32; 3]>,
    },
    Death,
}

pub(crate) fn blunted<'a>(
    amount: f32,
    cause: Cause,
    armour: impl Iterator<Item = &'a ItemStack>,
    table: &ArmourTable,
) -> f32 {
    if !cause.meets_armour() {
        return amount;
    }
    let pieces = armour.filter_map(|piece| table.piece(piece.network_id));
    let points: f32 = pieces.map(|numbers| f32::from(numbers.defence)).sum();
    amount * (1.0 - points.min(MOST_POINTS) * REDUCTION_PER_POINT)
}

pub(crate) fn warded<'a>(
    amount: f32,
    cause: Cause,
    armour: impl Iterator<Item = &'a ItemStack>,
    table: &ArmourTable,
) -> f32 {
    if !cause.is_resisted() {
        return amount;
    }
    let special = match cause {
        Cause::Projectile(_) => Some((
            Enchantment::ProjectileProtection,
            PROJECTILE_PROTECTION_WEIGHT,
        )),
        Cause::Explosion(_) => Some((Enchantment::BlastProtection, BLAST_PROTECTION_WEIGHT)),
        Cause::Fire => Some((Enchantment::FireProtection, FIRE_PROTECTION_WEIGHT)),
        Cause::Fall => Some((Enchantment::FeatherFalling, FEATHER_FALLING_WEIGHT)),
        Cause::Attack(_) | Cause::Void | Cause::Other(_) => None,
    };
    let weights = [(Enchantment::Protection, PROTECTION_WEIGHT)];
    let mut protection = 0.0;
    for piece in armour.filter(|piece| table.piece(piece.network_id).is_some()) {
        for (enchantment, weight) in weights.into_iter().chain(special) {
            let level = f32::from(piece.enchantment_level(enchantment));
            if level > 0.0 {
                protection += ((6.0 + level * level) * weight / 3.0).floor();
            }
        }
    }
    let protection = (protection.min(PROTECTION_LIMIT) * AVERAGE_PROTECTION).ceil();
    let protection = protection.min(MOST_POINTS);
    amount * (1.0 - protection * REDUCTION_PER_POINT)
}
