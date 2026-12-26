use std::collections::BTreeMap;

use xo_binary::Writer;
use xo_nbt::{NbtEncoding, NbtTag};

use crate::error::ProtocolError;
use crate::inventory::{ItemInstance, write_item_instance};
use crate::item::write_len;
use crate::player::write_vec3;

pub const METADATA_FLAGS: u32 = 0;
pub const METADATA_VARIANT: u32 = 2;
pub const METADATA_NAME: u32 = 4;
pub const METADATA_AIR_SUPPLY: u32 = 7;
pub const METADATA_EFFECT_COLOUR: u32 = 8;
pub const METADATA_FIREWORK: u32 = 16;
pub const METADATA_PLAYER_FLAGS: u32 = 26;
pub const METADATA_BED_POSITION: u32 = 28;
pub const PLAYER_FLAG_SLEEPING: u8 = 1 << 1;
pub const METADATA_SCALE: u32 = 38;
pub const METADATA_MAX_AIR_SUPPLY: u32 = 42;
pub const METADATA_WIDTH: u32 = 53;
pub const METADATA_HEIGHT: u32 = 54;
pub const METADATA_CLOUD_RADIUS: u32 = 61;
pub const METADATA_CLOUD_WAITING: u32 = 62;
pub const METADATA_CLOUD_PARTICLE: u32 = 63;
pub const METADATA_ALWAYS_SHOW_NAME: u32 = 81;
pub const METADATA_TEXT_BELOW_NAME: u32 = 84;
pub const METADATA_FLAGS_TWO: u32 = 92;
pub const METADATA_CLOUD_DURATION: u32 = 95;
pub const METADATA_CLOUD_RADIUS_PER_TICK: u32 = 97;
pub const METADATA_CLOUD_RADIUS_ON_PICKUP: u32 = 98;
pub const METADATA_VISIBLE_EFFECTS: u32 = 131;

pub const ACTOR_FLAG_ON_FIRE: u32 = 0;
pub const ACTOR_FLAG_SNEAKING: u32 = 1;
pub const ACTOR_FLAG_SPRINTING: u32 = 3;
pub const ACTOR_FLAG_USING_ITEM: u32 = 4;
pub const ACTOR_FLAG_INVISIBLE: u32 = 5;
pub const ACTOR_FLAG_SHOW_NAME: u32 = 14;
pub const ACTOR_FLAG_ALWAYS_SHOW_NAME: u32 = 15;
pub const ACTOR_FLAG_IMMOBILE: u32 = 16;
pub const ACTOR_FLAG_CLIMB: u32 = 19;
pub const ACTOR_FLAG_BREATHING: u32 = 35;
pub const ACTOR_FLAG_GLIDING: u32 = 32;
pub const ACTOR_FLAG_HAS_COLLISION: u32 = 48;
pub const ACTOR_FLAG_HAS_GRAVITY: u32 = 49;
pub const ACTOR_FLAG_SWIMMING: u32 = 57;
pub const ACTOR_FLAG_CRAWLING: u32 = 114;

pub const ABILITY_BUILD: u32 = 1 << 0;
pub const ABILITY_MINE: u32 = 1 << 1;
pub const ABILITY_DOORS_AND_SWITCHES: u32 = 1 << 2;
pub const ABILITY_OPEN_CONTAINERS: u32 = 1 << 3;
pub const ABILITY_ATTACK_PLAYERS: u32 = 1 << 4;
pub const ABILITY_ATTACK_MOBS: u32 = 1 << 5;
pub const ABILITY_OPERATOR_COMMANDS: u32 = 1 << 6;
pub const ABILITY_TELEPORT: u32 = 1 << 7;
pub const ABILITY_INVULNERABLE: u32 = 1 << 8;
pub const ABILITY_FLYING: u32 = 1 << 9;
pub const ABILITY_MAY_FLY: u32 = 1 << 10;
pub const ABILITY_INSTANT_BUILD: u32 = 1 << 11;
pub const ABILITY_NO_CLIP: u32 = 1 << 17;
pub const ABILITY_ALL: u32 = (1 << 20) - 1;
pub const ABILITY_LAYER_BASE: u16 = 1;
pub const PERMISSION_MEMBER: u8 = 1;
pub const PERMISSION_OPERATOR: u8 = 2;
pub const COMMAND_PERMISSION_ANY: u8 = 0;
pub const COMMAND_PERMISSION_GAME_DIRECTORS: u8 = 1;
pub const BASE_FLY_SPEED: f32 = 0.05;
pub const BASE_VERTICAL_FLY_SPEED: f32 = 1.0;
pub const BASE_WALK_SPEED: f32 = 0.1;

pub const ACTOR_EVENT_HURT: u8 = 2;
pub const ACTOR_EVENT_DEATH: u8 = 3;
pub const ACTOR_EVENT_FIREWORK: u8 = 25;
pub const ACTOR_EVENT_STACK_SIZE: u8 = 69;

