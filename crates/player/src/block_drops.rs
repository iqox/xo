use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{
    BlockDrop, BlockPalette, BlockState, CreativeContent, DropCondition, DropCount, ItemStack,
    MiningTable, Tool, ToolKind,
};

use crate::mining::enchantment_level;

const SILK_TOUCH: i16 = 16;
const FORTUNE: i16 = 18;
const BED: &str = "minecraft:bed";
const BANNERS: [&str; 2] = ["minecraft:standing_banner", "minecraft:wall_banner"];
const BANNER_DESIGN: [&str; 2] = ["Patterns", "Type"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Harvest {
    pub tool: Option<ToolKind>,
    pub has_silk_touch: bool,
    pub fortune: u8,
}

impl Harvest {
    #[must_use]
    pub fn with(held: Option<&ItemStack>, tool: Option<&Tool>) -> Self {
        let level = |id| held.map_or(0, |item| enchantment_level(item, id));
        Self {
            tool: tool.map(|tool| tool.kind),
            has_silk_touch: level(SILK_TOUCH) > 0,
            fortune: level(FORTUNE),
        }
    }
}

#[must_use]
pub fn drops_of(
    mining: &MiningTable,
    state: &BlockState,
    harvest: Harvest,
    roll: &mut dyn FnMut() -> f64,
) -> Vec<ItemStack> {
    let cases = mining.drops(&state.name).iter();
    let case = cases.into_iter().find(|case| {
        case.conditions
            .iter()
            .all(|condition| holds(condition, state, harvest, roll))
    });
    let drops = case.map_or(&[][..], |case| case.drops.as_slice());
    drops
        .iter()
        .filter_map(|drop| dropped_stack(drop, harvest.fortune, roll))
        .collect()
}

#[must_use]
pub fn picked_item(
    blocks: &BlockPalette,
    mining: &MiningTable,
    creative: &CreativeContent,
    block: u32,
) -> Option<ItemStack> {
    let items = || creative.items.iter().map(|created| &created.item);
    let state = blocks.state(block)?;
    let placed = |item: &ItemStack| item.block_runtime_id.cast_unsigned();
    let exact = || items().find(|item| placed(item) == block);
    let named = || {
        items().find(|item| {
            blocks
                .state(placed(item))
                .is_some_and(|other| other.name == state.name)
        })
    };
    let dropped = || {
        let harvest = Harvest {
            tool: Some(ToolKind::Pickaxe),
            has_silk_touch: true,
            fortune: 0,
        };
        let drops = drops_of(mining, state, harvest, &mut || 0.0);
        let network_id = drops.first()?.network_id;
        items().find(|item| item.network_id == network_id)
    };
    exact().or_else(named).or_else(dropped).cloned()
}

pub(crate) fn with_design(name: &str, data: &NbtTag, mut stack: ItemStack) -> ItemStack {
    let colour = if name == BED {
        data.get("color")
            .and_then(NbtTag::as_i8)
            .and_then(|colour| u32::try_from(colour).ok())
    } else if BANNERS.contains(&name) {
        let fields = BANNER_DESIGN.iter().filter_map(|field| {
            let value = data.get(field)?;
            Some(((*field).to_owned(), value.clone()))
        });
        stack.nbt = Some(NbtTag::Compound(fields.collect()))
            .filter(|design| {
                design
                    .as_compound()
                    .is_some_and(|fields| !fields.is_empty())
            })
            .map(Arc::new);
        data.get("Base")
            .and_then(NbtTag::as_i32)
            .and_then(|colour| u32::try_from(colour).ok())
    } else {
        None
    };
    stack.metadata = colour
        .filter(|colour| *colour < 16)
        .unwrap_or(stack.metadata);
    stack
}

fn holds(
    condition: &DropCondition,
    state: &BlockState,
    harvest: Harvest,
    roll: &mut dyn FnMut() -> f64,
) -> bool {
    let has_shears = harvest.tool == Some(ToolKind::Shears);
    match condition {
        DropCondition::SilkTouch => harvest.has_silk_touch,
        DropCondition::Shears => has_shears,
        DropCondition::SilkTouchOrShears => harvest.has_silk_touch || has_shears,
        DropCondition::Pickaxe => harvest.tool == Some(ToolKind::Pickaxe),
        DropCondition::State { name, value } => state.has_state(name, value),
        DropCondition::Chance(chances) => happens(chances, harvest.fortune, roll),
    }
}

fn happens(chances: &[f32], fortune: u8, roll: &mut dyn FnMut() -> f64) -> bool {
    let chance = chances.get(usize::from(fortune)).or(chances.last());
    chance.is_none_or(|chance| roll() < f64::from(*chance))
}

fn dropped_stack(
    drop: &BlockDrop,
    fortune: u8,
    roll: &mut dyn FnMut() -> f64,
) -> Option<ItemStack> {
    if !happens(&drop.chances, fortune, roll) {
        return None;
    }
    let fortune = u16::from(fortune);
    let count = match drop.count {
        DropCount::Between { min, max } => between(min, max, roll),
        DropCount::Multiplied { min, max } => {
            let factor = between(0, fortune.saturating_add(1), roll).max(1);
            between(min, max, roll).saturating_mul(if fortune == 0 { 1 } else { factor })
        }
        DropCount::Extended { min, max, cap } => {
            let extra = between(0, fortune, roll);
            between(min, max, roll).saturating_add(extra).min(cap)
        }
        DropCount::Trials { trials, chance } => {
            let trials = 0..trials.saturating_add(fortune);
            let won = trials.filter(|_| roll() < f64::from(chance)).count();
            u16::try_from(won).unwrap_or(u16::MAX)
        }
    };
    (count > 0).then(|| ItemStack {
        count,
        ..drop.item.clone()
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn between(min: u16, max: u16, roll: &mut dyn FnMut() -> f64) -> u16 {
    if min >= max {
        return min;
    }
    let choices = f64::from(max - min) + 1.0;
    min + ((roll() * choices) as u16).min(max - min)
}
