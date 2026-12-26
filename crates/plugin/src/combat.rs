use xo_contract::{CombatRules, ProjectileData};

const DEFAULT_GRAVITY: f32 = 0.03;
const ARROW_GRAVITY: f32 = 0.05;
const DEFAULT_DRAG: f32 = 0.01;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Armour {
    Head = 0,
    Chest = 1,
    Legs = 2,
    Feet = 3,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Effect {
    Speed,
    Slowness,
    Haste,
    MiningFatigue,
    Strength,
    JumpBoost,
    Nausea,
    Regeneration,
    Resistance,
    FireResistance,
    WaterBreathing,
    Invisibility,
    Blindness,
    NightVision,
    Hunger,
    Weakness,
    Poison,
    Wither,
    Absorption,
    SlowFalling,
}

impl Effect {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Speed => "speed",
            Self::Slowness => "slowness",
            Self::Haste => "haste",
            Self::MiningFatigue => "mining_fatigue",
            Self::Strength => "strength",
            Self::JumpBoost => "jump_boost",
            Self::Nausea => "nausea",
            Self::Regeneration => "regeneration",
            Self::Resistance => "resistance",
            Self::FireResistance => "fire_resistance",
            Self::WaterBreathing => "water_breathing",
            Self::Invisibility => "invisibility",
            Self::Blindness => "blindness",
            Self::NightVision => "night_vision",
            Self::Hunger => "hunger",
            Self::Weakness => "weakness",
            Self::Poison => "poison",
            Self::Wither => "wither",
            Self::Absorption => "absorption",
            Self::SlowFalling => "slow_falling",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Projectile(ProjectileData);

impl Projectile {
    #[must_use]
    pub fn new(kind: impl Into<String>) -> Self {
        Self(ProjectileData {
            kind: kind.into(),
            gravity: DEFAULT_GRAVITY,
            drag: DEFAULT_DRAG,
        })
    }

    #[must_use]
    pub fn snowball() -> Self {
        Self::new("snowball")
    }

    #[must_use]
    pub fn egg() -> Self {
        Self::new("egg")
    }

    #[must_use]
    pub fn ender_pearl() -> Self {
        Self::new("ender_pearl")
    }

    #[must_use]
    pub fn arrow() -> Self {
        Self::new("arrow").gravity(ARROW_GRAVITY)
    }

    #[must_use]
    pub fn trident() -> Self {
        Self::new("thrown_trident").gravity(ARROW_GRAVITY)
    }

    #[must_use]
    pub fn splash_potion() -> Self {
        Self::new("splash_potion").gravity(ARROW_GRAVITY)
    }

    #[must_use]
    pub fn gravity(mut self, gravity: f32) -> Self {
        self.0.gravity = gravity;
        self
    }

    #[must_use]
    pub fn drag(mut self, drag: f32) -> Self {
        self.0.drag = drag;
        self
    }

    pub(crate) fn wire(self) -> ProjectileData {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Combat(CombatRules);

impl Combat {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn delay(mut self, ticks: u32) -> Self {
        self.0.delay = Some(ticks);
        self
    }

    #[must_use]
    pub fn push(mut self, horizontal: f32, vertical: f32) -> Self {
        self.0.push = Some([horizontal, vertical]);
        self
    }

    #[must_use]
    pub fn reach(mut self, blocks: f32) -> Self {
        self.0.reach = Some(blocks);
        self
    }

    #[must_use]
    pub fn fall_damage(mut self, has_fall_damage: bool) -> Self {
        self.0.has_fall_damage = Some(has_fall_damage);
        self
    }

    #[must_use]
    pub fn falls(mut self, safe_blocks: f32, harm_per_block: f32) -> Self {
        self.0.falls = Some([safe_blocks, harm_per_block]);
        self
    }

    #[must_use]
    pub fn keep_items(mut self, keeps_items: bool) -> Self {
        self.0.keeps_items = Some(keeps_items);
        self
    }

    #[must_use]
    pub fn instant_respawn(mut self, respawns_at_once: bool) -> Self {
        self.0.respawns_at_once = Some(respawns_at_once);
        self
    }

    pub(crate) fn wire(self) -> CombatRules {
        self.0
    }
}
