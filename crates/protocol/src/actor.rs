use std::collections::BTreeMap;

use xo_binary::Writer;

use crate::error::ProtocolError;
use crate::item::write_len;

pub const METADATA_FLAGS: u32 = 0;
pub const METADATA_NAME: u32 = 4;
pub const METADATA_ALWAYS_SHOW_NAME: u32 = 81;
pub const METADATA_AIR_SUPPLY: u32 = 7;
pub const METADATA_PLAYER_FLAGS: u32 = 26;
pub const METADATA_MAX_AIR_SUPPLY: u32 = 42;
pub const METADATA_WIDTH: u32 = 53;
pub const METADATA_HEIGHT: u32 = 54;
pub const METADATA_FLAGS_TWO: u32 = 92;

pub const ACTOR_FLAG_SNEAKING: u32 = 1;
pub const ACTOR_FLAG_SPRINTING: u32 = 3;
pub const ACTOR_FLAG_SHOW_NAME: u32 = 14;
pub const ACTOR_FLAG_ALWAYS_SHOW_NAME: u32 = 15;
pub const ACTOR_FLAG_CLIMB: u32 = 19;
pub const ACTOR_FLAG_BREATHING: u32 = 35;
pub const ACTOR_FLAG_GLIDING: u32 = 32;
pub const ACTOR_FLAG_HAS_GRAVITY: u32 = 49;
pub const ACTOR_FLAG_SWIMMING: u32 = 57;
pub const ACTOR_FLAG_CRAWLING: u32 = 114;

pub const ABILITY_BUILD: u32 = 1 << 0;
pub const ABILITY_MINE: u32 = 1 << 1;
pub const ABILITY_DOORS_AND_SWITCHES: u32 = 1 << 2;
pub const ABILITY_OPEN_CONTAINERS: u32 = 1 << 3;
pub const ABILITY_ATTACK_PLAYERS: u32 = 1 << 4;
pub const ABILITY_ATTACK_MOBS: u32 = 1 << 5;
pub const ABILITY_INVULNERABLE: u32 = 1 << 8;
pub const ABILITY_FLYING: u32 = 1 << 9;
pub const ABILITY_MAY_FLY: u32 = 1 << 10;
pub const ABILITY_INSTANT_BUILD: u32 = 1 << 11;
pub const ABILITY_ALL: u32 = (1 << 20) - 1;
pub const ABILITY_LAYER_BASE: u16 = 1;
pub const PERMISSION_MEMBER: u8 = 1;
pub const COMMAND_PERMISSION_ANY: u8 = 0;
pub const BASE_FLY_SPEED: f32 = 0.05;
pub const BASE_VERTICAL_FLY_SPEED: f32 = 1.0;
pub const BASE_WALK_SPEED: f32 = 0.1;

pub const ATTRIBUTE_MOVEMENT: &str = "minecraft:movement";

const TYPE_BYTE: u32 = 0;
const TYPE_SHORT: u32 = 1;
const TYPE_INT: u32 = 2;
const TYPE_FLOAT: u32 = 3;
const TYPE_STRING: u32 = 4;
const TYPE_LONG: u32 = 7;

#[derive(Clone, Debug, PartialEq)]
pub enum MetadataValue {
    Byte(u8),
    Short(i16),
    Int(i32),
    Float(f32),
    String(String),
    Long(i64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActorMetadata(pub BTreeMap<u32, MetadataValue>);

impl ActorMetadata {
    pub fn set_flag(&mut self, flag: u32) {
        let key = if flag < 64 {
            METADATA_FLAGS
        } else {
            METADATA_FLAGS_TWO
        };
        let bit = 1_i64 << (flag % 64);
        let current = match self.0.get(&key) {
            Some(MetadataValue::Long(value)) => *value,
            _ => 0,
        };
        self.0.insert(key, MetadataValue::Long(current | bit));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SetActorData {
    pub runtime_id: u64,
    pub metadata: ActorMetadata,
    pub tick: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbilityLayer {
    pub kind: u16,
    pub abilities: u32,
    pub values: u32,
    pub fly_speed: f32,
    pub vertical_fly_speed: f32,
    pub walk_speed: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateAbilities {
    pub unique_id: i64,
    pub player_permissions: u8,
    pub command_permissions: u8,
    pub layers: Vec<AbilityLayer>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub min: f32,
    pub max: f32,
    pub value: f32,
    pub default_min: f32,
    pub default_max: f32,
    pub default: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateAttributes {
    pub runtime_id: u64,
    pub attributes: Vec<Attribute>,
    pub tick: u64,
}

pub(crate) fn write_set_actor_data(
    writer: &mut Writer<'_>,
    data: &SetActorData,
) -> Result<(), ProtocolError> {
    writer.write_var_u64(data.runtime_id);
    write_metadata(writer, &data.metadata)?;
    writer.write_var_u32(0);
    writer.write_var_u32(0);
    writer.write_var_u64(data.tick);
    Ok(())
}

pub(crate) fn write_metadata(
    writer: &mut Writer<'_>,
    metadata: &ActorMetadata,
) -> Result<(), ProtocolError> {
    write_len(writer, metadata.0.len())?;
    for (key, value) in &metadata.0 {
        writer.write_var_u32(*key);
        let kind = match value {
            MetadataValue::Byte(_) => TYPE_BYTE,
            MetadataValue::Short(_) => TYPE_SHORT,
            MetadataValue::Int(_) => TYPE_INT,
            MetadataValue::Float(_) => TYPE_FLOAT,
            MetadataValue::String(_) => TYPE_STRING,
            MetadataValue::Long(_) => TYPE_LONG,
        };
        writer.write_var_u32(kind);
        writer.write_u8(u8::try_from(kind).unwrap_or_default());
        match value {
            MetadataValue::Byte(value) => writer.write_u8(*value),
            MetadataValue::Short(value) => writer.write_i16_le(*value),
            MetadataValue::Int(value) => writer.write_var_i32(*value),
            MetadataValue::Float(value) => writer.write_f32_le(*value),
            MetadataValue::String(value) => writer.write_str(value)?,
            MetadataValue::Long(value) => writer.write_var_i64(*value),
        }
    }
    Ok(())
}

pub(crate) fn write_ability_data(
    writer: &mut Writer<'_>,
    update: &UpdateAbilities,
) -> Result<(), ProtocolError> {
    writer.write_i64_le(update.unique_id);
    writer.write_u8(update.player_permissions);
    writer.write_u8(update.command_permissions);
    write_len(writer, update.layers.len())?;
    for layer in &update.layers {
        writer.write_u16_le(layer.kind);
        writer.write_u32_le(layer.abilities);
        writer.write_u32_le(layer.values);
        writer.write_f32_le(layer.fly_speed);
        writer.write_f32_le(layer.vertical_fly_speed);
        writer.write_f32_le(layer.walk_speed);
    }
    Ok(())
}

pub(crate) fn write_update_attributes(
    writer: &mut Writer<'_>,
    update: &UpdateAttributes,
) -> Result<(), ProtocolError> {
    writer.write_var_u64(update.runtime_id);
    write_len(writer, update.attributes.len())?;
    for attribute in &update.attributes {
        writer.write_f32_le(attribute.min);
        writer.write_f32_le(attribute.max);
        writer.write_f32_le(attribute.value);
        writer.write_f32_le(attribute.default_min);
        writer.write_f32_le(attribute.default_max);
        writer.write_f32_le(attribute.default);
        writer.write_str(&attribute.name)?;
        writer.write_var_u32(0);
    }
    writer.write_var_u64(update.tick);
    Ok(())
}
