use std::collections::BTreeMap;

use xo_protocol::{EffectChange, GamePacket, MobEffect};

const SPEED_PER_LEVEL: f32 = 0.2;
const SLOWNESS_PER_LEVEL: f32 = 0.15;
const STRENGTH_PER_LEVEL: f32 = 0.3;
const WEAKNESS_PER_LEVEL: f32 = 0.2;
const RESISTANCE_PER_LEVEL: f32 = 0.2;
const REGENERATION_TICKS: u32 = 50;
const SHOWN_EFFECTS: usize = 8;

pub const LONGEST_EFFECT_TICKS: u32 = i32::MAX as u32;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Effect {
    Speed = 1,
    Slowness = 2,
    Haste = 3,
    MiningFatigue = 4,
    Strength = 5,
    JumpBoost = 8,
    Regeneration = 10,
    Resistance = 11,
    Invisibility = 14,
    Blindness = 15,
    NightVision = 16,
    Weakness = 18,
    Absorption = 22,
    SlowFalling = 27,
}

impl Effect {
    pub const ALL: [Self; 14] = [
        Self::Speed,
        Self::Slowness,
        Self::Haste,
        Self::MiningFatigue,
        Self::Strength,
        Self::JumpBoost,
        Self::Regeneration,
        Self::Resistance,
        Self::Invisibility,
        Self::Blindness,
        Self::NightVision,
        Self::Weakness,
        Self::Absorption,
        Self::SlowFalling,
    ];

    pub const NAMES: [&'static str; Self::ALL.len()] = {
        let mut names = [""; Self::ALL.len()];
        let mut index = 0;
        while index < names.len() {
            names[index] = Self::ALL[index].name();
            index += 1;
        }
        names
    };

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Speed => "speed",
            Self::Slowness => "slowness",
            Self::Haste => "haste",
            Self::MiningFatigue => "mining_fatigue",
            Self::Strength => "strength",
            Self::JumpBoost => "jump_boost",
            Self::Regeneration => "regeneration",
            Self::Resistance => "resistance",
            Self::Invisibility => "invisibility",
            Self::Blindness => "blindness",
            Self::NightVision => "night_vision",
            Self::Weakness => "weakness",
            Self::Absorption => "absorption",
            Self::SlowFalling => "slow_falling",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|effect| effect.name() == name)
    }

    pub(crate) fn from_wire(id: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|effect| *effect as i32 == id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActiveEffect {
    pub effect: Effect,
    pub level: u8,
    pub ticks: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Effects(BTreeMap<Effect, ActiveEffect>);

impl Effects {
    pub(crate) fn with(active: &[ActiveEffect]) -> Self {
        let entries = active.iter().map(|active| (active.effect, *active));
        Self(entries.collect())
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = ActiveEffect> {
        self.0.values().copied()
    }

    pub(crate) fn level(&self, effect: Effect) -> f32 {
        self.0
            .get(&effect)
            .map_or(0.0, |active| f32::from(active.level))
    }

    pub(crate) fn level_of(&self, effect: Effect) -> u8 {
        self.0.get(&effect).map_or(0, |active| active.level)
    }

    pub(crate) fn has(&self, effect: Effect) -> bool {
        self.0.contains_key(&effect)
    }

    pub(crate) fn add(&mut self, added: ActiveEffect) -> EffectChange {
        match self.0.insert(added.effect, added) {
            Some(_) => EffectChange::Changed,
            None => EffectChange::Added,
        }
    }

    pub(crate) fn remove(&mut self, effect: Effect) -> bool {
        self.0.remove(&effect).is_some()
    }

    pub(crate) fn pass_tick(&mut self) -> Vec<Effect> {
        for active in self.0.values_mut() {
            active.ticks = active.ticks.saturating_sub(1);
        }
        let over = self.0.values().filter(|active| active.ticks == 0);
        over.map(|active| active.effect).collect()
    }

    pub(crate) fn heals_now(&self) -> bool {
        self.0.get(&Effect::Regeneration).is_some_and(|active| {
            let halvings = u32::from(active.level.saturating_sub(1));
            let interval = REGENERATION_TICKS.checked_shr(halvings).unwrap_or(0);
            active.ticks.is_multiple_of(interval.max(1))
        })
    }

    pub(crate) fn speed_factor(&self) -> f32 {
        let faster = 1.0 + SPEED_PER_LEVEL * self.level(Effect::Speed);
        let slower = 1.0 - SLOWNESS_PER_LEVEL * self.level(Effect::Slowness);
        faster * slower.max(0.0)
    }

    pub(crate) fn strength_factor(&self) -> f32 {
        let gain = STRENGTH_PER_LEVEL * self.level(Effect::Strength);
        let loss = WEAKNESS_PER_LEVEL * self.level(Effect::Weakness);
        (1.0 + gain - loss).max(0.0)
    }

    pub(crate) fn resistance_factor(&self) -> f32 {
        (1.0 - RESISTANCE_PER_LEVEL * self.level(Effect::Resistance)).max(0.0)
    }

    pub(crate) fn shown(&self) -> i64 {
        let ids = self.0.keys().take(SHOWN_EFFECTS);
        ids.fold(0, |shown, effect| (shown << 7) | ((*effect as i64) << 1))
    }
}

pub(crate) fn effect_packet(
    runtime_id: u64,
    change: EffectChange,
    active: ActiveEffect,
) -> GamePacket {
    GamePacket::MobEffect(MobEffect {
        runtime_id,
        change,
        effect: active.effect as i32,
        amplifier: i32::from(active.level) - 1,
        has_particles: true,
        ticks: i32::try_from(active.ticks).unwrap_or(i32::MAX),
    })
}
