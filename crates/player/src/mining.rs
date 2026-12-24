use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{BlockMining, ItemStack, Tool, ToolKind};

use crate::record::DAMAGE;

pub const MAX_LATE_INPUTS: u32 = 40;
pub const TICKS_BETWEEN_HITS: u32 = 5;
pub const MAX_BLOCKS_PER_INPUT: u32 = 2;

const EFFICIENCY: i16 = 15;
const UNBREAKING: i16 = 17;
const AQUA_AFFINITY: i16 = 8;
const VANISHING: i16 = 28;
const ALWAYS_WORN: f64 = 0.6;
const MIN_PREDICTED_PROGRESS: f64 = 0.5;
const ROUNDING: f64 = 1e-6;
const HANDICAP: f64 = 5.0;
const HASTE_PER_LEVEL: f64 = 0.2;
const FATIGUE_FACTOR: f64 = 0.21;
const HARVEST_TICKS: f64 = 30.0;
const WASTE_TICKS: f64 = 100.0;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MiningConditions {
    pub efficiency: u8,
    pub is_airborne: bool,
    pub is_submerged: bool,
    pub haste: u8,
    pub mining_fatigue: u8,
}

#[must_use]
pub fn progress_per_tick(
    mining: &BlockMining,
    tool: Option<&Tool>,
    conditions: MiningConditions,
) -> f64 {
    let mut speed = f64::from(mining.speed_of(tool));
    let is_enchanted = tool.is_some_and(|tool| tool.kind != ToolKind::Sword) && speed > 1.0;
    if is_enchanted && conditions.efficiency > 0 {
        speed += f64::from(conditions.efficiency).powi(2) + 1.0;
    }
    for is_slowed in [conditions.is_airborne, conditions.is_submerged] {
        if is_slowed {
            speed /= HANDICAP;
        }
    }
    let haste = 1.0 + HASTE_PER_LEVEL * f64::from(conditions.haste);
    speed *= haste * (1.0 + HASTE_PER_LEVEL).powi(conditions.haste.into());
    speed *= FATIGUE_FACTOR.powi(conditions.mining_fatigue.into());
    let ticks = if mining.is_harvested_by(tool) {
        HARVEST_TICKS
    } else {
        WASTE_TICKS
    };
    if mining.hardness > 0.0 {
        (speed / f64::from(mining.hardness) / ticks).min(1.0)
    } else {
        1.0
    }
}

pub(crate) fn damage_of(item: &ItemStack) -> i32 {
    let damage = item
        .nbt
        .as_deref()
        .and_then(|nbt| nbt.get(DAMAGE)?.as_i32());
    damage.unwrap_or(0).max(0)
}

pub(crate) const fn blows_of_mining(tool: &Tool) -> u32 {
    match tool.kind {
        ToolKind::Sword | ToolKind::Weapon => 2,
        _ => 1,
    }
}

pub(crate) const fn blows_of_fighting(tool: &Tool) -> u32 {
    match tool.kind {
        ToolKind::Sword | ToolKind::Weapon | ToolKind::Hoe => 1,
        ToolKind::Axe | ToolKind::Pickaxe | ToolKind::Shovel => 2,
        ToolKind::Shears => 0,
    }
}

pub(crate) fn wear_of_tool(item: &ItemStack) -> f64 {
    1.0 / (f64::from(enchantment_level(item, UNBREAKING)) + 1.0)
}

pub(crate) fn wear_of_armour(item: &ItemStack) -> f64 {
    ALWAYS_WORN + (1.0 - ALWAYS_WORN) * wear_of_tool(item)
}

pub(crate) fn wear(
    item: &ItemStack,
    durability: u16,
    (blows, chance): (u32, f64),
    roll: &mut dyn FnMut() -> f64,
) -> Option<ItemStack> {
    let nbt = item.nbt.as_deref();
    let is_unbreakable = nbt.and_then(|nbt| nbt.get("Unbreakable")?.as_i8()) == Some(1);
    let harm = (0..blows).filter(|_| !is_unbreakable && roll() < chance);
    let damage = damage_of(item).saturating_add(i32::try_from(harm.count()).unwrap_or(0));
    if damage == damage_of(item) {
        return Some(item.clone());
    }
    let mut fields = nbt
        .and_then(NbtTag::as_compound)
        .cloned()
        .unwrap_or_default();
    fields.insert(DAMAGE.to_owned(), NbtTag::Int(damage));
    (damage < i32::from(durability)).then(|| ItemStack {
        nbt: Some(Arc::new(NbtTag::Compound(fields))),
        ..item.clone()
    })
}

