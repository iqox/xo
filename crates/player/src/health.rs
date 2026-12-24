use xo_protocol::{ATTRIBUTE_ABSORPTION, ATTRIBUTE_HEALTH, Attribute};

use crate::level::PlayerId;

pub const DEFAULT_MAX_HEALTH: f32 = 20.0;
pub const HIGHEST_MAX_HEALTH: f32 = 1_024.0;
pub const RESPAWN_PROTECTION_TICKS: u64 = 60;
pub const KILL_CREDIT_TICKS: u64 = 100;

const HALF_A_HEART: f32 = 1.0;
const ABSORPTION_PER_LEVEL: f32 = 4.0;
pub(crate) const HIGHEST_ABSORPTION: f32 = ABSORPTION_PER_LEVEL * 255.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Health {
    value: f32,
    max: f32,
    absorption: f32,
    protected_until: u64,
    immune_until: u64,
    last_base: f32,
    last_attacker: Option<(PlayerId, u64)>,
    died_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Opening {
    pub(crate) already_dealt: f32,
    pub(crate) is_fresh: bool,
}

impl Health {
    pub(crate) fn new(value: Option<f32>, max: Option<f32>) -> Self {
        let max = max.unwrap_or(DEFAULT_MAX_HEALTH);
        Self {
            value: value.unwrap_or(max).min(max),
            max,
            absorption: 0.0,
            protected_until: 0,
            immune_until: 0,
            last_base: 0.0,
            last_attacker: None,
            died_at: None,
        }
    }

    pub(crate) fn value(&self) -> f32 {
        self.value
    }

    pub(crate) fn max(&self) -> f32 {
        self.max
    }

    pub(crate) fn absorption(&self) -> f32 {
        self.absorption
    }

    pub(crate) fn absorb_up_to(&mut self, amount: f32) {
        self.absorption = amount;
    }

    pub(crate) fn absorb_for(&mut self, level: u8) {
        self.absorption = ABSORPTION_PER_LEVEL * f32::from(level);
    }

    pub(crate) fn died_at(&self) -> Option<u64> {
        self.died_at
    }

    pub(crate) fn attributes(&self) -> [Attribute; 2] {
        let health = Attribute {
            name: ATTRIBUTE_HEALTH.to_owned(),
            min: 0.0,
            max: self.max,
            value: self.value.ceil(),
            default_min: 0.0,
            default_max: self.max,
            default: self.max,
        };
        let absorption = Attribute {
            name: ATTRIBUTE_ABSORPTION.to_owned(),
            min: 0.0,
            max: f32::MAX,
            value: self.absorption.ceil(),
            default_min: 0.0,
            default_max: f32::MAX,
            default: 0.0,
        };
        [health, absorption]
    }

    pub(crate) fn is_protected(&self, now: u64) -> bool {
        now < self.protected_until
    }

    pub(crate) fn protect(&mut self, now: u64, ticks: u64) {
        self.protected_until = now.saturating_add(ticks);
    }

    pub(crate) fn opening(&self, base: f32, now: u64) -> Option<Opening> {
        let is_fresh = now >= self.immune_until;
        let already_dealt = if is_fresh { 0.0 } else { self.last_base };
        (is_fresh || base > already_dealt).then_some(Opening {
            already_dealt,
            is_fresh,
        })
    }

    pub(crate) fn begin_immunity(&mut self, now: u64, ticks: u64) {
        self.immune_until = now.saturating_add(ticks);
    }

    pub(crate) fn remember(&mut self, base: f32) {
        self.last_base = base;
    }

    pub(crate) fn blame(&mut self, attacker: PlayerId, now: u64) {
        self.last_attacker = Some((attacker, now));
    }

    pub(crate) fn culprit(&self, now: u64) -> Option<PlayerId> {
        let (attacker, then) = self.last_attacker?;
        (now.saturating_sub(then) <= KILL_CREDIT_TICKS).then_some(attacker)
    }

    pub(crate) fn lose(&mut self, amount: f32) -> bool {
        let passed = (amount - self.absorption).max(0.0);
        self.absorption = (self.absorption - amount).max(0.0);
        self.value = (self.value - passed).max(0.0);
        self.value > 0.0
    }

    pub(crate) fn heal(&mut self, amount: f32) -> bool {
        let healed = (self.value + amount).min(self.max);
        let is_changed = amount > 0.0 && healed > self.value && self.died_at.is_none();
        if is_changed {
            self.value = healed;
        }
        is_changed
    }

    pub(crate) fn set_max(&mut self, max: f32) {
        self.max = max.clamp(HALF_A_HEART, HIGHEST_MAX_HEALTH);
        self.value = self.value.min(self.max);
    }

    pub(crate) fn spare(&mut self) {
        if self.value <= 0.0 {
            self.value = HALF_A_HEART;
        }
    }

    pub(crate) fn die(&mut self, now: u64) {
        self.value = 0.0;
        self.died_at = Some(now);
    }

    pub(crate) fn revive(&mut self, now: u64) {
        *self = Self::new(None, Some(self.max));
        self.protect(now, RESPAWN_PROTECTION_TICKS);
    }
}
