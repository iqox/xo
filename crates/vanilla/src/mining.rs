use std::collections::BTreeMap;

use xo_protocol::{
    BlockDrop, BlockMining, BlockPalette, CreativeContent, DropCase, DropCondition, DropCount,
    ItemEntry, ItemStack, MiningTable, Tool, ToolKind,
};

use crate::VanillaError;

pub const BLOCK_MINING: &str = include_str!("../data/block_mining.txt");
pub const BLOCK_DROPS: &str = include_str!("../data/block_drops.txt");
pub const TOOLS: &str = include_str!("../data/tools.txt");

const NAMESPACE: &str = "minecraft:";
const HARDNESS: &str = "block_mining";
const BLAST: &str = "blast=";
const DROPS: &str = "block_drops";
const TOOL: &str = "tools";
const MAX_DROP_COUNT: u16 = 99;

struct Items<'a> {
    network_ids: BTreeMap<&'a str, i32>,
    created: BTreeMap<i32, &'a ItemStack>,
    blocks: &'a BlockPalette,
}

impl Items<'_> {
    fn stack(&self, name: &str) -> Option<ItemStack> {
        let network_id = *self.network_ids.get(name)?;
        let block = self.blocks.default_state(name).unwrap_or(0).cast_signed();
        let stack = self
            .created
            .get(&network_id)
            .map_or_else(ItemStack::empty, |created| (*created).clone());
        Some(ItemStack {
            network_id,
            count: 1,
            block_runtime_id: if stack.network_id == network_id {
                stack.block_runtime_id
            } else {
                block
            },
            ..stack
        })
    }
}

pub fn mining_table(
    items: &[ItemEntry],
    creative: &CreativeContent,
    blocks: &BlockPalette,
    [mining, drops, tools]: [&str; 3],
) -> Result<MiningTable, VanillaError> {
    let created = creative.items.iter().rev();
    let items = Items {
        network_ids: items
            .iter()
            .map(|item| (item.name.as_str(), i32::from(item.runtime_id)))
            .collect(),
        created: created
            .map(|entry| &entry.item)
            .filter(|item| item.metadata == 0)
            .map(|item| (item.network_id, item))
            .collect(),
        blocks,
    };
    let mining = block_mining(mining, blocks)?;
    let mut drops = block_drops(drops, &items)?;
    for name in mining.keys() {
        if drops.contains_key(name) {
            continue;
        }
        let item = items
            .stack(name)
            .ok_or_else(|| VanillaError::UnknownItem(name.clone()))?;
        let itself = BlockDrop {
            item,
            count: DropCount::Between { min: 1, max: 1 },
            chances: Vec::new(),
        };
        let case = DropCase {
            conditions: Vec::new(),
            drops: vec![itself],
        };
        drops.insert(name.clone(), vec![case]);
    }
    let tools = tool_table(tools, &items)?;
    Ok(MiningTable::new(mining, drops, tools))
}

fn block_mining(
    table: &str,
    blocks: &BlockPalette,
) -> Result<BTreeMap<String, BlockMining>, VanillaError> {
    let mut found = BTreeMap::new();
    for line in table.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_whitespace();
        let mut next = || fields.next().ok_or(VanillaError::MissingField(HARDNESS));
        let (name, hardness, needs_tool, kind, tier) =
            (next()?, next()?, next()?, next()?, next()?);
        if blocks.default_state(name).is_none() {
            return Err(VanillaError::UnknownBlock(name.to_owned()));
        }
        let tool = match kind {
            "-" => None,
            kind => Some((tool_kind(kind)?, number(tier, HARDNESS)?)),
        };
        let hardness = positive(hardness, HARDNESS)?;
        let mut fields = fields.peekable();
        let blast = fields.next_if(|field| field.starts_with(BLAST));
        let resistance = match blast.and_then(|field| field.strip_prefix(BLAST)) {
            Some(resistance) => positive(resistance, HARDNESS)?,
            None => hardness,
        };
        let speeds = fields
            .map(|field| {
                let (kind, speed) = field
                    .split_once('=')
                    .ok_or(VanillaError::MissingField(HARDNESS))?;
                Ok((tool_kind(kind)?, positive(speed, HARDNESS)?))
            })
            .collect::<Result<_, VanillaError>>()?;
        let mining = BlockMining {
            hardness,
            resistance,
            needs_tool: match needs_tool {
                "required" => true,
                "any" => false,
                _ => return Err(VanillaError::OutOfRange(HARDNESS)),
            },
            tool,
            speeds,
        };
        if found.insert(name.to_owned(), mining).is_some() {
            return Err(VanillaError::DuplicateBlock(name.to_owned()));
        }
    }
    Ok(found)
}

fn tool_table(table: &str, items: &Items<'_>) -> Result<BTreeMap<i32, Tool>, VanillaError> {
    let mut tools = BTreeMap::new();
    for line in table.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_whitespace();
        let mut next = || fields.next().ok_or(VanillaError::MissingField(TOOL));
        let name = next()?;
        let network_id = *items
            .network_ids
            .get(name)
            .ok_or_else(|| VanillaError::UnknownItem(name.to_owned()))?;
        let tool = Tool {
            kind: tool_kind(next()?)?,
            tier: number(next()?, TOOL)?,
            speed: positive(next()?, TOOL)?,
            durability: number(next()?, TOOL)?,
            damage: number(next()?, TOOL)?,
        };
        if tools.insert(network_id, tool).is_some() {
            return Err(VanillaError::DuplicateItem(name.to_owned()));
        }
    }
    Ok(tools)
}

