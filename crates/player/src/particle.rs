use serde_json::{Value, json};
use xo_protocol::{
    BlockPalette, GamePacket, ItemStack, SpawnParticle, WORLD_EVENT_CROP_GROWTH,
    WORLD_EVENT_DESTROY_BLOCK_SILENTLY, WORLD_EVENT_PARTICLE, WORLD_EVENT_SPLASH,
    WORLD_EVENT_WIND_BURST, WorldEvent,
};

pub const MAX_PARTICLE_NAME_BYTES: usize = 256;
pub const MAX_PARTICLE_VARIABLES: usize = 16;

const BROKEN_ITEM: i32 = 14;
const SNOWBALL: i32 = 15;
const DUST: i32 = 33;
pub(crate) const POTION: i32 = 34;
const FLAME: i32 = 57;

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Named(String, Vec<(String, Variable)>),
    Event(i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Variable {
    Number(f32),
    Vector([f32; 3]),
    Colour([f32; 4]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Particle(Kind);

impl Particle {
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        Self(Kind::Named(name.into(), Vec::new()))
    }

    #[must_use]
    pub fn dust(colour: [u8; 3]) -> Self {
        Self::coloured(WORLD_EVENT_PARTICLE | DUST, colour)
    }

    #[must_use]
    pub fn flame(colour: [u8; 3]) -> Self {
        Self::coloured(WORLD_EVENT_PARTICLE | FLAME, colour)
    }

    #[must_use]
    pub fn potion(colour: [u8; 3]) -> Self {
        Self::coloured(WORLD_EVENT_PARTICLE | POTION, colour)
    }

    #[must_use]
    pub fn splash(colour: [u8; 3]) -> Self {
        Self::coloured(WORLD_EVENT_SPLASH, colour)
    }

    #[must_use]
    pub fn growth(is_wide: bool) -> Self {
        Self(Kind::Event(WORLD_EVENT_CROP_GROWTH, i32::from(is_wide)))
    }

    #[must_use]
    pub fn wind_burst() -> Self {
        Self(Kind::Event(WORLD_EVENT_WIND_BURST, 0))
    }

    #[must_use]
    pub fn snowball() -> Self {
        Self(Kind::Event(WORLD_EVENT_PARTICLE | SNOWBALL, 0))
    }

    #[must_use]
    pub fn broken_item(item: &ItemStack) -> Self {
        let event = WORLD_EVENT_PARTICLE | BROKEN_ITEM;
        let metadata = i32::from(item.metadata.to_le_bytes()[0]);
        Self(Kind::Event(event, item.network_id << 16 | metadata))
    }

    #[must_use]
    pub fn broken_block(block: u32) -> Self {
        let event = WORLD_EVENT_DESTROY_BLOCK_SILENTLY;
        Self(Kind::Event(event, block.cast_signed()))
    }

    #[must_use]
    pub fn number(self, name: &str, value: f32) -> Self {
        self.with(name, Variable::Number(value), value.is_finite())
    }

    #[must_use]
    pub fn vector(self, name: &str, value: [f32; 3]) -> Self {
        let is_valid = value.iter().all(|axis| axis.is_finite());
        self.with(name, Variable::Vector(value), is_valid)
    }

    #[must_use]
    pub fn colour(self, name: &str, [red, green, blue]: [u8; 3]) -> Self {
        let part = |part: u8| f32::from(part) / 255.0;
        let value = Variable::Colour([part(red), part(green), part(blue), 1.0]);
        self.with(name, value, true)
    }

    fn coloured(event: i32, colour: [u8; 3]) -> Self {
        Self(Kind::Event(event, argb(colour)))
    }

    fn with(mut self, name: &str, value: Variable, is_valid: bool) -> Self {
        let is_word = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
        if let Kind::Named(_, variables) = &mut self.0
            && variables.len() < MAX_PARTICLE_VARIABLES
            && is_valid
            && is_valid_name(name)
            && name.chars().all(is_word)
        {
            variables.push((name.to_owned(), value));
        }
        self
    }

    pub(crate) fn has_valid_block(&self, blocks: &BlockPalette) -> bool {
        match self.0 {
            Kind::Event(WORLD_EVENT_DESTROY_BLOCK_SILENTLY, block) => {
                blocks.state(block.cast_unsigned()).is_some()
            }
            _ => true,
        }
    }

    pub(crate) fn at(&self, position: [f32; 3]) -> Option<GamePacket> {
        if !position.iter().all(|axis| axis.is_finite()) {
            return None;
        }
        match &self.0 {
            Kind::Named(name, variables) => is_valid_name(name).then(|| {
                GamePacket::SpawnParticle(SpawnParticle {
                    name: name.clone(),
                    position,
                    variables: (!variables.is_empty()).then(|| written(variables)),
                })
            }),
            Kind::Event(event, data) => Some(GamePacket::WorldEvent(WorldEvent {
                event: *event,
                position,
                data: *data,
            })),
        }
    }
}

pub(crate) fn argb([red, green, blue]: [u8; 3]) -> i32 {
    i32::from_be_bytes([u8::MAX, red, green, blue])
}

pub(crate) fn is_valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_PARTICLE_NAME_BYTES
}

fn written(variables: &[(String, Variable)]) -> String {
    let float = |value: f32| json!({ "type": "float", "value": value });
    let members = |names: &[&str], values: &[f32]| {
        let members = names.iter().zip(values);
        let members = members.map(|(name, value)| json!({ "name": name, "value": float(*value) }));
        json!({ "type": "member_array", "value": members.collect::<Vec<_>>() })
    };
    let variables = variables.iter().map(|(name, variable)| {
        let value = match variable {
            Variable::Number(value) => float(*value),
            Variable::Vector(axes) => members(&[".x", ".y", ".z"], axes),
            Variable::Colour(parts) => members(&[".r", ".g", ".b", ".a"], parts),
        };
        json!({ "name": format!("variable.{name}"), "value": value })
    });
    Value::Array(variables.collect()).to_string()
}