pub(crate) fn without_damage(item: &mut ItemStack) {
    let nbt = item.nbt.as_deref().and_then(NbtTag::as_compound);
    if let Some(fields) = nbt.filter(|fields| fields.contains_key(DAMAGE)) {
        let mut fields = fields.clone();
        fields.remove(DAMAGE);
        item.nbt = (!fields.is_empty()).then(|| Arc::new(NbtTag::Compound(fields)));
    }
}

pub(crate) fn efficiency(held: Option<&ItemStack>) -> u8 {
    held.map_or(0, |item| enchantment_level(item, EFFICIENCY))
}

pub(crate) fn has_aqua_affinity(helmet: &ItemStack) -> bool {
    enchantment_level(helmet, AQUA_AFFINITY) > 0
}

pub(crate) fn vanishes(item: &ItemStack) -> bool {
    enchantment_level(item, VANISHING) > 0
}

pub(crate) fn enchantment_level(item: &ItemStack, id: i16) -> u8 {
    let enchantments = item
        .nbt
        .as_deref()
        .and_then(|nbt| nbt.get("ench")?.as_list());
    enchantments
        .into_iter()
        .flatten()
        .filter(|enchantment| enchantment.get("id").and_then(|id| id.as_i16()) == Some(id))
        .filter_map(|enchantment| u8::try_from(enchantment.get("lvl")?.as_i16()?).ok())
        .max()
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Target {
    pub(crate) position: [i32; 3],
    pub(crate) face: u8,
    pub(crate) block: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dig {
    pub(crate) target: Target,
    pub(crate) speed: f64,
    progress: f64,
    ticks: u32,
    is_predicted: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Prediction {
    Finished,
    Pending,
    Refused,
}

#[derive(Debug)]
pub(crate) struct Digging {
    pub(crate) current: Option<Dig>,
    pub(crate) next: Option<Target>,
    late_inputs: u32,
    blocks_left: u32,
    has_time: bool,
}

impl Dig {
    pub(crate) fn new(target: Target, speed: f64) -> Self {
        Self {
            target,
            speed,
            progress: 0.0,
            ticks: 0,
            is_predicted: false,
        }
    }

    pub(crate) fn advance(&mut self, speed: f64) {
        self.speed = speed;
        self.progress += speed;
        self.ticks += 1;
    }

    pub(crate) fn is_hit(&self) -> bool {
        self.ticks % TICKS_BETWEEN_HITS == 1
    }

    pub(crate) fn is_pending(&self) -> bool {
        self.is_predicted
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.is_predicted && self.progress + ROUNDING >= 1.0
    }

    pub(crate) fn predict(&mut self) -> Prediction {
        if self.progress < MIN_PREDICTED_PROGRESS {
            return Prediction::Refused;
        }
        self.is_predicted = true;
        if self.is_finished() {
            Prediction::Finished
        } else {
            Prediction::Pending
        }
    }
}

impl Digging {
    pub(crate) fn new() -> Self {
        Self {
            current: None,
            next: None,
            late_inputs: MAX_LATE_INPUTS,
            blocks_left: 0,
            has_time: false,
        }
    }

    pub(crate) fn pass_tick(&mut self) {
        self.late_inputs = (self.late_inputs + 1).min(MAX_LATE_INPUTS);
    }

    pub(crate) fn begin_input(&mut self) {
        self.has_time = self.late_inputs > 0;
        self.late_inputs = self.late_inputs.saturating_sub(1);
        self.blocks_left = MAX_BLOCKS_PER_INPUT;
    }

    pub(crate) fn has_time(&self) -> bool {
        self.has_time
    }

    pub(crate) fn may_break(&self) -> bool {
        self.has_time && self.blocks_left > 0
    }

    pub(crate) fn count_block(&mut self) {
        self.blocks_left = self.blocks_left.saturating_sub(1);
    }

    pub(crate) fn has_broken(&self) -> bool {
        self.blocks_left < MAX_BLOCKS_PER_INPUT
    }
}