fn block_drops(
    table: &str,
    items: &Items<'_>,
) -> Result<BTreeMap<String, Vec<DropCase>>, VanillaError> {
    let mut drops: BTreeMap<String, Vec<DropCase>> = BTreeMap::new();
    for line in table.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_whitespace();
        let (Some(block), Some(when)) = (fields.next(), fields.next()) else {
            return Err(VanillaError::MissingField(DROPS));
        };
        if items.blocks.default_state(block).is_none() {
            return Err(VanillaError::UnknownBlock(block.to_owned()));
        }
        let conditions = conditions(when)?;
        let is_possible = conditions.iter().all(|condition| match condition {
            DropCondition::State { name, value } => {
                let mut states = items.blocks.states_of(block);
                states.any(|state| state.has_state(name, value))
            }
            _ => true,
        });
        if !is_possible {
            return Err(VanillaError::OutOfRange(DROPS));
        }
        let case = DropCase {
            conditions,
            drops: fields
                .map(|field| block_drop(field, items))
                .collect::<Result<_, VanillaError>>()?,
        };
        drops.entry(block.to_owned()).or_default().push(case);
    }
    Ok(drops)
}

fn conditions(when: &str) -> Result<Vec<DropCondition>, VanillaError> {
    if when == "-" {
        return Ok(Vec::new());
    }
    when.split(',')
        .map(|condition| {
            Ok(match condition {
                "silk" => DropCondition::SilkTouch,
                "shears" => DropCondition::Shears,
                "silk/shears" => DropCondition::SilkTouchOrShears,
                "pickaxe" => DropCondition::Pickaxe,
                _ => match (condition.strip_prefix('%'), condition.split_once('=')) {
                    (Some(list), _) => DropCondition::Chance(chances(list)?),
                    (None, Some((name, value))) => DropCondition::State {
                        name: name.to_owned(),
                        value: value.to_owned(),
                    },
                    (None, None) => return Err(VanillaError::OutOfRange(DROPS)),
                },
            })
        })
        .collect()
}

fn block_drop(field: &str, items: &Items<'_>) -> Result<BlockDrop, VanillaError> {
    let mut parts = field.split(':');
    let (Some(name), Some(count)) = (parts.next(), parts.next()) else {
        return Err(VanillaError::MissingField(DROPS));
    };
    let name = format!("{NAMESPACE}{name}");
    let item = items.stack(&name).ok_or(VanillaError::UnknownItem(name))?;
    Ok(BlockDrop {
        item,
        count: drop_count(count)?,
        chances: parts.next().map_or(Ok(Vec::new()), chances)?,
    })
}

fn drop_count(text: &str) -> Result<DropCount, VanillaError> {
    let range = |text: &str| {
        let (min, max) = text.split_once('-').unwrap_or((text, text));
        let (min, max) = (number::<u16>(min, DROPS)?, number::<u16>(max, DROPS)?);
        if min > max || max > MAX_DROP_COUNT {
            return Err(VanillaError::OutOfRange(DROPS));
        }
        Ok((min, max))
    };
    if let Some((trials, odds)) = text.split_once('b') {
        let (trials, _) = range(trials)?;
        let chance = chance(odds)?;
        return Ok(DropCount::Trials { trials, chance });
    }
    if let Some(text) = text.strip_suffix('*') {
        let (min, max) = range(text)?;
        return Ok(DropCount::Multiplied { min, max });
    }
    if let Some((text, cap)) = text.split_once('+') {
        let ((min, max), (cap, _)) = (range(text)?, range(cap)?);
        return Ok(DropCount::Extended { min, max, cap });
    }
    let (min, max) = range(text)?;
    Ok(DropCount::Between { min, max })
}

fn chances(list: &str) -> Result<Vec<f32>, VanillaError> {
    list.split('/').map(chance).collect()
}

fn chance(percent: &str) -> Result<f32, VanillaError> {
    let percent = positive(percent, DROPS)?;
    (percent <= 100.0)
        .then_some(percent / 100.0)
        .ok_or(VanillaError::OutOfRange(DROPS))
}

fn tool_kind(name: &str) -> Result<ToolKind, VanillaError> {
    Ok(match name {
        "pickaxe" => ToolKind::Pickaxe,
        "axe" => ToolKind::Axe,
        "shovel" => ToolKind::Shovel,
        "hoe" => ToolKind::Hoe,
        "shears" => ToolKind::Shears,
        "sword" => ToolKind::Sword,
        "weapon" => ToolKind::Weapon,
        _ => return Err(VanillaError::OutOfRange(TOOL)),
    })
}

pub(crate) fn number<T: std::str::FromStr>(
    text: &str,
    field: &'static str,
) -> Result<T, VanillaError> {
    text.parse().map_err(|_| VanillaError::OutOfRange(field))
}

fn positive(text: &str, field: &'static str) -> Result<f32, VanillaError> {
    let value: f32 = number(text, field)?;
    (value.is_finite() && value >= 0.0)
        .then_some(value)
        .ok_or(VanillaError::OutOfRange(field))
}
