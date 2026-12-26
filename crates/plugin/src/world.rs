use std::collections::BTreeMap;

use xo_contract::{AllowChanges, BlockAt, Order, Question, Reply, Verdict};

use crate::combat::Combat;
use crate::custom::BlockValue;
use crate::wire::{ask, order};

const NAMESPACE: &str = "minecraft:";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl From<[f32; 3]> for Position {
    fn from([x, y, z]: [f32; 3]) -> Self {
        Self { x, y, z }
    }
}

impl From<[i32; 3]> for Position {
    #[allow(clippy::cast_precision_loss)]
    fn from([x, y, z]: [i32; 3]) -> Self {
        Self {
            x: x as f32,
            y: y as f32,
            z: z as f32,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block(pub(crate) BlockAt);

impl Block {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(BlockAt {
            position: [0; 3],
            name: name.into(),
            positions: Vec::new(),
            properties: BTreeMap::new(),
        })
    }

    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.name() == name.strip_prefix(NAMESPACE).unwrap_or(name)
    }

    #[must_use]
    pub fn name(&self) -> &str {
        let name = &self.0.name;
        name.strip_prefix(NAMESPACE).unwrap_or(name)
    }

    #[must_use]
    pub fn position(&self) -> [i32; 3] {
        self.0.position
    }

    #[must_use]
    pub fn positions(&self) -> &[[i32; 3]] {
        &self.0.positions
    }

    #[must_use]
    pub fn flag(&self, property: &str) -> Option<bool> {
        match self.0.properties.get(property)? {
            BlockValue::Flag(value) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub fn number(&self, property: &str) -> Option<i32> {
        match self.0.properties.get(property)? {
            BlockValue::Number(value) => Some(*value),
            BlockValue::Flag(value) => Some(i32::from(*value)),
            BlockValue::Text(_) => None,
        }
    }

    #[must_use]
    pub fn text(&self, property: &str) -> Option<String> {
        match self.0.properties.get(property)? {
            BlockValue::Text(value) => Some(value.clone()),
            _ => None,
        }
    }

    #[must_use]
    pub fn with(&self, name: impl Into<String>, value: impl Into<BlockValue>) -> Self {
        let mut next = self.clone();
        next.0.properties.insert(name.into(), value.into());
        next
    }
}

impl From<&str> for Block {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

impl From<String> for Block {
    fn from(name: String) -> Self {
        Self::new(name)
    }
}

impl From<&String> for Block {
    fn from(name: &String) -> Self {
        Self::new(name)
    }
}

impl From<&Block> for Block {
    fn from(block: &Block) -> Self {
        block.clone()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Allow,
    Deny(String),
    AllowWithoutDrops,
    AllowWith(AllowChanges),
}

impl Answer {
    fn with_allow(self, change: impl FnOnce(&mut AllowChanges)) -> Self {
        match self {
            Self::Allow => {
                let mut changes = AllowChanges::default();
                change(&mut changes);
                Self::AllowWith(changes)
            }
            Self::AllowWithoutDrops => {
                let mut changes = AllowChanges {
                    without_drops: true,
                    ..AllowChanges::default()
                };
                change(&mut changes);
                Self::AllowWith(changes)
            }
            Self::AllowWith(mut changes) => {
                change(&mut changes);
                Self::AllowWith(changes)
            }
            Self::Deny(reason) => Self::Deny(reason),
        }
    }

    #[must_use]
    pub fn without_drops(self) -> Self {
        match self {
            Self::Allow | Self::AllowWithoutDrops => Self::AllowWithoutDrops,
            Self::AllowWith(mut changes) => {
                changes.without_drops = true;
                Self::AllowWith(changes)
            }
            Self::Deny(reason) => Self::Deny(reason),
        }
    }

    #[must_use]
    pub fn with_damage(self, amount: impl Into<f64>) -> Self {
        self.with_allow(|changes| changes.damage = Some(amount.into() as f32))
    }

    #[must_use]
    pub fn without_critical(self) -> Self {
        self.with_allow(|changes| changes.without_critical = true)
    }

    #[must_use]
    pub fn keep_items(self) -> Self {
        self.with_allow(|changes| changes.keep_items = true)
    }

    #[must_use]
    pub fn respawn_at(self, place: impl Into<Position>) -> Self {
        let Position { x, y, z } = place.into();
        self.with_allow(|changes| changes.respawn_at = Some([x, y, z]))
    }
}

impl From<()> for Answer {
    fn from((): ()) -> Self {
        Self::Allow
    }
}

impl From<Answer> for Verdict {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Allow => Self::Allow,
            Answer::Deny(reason) => Self::Deny(reason),
            Answer::AllowWithoutDrops => Self::AllowWithoutDrops,
            Answer::AllowWith(changes) => Self::AllowWith(changes),
        }
    }
}

#[must_use]
pub fn allow() -> Answer {
    Answer::Allow
}

#[must_use]
pub fn deny(reason: impl Into<String>) -> Answer {
    Answer::Deny(reason.into())
}

#[must_use]
pub fn allow_if(is_allowed: bool) -> Answer {
    if is_allowed { allow() } else { deny("") }
}

pub fn broadcast(text: impl Into<String>) {
    order(Order::Broadcast(text.into()));
}

#[must_use]
pub fn block_at(position: [i32; 3]) -> Option<Block> {
    match ask(Question::Block(position)) {
        Reply::Block(block) => Some(Block(block)),
        _ => None,
    }
}

pub fn set_block(position: [i32; 3], block: impl Into<Block>) {
    let block = block.into().0;
    order(Order::SetBlock(position, block.name, block.properties));
}

pub fn fill(from: [i32; 3], to: [i32; 3], name: impl Into<String>) {
    order(Order::Fill(from, to, name.into()));
}

#[must_use]
pub fn world_name() -> String {
    match ask(Question::World) {
        Reply::Text(name) => name,
        _ => String::new(),
    }
}

#[must_use]
pub fn is_main_world() -> bool {
    matches!(ask(Question::IsMainWorld), Reply::Bool(true))
}

pub fn explode(position: impl Into<Position>, power: impl Into<f64>) {
    let Position { x, y, z } = position.into();
    order(Order::Explode([x, y, z], power.into() as f32));
}

pub fn show_health_below_names(label: impl Into<String>) {
    order(Order::ShowHealthBelowNames(label.into()));
}

pub fn show_scores_in_list(title: impl Into<String>) {
    order(Order::ShowScoresInList(title.into()));
}

pub fn set_combat(combat: impl Into<Option<Combat>>) {
    order(Order::SetCombat(combat.into().map(Combat::wire)));
}
