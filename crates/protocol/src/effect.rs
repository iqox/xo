use xo_binary::Writer;

use crate::error::ProtocolError;

pub const WORLD_EVENT_DESTROY_BLOCK: i32 = 2001;
pub const SOUND_PLACE: &str = "place";

const NO_ACTOR_TYPE: &str = ":";
const NO_ACTOR_ID: i64 = -1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldEvent {
    pub event: i32,
    pub position: [f32; 3],
    pub data: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldSound {
    pub sound: &'static str,
    pub position: [f32; 3],
    pub data: i32,
}

pub(crate) fn write_world_event(writer: &mut Writer<'_>, event: &WorldEvent) {
    writer.write_var_i32(event.event);
    for axis in event.position {
        writer.write_f32_le(axis);
    }
    writer.write_var_i32(event.data);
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
    writer.write_str(NO_ACTOR_TYPE)?;
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_i64_le(NO_ACTOR_ID);
    writer.write_bool(false);
    Ok(())
}
