use std::collections::BTreeMap;

use xo_nbt::NbtTag;

use crate::item::{BlockState, ItemStack};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
    Hoe,
    Shears,
    Sword,
    Weapon,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tool {
    pub kind: ToolKind,
    pub tier: u8,
    pub speed: f32,
    pub durability: u16,
    pub damage: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockMining {
    pub hardness: f32,
    pub resistance: f32,
    pub needs_tool: bool,
    pub tool: Option<(ToolKind, u8)>,
    pub speeds: Vec<(ToolKind, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DropCondition {
    SilkTouch,
    Shears,
    SilkTouchOrShears,
    Pickaxe,
    State { name: String, value: String },
    Chance(Vec<f32>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DropCount {
    Between { min: u16, max: u16 },
    Multiplied { min: u16, max: u16 },
    Extended { min: u16, max: u16, cap: u16 },
    Trials { trials: u16, chance: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockDrop {
    pub item: ItemStack,
    pub count: DropCount,
    pub chances: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropCase {
    pub conditions: Vec<DropCondition>,
    pub drops: Vec<BlockDrop>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MiningTable {
    blocks: BTreeMap<String, BlockMining>,
    drops: BTreeMap<String, Vec<DropCase>>,
    tools: BTreeMap<i32, Tool>,
}

impl BlockMining {
    #[must_use]
    pub fn is_harvested_by(&self, tool: Option<&Tool>) -> bool {
        !self.needs_tool || tool.is_some_and(|tool| self.is_suited(tool))
    }

    #[must_use]
    pub fn speed_of(&self, tool: Option<&Tool>) -> f32 {
        let Some(tool) = tool else {
            return 1.0;
        };
        let special = self.speeds.iter().find(|(kind, _)| *kind == tool.kind);
        match special {
            Some((_, speed)) => *speed,
            None if self.is_suited(tool) => tool.speed,
            None => 1.0,
        }
    }

    fn is_suited(&self, tool: &Tool) -> bool {
        self.speeds.iter().any(|(kind, _)| *kind == tool.kind)
            || self
                .tool
                .is_some_and(|(kind, tier)| kind == tool.kind && tool.tier >= tier)
    }
}

impl MiningTable {
    #[must_use]
    pub fn new(
        blocks: BTreeMap<String, BlockMining>,
        drops: BTreeMap<String, Vec<DropCase>>,
        tools: BTreeMap<i32, Tool>,
    ) -> Self {
        Self {
            blocks,
            drops,
            tools,
        }
    }

    pub fn set(&mut self, name: &str, mining: BlockMining, drops: Vec<DropCase>) {
        self.blocks.insert(name.to_owned(), mining);
        self.drops.insert(name.to_owned(), drops);
    }

    #[must_use]
    pub fn block(&self, name: &str) -> Option<&BlockMining> {
        self.blocks.get(name)
    }

    #[must_use]
    pub fn drops(&self, name: &str) -> &[DropCase] {
        self.drops.get(name).map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn tool(&self, network_id: i32) -> Option<&Tool> {
        self.tools.get(&network_id)
    }
}

impl BlockState {
    #[must_use]
    pub fn has_state(&self, name: &str, value: &str) -> bool {
        match self.states.get(name) {
            Some(NbtTag::String(state)) => state == value,
            Some(NbtTag::Int(state)) => value.parse() == Ok(*state),
            Some(NbtTag::Byte(state)) => value.parse() == Ok(*state),
            _ => false,
        }
    }
}