pub const ATTRIBUTE_ABSORPTION: &str = "minecraft:absorption";
pub const ATTRIBUTE_EXHAUSTION: &str = "minecraft:player.exhaustion";
pub const ATTRIBUTE_EXPERIENCE: &str = "minecraft:player.experience";
pub const ATTRIBUTE_EXPERIENCE_LEVEL: &str = "minecraft:player.level";
pub const ATTRIBUTE_FOOD: &str = "minecraft:player.hunger";
pub const ATTRIBUTE_HEALTH: &str = "minecraft:health";
pub const ATTRIBUTE_MOVEMENT: &str = "minecraft:movement";
pub const ATTRIBUTE_SATURATION: &str = "minecraft:player.saturation";

const TYPE_BYTE: u32 = 0;
const TYPE_SHORT: u32 = 1;
const TYPE_INT: u32 = 2;
const TYPE_FLOAT: u32 = 3;
const TYPE_STRING: u32 = 4;
const TYPE_COMPOUND: u32 = 5;
const TYPE_BLOCK_POSITION: u32 = 6;
const TYPE_LONG: u32 = 7;

#[derive(Clone, Debug, PartialEq)]
pub enum MetadataValue {
    Byte(u8),
    Short(i16),
    Int(i32),
    Float(f32),
    String(String),
    Compound(NbtTag),
    BlockPosition([i32; 3]),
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

#[derive(Clone, Debug, PartialEq)]
pub struct AddPainting {
    pub runtime_id: u64,
    pub position: [f32; 3],
    pub direction: i32,
    pub motive: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddActor {
    pub runtime_id: u64,
    pub kind: String,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub rotation: [f32; 3],
    pub metadata: ActorMetadata,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddItemActor {
    pub runtime_id: u64,
    pub item: ItemInstance,
    pub shield_runtime_id: i32,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub metadata: ActorMetadata,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TakeItemActor {
    pub item_runtime_id: u64,
    pub taker_runtime_id: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActorEvent {
    pub runtime_id: u64,
    pub event: u8,
    pub data: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetActorMotion {
    pub runtime_id: u64,
    pub velocity: [f32; 3],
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

pub(crate) fn write_add_painting(
    writer: &mut Writer<'_>,
    painting: &AddPainting,
) -> Result<(), ProtocolError> {
    writer.write_var_i64(i64::try_from(painting.runtime_id).unwrap_or(i64::MAX));
    writer.write_var_u64(painting.runtime_id);
    write_vec3(writer, painting.position);
    writer.write_var_i32(painting.direction);
    writer.write_str(&painting.motive)?;
    Ok(())
}

pub(crate) fn write_add_actor(
    writer: &mut Writer<'_>,
    actor: &AddActor,
) -> Result<(), ProtocolError> {
    writer.write_var_i64(i64::try_from(actor.runtime_id).unwrap_or(i64::MAX));
    writer.write_var_u64(actor.runtime_id);
    writer.write_str(&actor.kind)?;
    write_vec3(writer, actor.position);
    write_vec3(writer, actor.velocity);
    let [pitch, yaw, head_yaw] = actor.rotation;
    for angle in [pitch, yaw, head_yaw, yaw] {
        writer.write_f32_le(angle);
    }
    write_len(writer, 0)?;
    write_metadata(writer, &actor.metadata)?;
    let (integers, floats, links) = (0, 0, 0);
    for length in [integers, floats, links] {
        write_len(writer, length)?;
    }
    writer.write_bool(false);
    Ok(())
}

pub(crate) fn write_add_item_actor(
    writer: &mut Writer<'_>,
    actor: &AddItemActor,
) -> Result<(), ProtocolError> {
    writer.write_var_i64(i64::try_from(actor.runtime_id).unwrap_or(i64::MAX));
    writer.write_var_u64(actor.runtime_id);
    write_item_instance(writer, &actor.item, actor.shield_runtime_id)?;
    write_vec3(writer, actor.position);
    write_vec3(writer, actor.velocity);
    write_metadata(writer, &actor.metadata)?;
    writer.write_bool(false);
    Ok(())
}

pub(crate) fn write_take_item_actor(writer: &mut Writer<'_>, take: &TakeItemActor) {
    writer.write_var_u64(take.item_runtime_id);
    writer.write_var_u64(take.taker_runtime_id);
}

pub(crate) fn write_actor_event(writer: &mut Writer<'_>, event: &ActorEvent) {
    writer.write_var_u64(event.runtime_id);
    writer.write_u8(event.event);
    writer.write_var_i32(event.data);
    writer.write_bool(false);
}

pub(crate) fn write_set_actor_motion(writer: &mut Writer<'_>, motion: &SetActorMotion) {
    writer.write_var_u64(motion.runtime_id);
    write_vec3(writer, motion.velocity);
    writer.write_var_u64(0);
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
            MetadataValue::Compound(_) => TYPE_COMPOUND,
            MetadataValue::BlockPosition(_) => TYPE_BLOCK_POSITION,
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
            MetadataValue::Compound(value) => {
                xo_nbt::encode(writer, NbtEncoding::NetworkLittleEndian, "", value)?;
            }
            MetadataValue::BlockPosition(value) => {
                for axis in value {
                    writer.write_var_i32(*axis);
                }
            }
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
