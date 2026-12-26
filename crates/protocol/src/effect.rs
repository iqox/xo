use xo_binary::Writer;

use crate::error::ProtocolError;

pub const WORLD_EVENT_FRAME_FILLED: i32 = 1040;
pub const WORLD_EVENT_FRAME_BROKEN: i32 = 1041;
pub const WORLD_EVENT_FRAME_EMPTIED: i32 = 1043;
pub const WORLD_EVENT_FRAME_TURNED: i32 = 1044;
pub const WORLD_EVENT_DESTROY_BLOCK: i32 = 2001;
pub const WORLD_EVENT_SPLASH: i32 = 2002;
pub const WORLD_EVENT_WIND_BURST: i32 = 3614;
pub const WORLD_EVENT_CROP_GROWTH: i32 = 2005;
pub const WORLD_EVENT_DESTROY_BLOCK_SILENTLY: i32 = 2021;
pub const WORLD_EVENT_START_RAIN: i32 = 3001;
pub const WORLD_EVENT_START_THUNDER: i32 = 3002;
pub const WORLD_EVENT_STOP_RAIN: i32 = 3003;
pub const WORLD_EVENT_STOP_THUNDER: i32 = 3004;
pub const WORLD_EVENT_START_CRACKS: i32 = 3600;
pub const WORLD_EVENT_STOP_CRACKS: i32 = 3601;
pub const WORLD_EVENT_UPDATE_CRACKS: i32 = 3602;
pub const WORLD_EVENT_HIT_BLOCK: [i32; 6] = [3603, 3604, 3605, 3606, 3607, 3608];
pub const WORLD_EVENT_PARTICLE: i32 = 0x4000;
pub const SOUND_PLACE: &str = "place";
pub const SOUND_HIT: &str = "hit";
pub const SOUND_SMALL_FALL: &str = "fall.small";
pub const SOUND_BIG_FALL: &str = "fall.big";
pub const SOUND_TOOL_BREAK: &str = "break";
pub const SOUND_DOOR_OPEN: &str = "door.open";
pub const SOUND_DOOR_CLOSE: &str = "door.close";
pub const SOUND_TRAPDOOR_OPEN: &str = "trapdoor.open";
pub const SOUND_TRAPDOOR_CLOSE: &str = "trapdoor.close";
pub const SOUND_FENCE_GATE_OPEN: &str = "fence_gate.open";
pub const SOUND_FENCE_GATE_CLOSE: &str = "fence_gate.close";
pub const SOUND_BUTTON_PRESS: &str = "button.click_on";
pub const SOUND_BUTTON_RELEASE: &str = "button.click_off";
pub const SOUND_POWER_ON: &str = "power.on";
pub const SOUND_POWER_OFF: &str = "power.off";
pub const SOUND_CHEST_OPEN: &str = "chest.open";
pub const SOUND_CHEST_CLOSE: &str = "chest.closed";
pub const SOUND_SHULKER_BOX_OPEN: &str = "shulkerbox.open";
pub const SOUND_SHULKER_BOX_CLOSE: &str = "shulkerbox.closed";
pub const SOUND_BERRIES_PICKED: &str = "block.sweet_berry_bush.pick";
pub const SOUND_BARREL_OPEN: &str = "block.barrel.open";
pub const SOUND_BARREL_CLOSE: &str = "block.barrel.close";
pub const BLOCK_EVENT_LID: i32 = 1;

const NO_ACTOR_TYPE: &str = ":";
const PLAYER_TYPE: &str = "minecraft:player";
const NO_ACTOR_ID: i64 = -1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldEvent {
    pub event: i32,
    pub position: [f32; 3],
    pub data: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockEvent {
    pub position: [i32; 3],
    pub event: i32,
    pub data: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldSound {
    pub sound: &'static str,
    pub position: [f32; 3],
    pub data: i32,
    pub is_from_player: bool,
}

pub(crate) fn write_world_event(writer: &mut Writer<'_>, event: &WorldEvent) {
    writer.write_var_i32(event.event);
    for axis in event.position {
        writer.write_f32_le(axis);
    }
    writer.write_var_i32(event.data);
}

pub(crate) fn write_block_event(writer: &mut Writer<'_>, event: &BlockEvent) {
    for value in event.position.into_iter().chain([event.event, event.data]) {
        writer.write_var_i32(value);
    }
}

pub(crate) fn write_world_sound(
    writer: &mut Writer<'_>,
    sound: &WorldSound,
) -> Result<(), ProtocolError> {
    writer.write_str(sound.sound)?;
    for axis in sound.position {
        writer.write_f32_le(axis);
    }
    writer.write_var_i32(sound.data);
    writer.write_str(if sound.is_from_player {
        PLAYER_TYPE
    } else {
        NO_ACTOR_TYPE
    })?;
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_i64_le(NO_ACTOR_ID);
    writer.write_bool(false);
    Ok(())
}
