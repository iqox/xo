use std::sync::Arc;

use xo_binary::Writer;

use crate::actor::{ActorMetadata, UpdateAbilities, write_ability_data, write_metadata};
use crate::error::ProtocolError;
use crate::game::GameMode;
use crate::inventory::{ItemInstance, write_item_instance};
use crate::item::write_len;
use crate::skin::{Skin, write_skin};

pub const BUILD_PLATFORM_UNKNOWN: i32 = -1;
pub const MOVE_FLAG_ON_GROUND: u8 = 1;
pub const MOVE_FLAG_TELEPORT: u8 = 2;
pub const PLAYER_LIST_COLOUR: u32 = 0xffff_ffff;
pub const ANIMATE_SWING_ARM: u8 = 1;
pub const ANIMATE_WAKE_UP: u8 = 3;
pub const ANIMATE_CRITICAL_HIT: u8 = 4;
pub const ANIMATE_MAGIC_HIT: u8 = 5;

const PLAYER_LIST_ADD: u8 = 0;
const PLAYER_LIST_REMOVE: u8 = 1;
const ROTATION_STEP: f32 = 360.0 / 256.0;

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerListEntry {
    pub uuid: [u8; 16],
    pub unique_id: i64,
    pub name: String,
    pub xuid: String,
    pub play_fab_id: String,
    pub skin: Arc<Skin>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayerList {
    Add(Vec<PlayerListEntry>),
    Remove(Vec<[u8; 16]>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddPlayer {
    pub uuid: [u8; 16],
    pub name: String,
    pub runtime_id: u64,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
    pub held: ItemInstance,
    pub shield_runtime_id: i32,
    pub game_mode: GameMode,
    pub metadata: ActorMetadata,
    pub abilities: UpdateAbilities,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveActorAbsolute {
    pub runtime_id: u64,
    pub flags: u8,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Animate {
    pub action: u8,
    pub runtime_id: u64,
    pub data: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeldItemUpdate {
    pub runtime_id: u64,
    pub item: ItemInstance,
    pub shield_runtime_id: i32,
    pub hotbar_slot: u8,
    pub window: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MobArmourEquipment {
    pub runtime_id: u64,
    pub armour: [ItemInstance; 4],
    pub shield_runtime_id: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RemoveActor {
    pub unique_id: i64,
}

pub(crate) fn write_vec3(writer: &mut Writer<'_>, vector: [f32; 3]) {
    for axis in vector {
        writer.write_f32_le(axis);
    }
}

#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn rotation_byte(degrees: f32) -> u8 {
    if !degrees.is_finite() {
        return 0;
    }
    (degrees.rem_euclid(360.0) / ROTATION_STEP) as u8
}

pub(crate) fn write_player_list(
    writer: &mut Writer<'_>,
    list: &PlayerList,
) -> Result<(), ProtocolError> {
    match list {
        PlayerList::Add(entries) => {
            write_len(writer, entries.len())?;
            for entry in entries {
                writer.write_var_u32(1);
                writer.write_u8(PLAYER_LIST_ADD);
                writer.write_uuid(entry.uuid);
                writer.write_var_i64(entry.unique_id);
                writer.write_str(&entry.name)?;
                writer.write_str(&entry.xuid)?;
                writer.write_str(&entry.play_fab_id)?;
                writer.write_str("")?;
                writer.write_i32_le(BUILD_PLATFORM_UNKNOWN);
                write_skin(writer, &entry.skin)?;
                writer.write_bool(false);
                writer.write_bool(false);
                writer.write_bool(false);
                writer.write_u32_be(PLAYER_LIST_COLOUR);
            }
        }
        PlayerList::Remove(uuids) => {
            write_len(writer, uuids.len())?;
            for uuid in uuids {
                writer.write_var_u32(0);
                writer.write_u8(PLAYER_LIST_REMOVE);
                writer.write_uuid(*uuid);
            }
        }
    }
    Ok(())
}

pub(crate) fn write_add_player(
    writer: &mut Writer<'_>,
    player: &AddPlayer,
) -> Result<(), ProtocolError> {
    writer.write_uuid(player.uuid);
    writer.write_str(&player.name)?;
    writer.write_var_u64(player.runtime_id);
    writer.write_str("")?;
    write_vec3(writer, player.position);
    write_vec3(writer, [0.0; 3]);
    writer.write_f32_le(player.pitch);
    writer.write_f32_le(player.yaw);
    writer.write_f32_le(player.head_yaw);
    write_item_instance(writer, &player.held, player.shield_runtime_id)?;
    writer.write_var_i32(player.game_mode.to_wire());
    write_metadata(writer, &player.metadata)?;
    writer.write_var_u32(0);
    writer.write_var_u32(0);
    write_ability_data(writer, &player.abilities)?;
    writer.write_var_u32(0);
    writer.write_bool(false);
    writer.write_str("")?;
    writer.write_i32_le(BUILD_PLATFORM_UNKNOWN);
    Ok(())
}

pub(crate) fn write_move_actor_absolute(writer: &mut Writer<'_>, movement: &MoveActorAbsolute) {
    writer.write_var_u64(movement.runtime_id);
    writer.write_u8(movement.flags);
    write_vec3(writer, movement.position);
    for angle in movement.rotation {
        writer.write_u8(rotation_byte(angle));
    }
}

pub(crate) fn write_animate(writer: &mut Writer<'_>, animate: &Animate) {
    writer.write_u8(animate.action);
    writer.write_var_u64(animate.runtime_id);
    writer.write_f32_le(animate.data.into());
    writer.write_bool(false);
    writer.write_u8(0);
}

pub(crate) fn write_held_item_update(
    writer: &mut Writer<'_>,
    update: &HeldItemUpdate,
) -> Result<(), ProtocolError> {
    writer.write_var_u64(update.runtime_id);
    write_item_instance(writer, &update.item, update.shield_runtime_id)?;
    writer.write_u8(update.hotbar_slot);
    writer.write_u8(update.hotbar_slot);
    writer.write_u8(update.window);
    Ok(())
}

pub(crate) fn write_mob_armour_equipment(
    writer: &mut Writer<'_>,
    equipment: &MobArmourEquipment,
) -> Result<(), ProtocolError> {
    writer.write_var_u64(equipment.runtime_id);
    for item in &equipment.armour {
        write_item_instance(writer, item, equipment.shield_runtime_id)?;
    }
    write_item_instance(writer, &ItemInstance::empty(), equipment.shield_runtime_id)
}
