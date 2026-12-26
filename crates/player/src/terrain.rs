use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::BlockPalette;
use xo_world::World;

use crate::placement::is_replaceable;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PropertyValue {
    Flag(bool),
    Number(i32),
    Text(String),
}

#[derive(Clone, Copy, Debug)]
pub struct Terrain<'a> {
    pub world: &'a World,
    pub palette: &'a BlockPalette,
}

impl<'a> Terrain<'a> {
    #[must_use]
    pub fn block(&self, position: [i32; 3]) -> Option<u32> {
        self.world.block(position)
    }

    #[must_use]
    pub fn name_of(&self, block: u32) -> Option<&'a str> {
        self.palette.state(block).map(|state| state.name.as_str())
    }

    #[must_use]
    pub fn name_at(&self, position: [i32; 3]) -> Option<&'a str> {
        self.name_of(self.block(position)?)
    }

    #[must_use]
    pub fn is_replaceable(&self, position: [i32; 3]) -> bool {
        let block = self.block(position);
        block.is_some_and(|block| is_replaceable(self.palette, block))
    }

    #[must_use]
    pub fn properties(&self, block: u32) -> BTreeMap<String, PropertyValue> {
        let Some(state) = self.palette.state(block) else {
            return BTreeMap::new();
        };
        state
            .states
            .iter()
            .filter_map(|(name, tag)| Some((name.clone(), property_value(tag)?)))
            .collect()
    }

    #[must_use]
    pub fn with_properties(
        &self,
        block: u32,
        properties: &BTreeMap<String, PropertyValue>,
    ) -> Option<u32> {
        let state = self.palette.state(block)?;
        let mut states = state.states.clone();
        for (name, value) in properties {
            let existing = states.get_mut(name)?;
            match (existing, value) {
                (NbtTag::Byte(slot), PropertyValue::Flag(flag)) => *slot = i8::from(*flag),
                (NbtTag::Byte(slot), PropertyValue::Number(number)) => {
                    *slot = i8::try_from(*number).ok()?;
                }
                (NbtTag::Short(slot), PropertyValue::Number(number)) => {
                    *slot = i16::try_from(*number).ok()?;
                }
                (NbtTag::Int(slot), PropertyValue::Number(number)) => *slot = *number,
                (NbtTag::String(slot), PropertyValue::Text(text)) => text.clone_into(slot),
                _ => return None,
            }
        }
        self.palette.hash(&state.name, &states)
    }
}

fn property_value(tag: &NbtTag) -> Option<PropertyValue> {
    match tag {
        NbtTag::Byte(value) if *value == 0 || *value == 1 => Some(PropertyValue::Flag(*value != 0)),
        NbtTag::Byte(value) => Some(PropertyValue::Number(i32::from(*value))),
        NbtTag::Short(value) => Some(PropertyValue::Number(i32::from(*value))),
        NbtTag::Int(value) => Some(PropertyValue::Number(*value)),
        NbtTag::String(value) => Some(PropertyValue::Text(value.clone())),
        _ => None,
    }
}
