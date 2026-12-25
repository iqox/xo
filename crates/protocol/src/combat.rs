use xo_binary::{Reader, Writer};

use crate::error::ProtocolError;
use crate::interaction::read_vec3;
use crate::player::write_vec3;

pub const RESPAWN_SEARCHING: u8 = 0;
pub const RESPAWN_READY: u8 = 1;
pub const RESPAWN_CLIENT_READY: u8 = 2;

pub const PLAYER_ACTION_STOP_SLEEPING: i32 = 6;
pub const PLAYER_ACTION_RESPAWN: i32 = 7;

const EFFECT_ADDED: u8 = 1;
const EFFECT_CHANGED: u8 = 2;
const EFFECT_REMOVED: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Respawn {
    pub position: [f32; 3],
    pub state: u8,
    pub runtime_id: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlayerAction {
    pub runtime_id: u64,
    pub action: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeathInfo {
    pub cause: String,
    pub parameters: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EffectChange {
    Added,
    Changed,
    Removed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MobEffect {
    pub runtime_id: u64,
    pub change: EffectChange,
    pub effect: i32,
    pub amplifier: i32,
    pub has_particles: bool,
    pub ticks: i32,
}

pub(crate) fn read_respawn(reader: &mut Reader<'_>) -> Result<Respawn, ProtocolError> {
    Ok(Respawn {
        position: read_vec3(reader)?,
        state: reader.read_u8()?,
        runtime_id: reader.read_var_u64()?,
    })
}

pub(crate) fn write_respawn(writer: &mut Writer<'_>, respawn: &Respawn) {
    write_vec3(writer, respawn.position);
    writer.write_u8(respawn.state);
    writer.write_var_u64(respawn.runtime_id);
}

pub(crate) fn read_player_action(reader: &mut Reader<'_>) -> Result<PlayerAction, ProtocolError> {
    let runtime_id = reader.read_var_u64()?;
    let action = reader.read_var_i32()?;
    for _ in 0..7 {
        reader.read_var_i32()?;
    }
    Ok(PlayerAction { runtime_id, action })
}

pub(crate) fn write_death_info(
    writer: &mut Writer<'_>,
    death: &DeathInfo,
) -> Result<(), ProtocolError> {
    let count = u32::try_from(death.parameters.len())
        .map_err(|_| ProtocolError::CollectionTooLarge(death.parameters.len()))?;
    writer.write_str(&death.cause)?;
    writer.write_var_u32(count);
    for parameter in &death.parameters {
        writer.write_str(parameter)?;
    }
    Ok(())
}

pub(crate) fn write_mob_effect(writer: &mut Writer<'_>, effect: &MobEffect) {
    writer.write_var_u64(effect.runtime_id);
    writer.write_u8(match effect.change {
        EffectChange::Added => EFFECT_ADDED,
        EffectChange::Changed => EFFECT_CHANGED,
        EffectChange::Removed => EFFECT_REMOVED,
    });
    writer.write_var_i32(effect.effect);
    writer.write_var_i32(effect.amplifier);
    writer.write_bool(effect.has_particles);
    writer.write_var_i32(effect.ticks);
    writer.write_var_u64(0);
    writer.write_bool(false);
}
