use xo_binary::{Reader, Writer};

use crate::error::ProtocolError;
use crate::item::write_len;

pub const MAX_FORM_RESPONSE_BYTES: usize = 10_240;
pub const SIDEBAR_SLOT: &str = "sidebar";
pub const PLAYER_LIST_SLOT: &str = "list";
pub const BELOW_NAME_SLOT: &str = "belowname";

const TITLE_CLEAR: i32 = 0;
const TITLE_RESET: i32 = 1;
const TITLE_TITLE: i32 = 2;
const TITLE_SUBTITLE: i32 = 3;
const TITLE_ACTION_BAR: i32 = 4;
const TITLE_TIMES: i32 = 5;

const ANY_CRITERIA: &str = "dummy";
const ASCENDING: i32 = 0;
const SCORE_REMOVED: u32 = 0;
const SCORE_OF_PLAYER: u32 = 1;
const SCORE_OF_TEXT: u32 = 3;

const BOSS_SHOW: u8 = 0;
const BOSS_HIDE: u8 = 2;
const BOSS_PROGRESS: u8 = 4;
const BOSS_TITLE: u8 = 5;
const BOSS_STYLE: u8 = 7;

const SOUND_REPETITIONS: i32 = 0;
const SOUND_POSITION_SCALE: f32 = 8.0;
const OVERWORLD: u8 = 0;
const HUD_HIDE: i32 = 0;
const HUD_RESET: i32 = 1;
const MAX_EMOTE_TEXT_BYTES: usize = 256;
const EMOTE_FROM_SERVER: u8 = 1;
const EMOTE_WITHOUT_CHAT: u8 = 2;
const NO_ACTOR_ID: i64 = -1;

const FORM_CLOSED: u8 = 0;
const FORM_BUSY: u8 = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SetTitle {
    Clear,
    Reset,
    Title(String),
    Subtitle(String),
    ActionBar(String),
    Times {
        fade_in: i32,
        stay: i32,
        fade_out: i32,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetDisplayObjective {
    pub slot: &'static str,
    pub objective: &'static str,
    pub title: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ScoreChange {
    Remove {
        id: i64,
        objective: &'static str,
    },
    Set {
        id: i64,
        objective: &'static str,
        score: i32,
        text: String,
    },
    SetPlayer {
        id: i64,
        unique_id: i64,
        objective: &'static str,
        score: i32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BossChange {
    Show,
    Hide,
    Progress,
    Title,
    Style,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BossEvent {
    pub unique_id: i64,
    pub change: BossChange,
    pub title: String,
    pub progress: f32,
    pub colour: u8,
    pub overlay: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ItemCooldown {
    pub category: String,
    pub ticks: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToastRequest {
    pub title: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaySound {
    pub name: String,
    pub position: [f32; 3],
    pub volume: f32,
    pub pitch: f32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StopSound {
    Named(String),
    All,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnParticle {
    pub name: String,
    pub position: [f32; 3],
    pub variables: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum HudElement {
    PaperDoll = 0,
    Armour = 1,
    ToolTips = 2,
    TouchControls = 3,
    Crosshair = 4,
    HotBar = 5,
    Health = 6,
    ExperienceBar = 7,
    Food = 8,
    AirBubbles = 9,
    HorseHealth = 10,
    Effects = 11,
    ItemText = 12,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetHud {
    pub elements: Vec<HudElement>,
    pub is_shown: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Emote {
    pub runtime_id: u64,
    pub emote: String,
    pub ticks: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transfer {
    pub address: String,
    pub port: u16,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormRequest {
    pub id: u32,
    pub json: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormAnswer {
    Submitted(String),
    Closed,
    Busy,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormResponse {
    pub id: u32,
    pub answer: FormAnswer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetworkStackLatency {
    pub timestamp: u64,
    pub needs_response: bool,
}

pub(crate) fn write_set_title(
    writer: &mut Writer<'_>,
    title: &SetTitle,
) -> Result<(), ProtocolError> {
    let (action, text, times) = match title {
        SetTitle::Clear => (TITLE_CLEAR, "", [0; 3]),
        SetTitle::Reset => (TITLE_RESET, "", [0; 3]),
        SetTitle::Title(text) => (TITLE_TITLE, text.as_str(), [0; 3]),
        SetTitle::Subtitle(text) => (TITLE_SUBTITLE, text.as_str(), [0; 3]),
        SetTitle::ActionBar(text) => (TITLE_ACTION_BAR, text.as_str(), [0; 3]),
        SetTitle::Times {
            fade_in,
            stay,
            fade_out,
        } => (TITLE_TIMES, "", [*fade_in, *stay, *fade_out]),
    };
    writer.write_var_i32(action);
    writer.write_str(text)?;
    for ticks in times {
        writer.write_var_i32(ticks);
    }
    for _ in 0..3 {
        writer.write_str("")?;
    }
    Ok(())
}

pub(crate) fn write_set_display_objective(
    writer: &mut Writer<'_>,
    display: &SetDisplayObjective,
) -> Result<(), ProtocolError> {
    writer.write_str(display.slot)?;
    writer.write_str(display.objective)?;
    writer.write_str(&display.title)?;
    writer.write_str(ANY_CRITERIA)?;
    writer.write_var_i32(ASCENDING);
    Ok(())
}

pub(crate) fn write_set_score(
    writer: &mut Writer<'_>,
    changes: &[ScoreChange],
) -> Result<(), ProtocolError> {
    let count = u32::try_from(changes.len())
        .map_err(|_| ProtocolError::CollectionTooLarge(changes.len()))?;
    writer.write_var_u32(count);
    for change in changes {
        match change {
            ScoreChange::Remove { id, objective } => {
                writer.write_var_u32(SCORE_REMOVED);
                writer.write_str("remove")?;
                writer.write_var_i64(*id);
                writer.write_bool(true);
                writer.write_str(objective)?;
            }
            ScoreChange::Set {
                id,
                objective,
                score,
                text,
            } => {
                writer.write_var_u32(SCORE_OF_TEXT);
                writer.write_str("changefakeplayer")?;
                writer.write_var_i64(*id);
                writer.write_str(objective)?;
                writer.write_i32_le(*score);
                writer.write_str(text)?;
            }
            ScoreChange::SetPlayer {
                id,
                unique_id,
                objective,
                score,
            } => {
                writer.write_var_u32(SCORE_OF_PLAYER);
                writer.write_str("changeplayer")?;
                writer.write_var_i64(*id);
                writer.write_str(objective)?;
                writer.write_i32_le(*score);
                writer.write_var_i64(*unique_id);
            }
        }
    }
    Ok(())
}

pub(crate) fn write_boss_event(
    writer: &mut Writer<'_>,
    event: &BossEvent,
) -> Result<(), ProtocolError> {
    writer.write_var_i64(event.unique_id);
    writer.write_u8(match event.change {
        BossChange::Show => BOSS_SHOW,
        BossChange::Hide => BOSS_HIDE,
        BossChange::Progress => BOSS_PROGRESS,
        BossChange::Title => BOSS_TITLE,
        BossChange::Style => BOSS_STYLE,
    });
    writer.write_str(&event.title)?;
    writer.write_str("")?;
    writer.write_f32_le(event.progress);
    writer.write_u8(event.colour);
    writer.write_u8(event.overlay);
    Ok(())
}

pub(crate) fn write_item_cooldown(
    writer: &mut Writer<'_>,
    cooldown: &ItemCooldown,
) -> Result<(), ProtocolError> {
    writer.write_str(&cooldown.category)?;
    writer.write_var_i32(cooldown.ticks);
    Ok(())
}

pub(crate) fn write_toast_request(
    writer: &mut Writer<'_>,
    toast: &ToastRequest,
) -> Result<(), ProtocolError> {
    writer.write_str(&toast.title)?;
    writer.write_str(&toast.message)?;
    Ok(())
}

pub(crate) fn write_play_sound(
    writer: &mut Writer<'_>,
    sound: &PlaySound,
) -> Result<(), ProtocolError> {
    writer.write_str(&sound.name)?;
    for axis in sound.position {
        writer.write_var_i32((axis * SOUND_POSITION_SCALE) as i32);
    }
    writer.write_f32_le(sound.volume);
    writer.write_f32_le(sound.pitch);
    writer.write_var_i32(SOUND_REPETITIONS);
    for _ in 0..5 {
        writer.write_bool(false);
    }
    Ok(())
}

pub(crate) fn write_stop_sound(
    writer: &mut Writer<'_>,
    stop: &StopSound,
) -> Result<(), ProtocolError> {
    writer.write_str(match stop {
        StopSound::Named(name) => name,
        StopSound::All => "",
    })?;
    writer.write_bool(*stop == StopSound::All);
    writer.write_bool(false);
    Ok(())
}

pub(crate) fn write_spawn_particle(
    writer: &mut Writer<'_>,
    particle: &SpawnParticle,
) -> Result<(), ProtocolError> {
    writer.write_u8(OVERWORLD);
    writer.write_var_i64(NO_ACTOR_ID);
    for axis in particle.position {
        writer.write_f32_le(axis);
    }
    writer.write_str(&particle.name)?;
    writer.write_bool(particle.variables.is_some());
    if let Some(variables) = particle.variables.as_deref() {
        writer.write_str(variables)?;
    }
    Ok(())
}

pub(crate) fn write_set_hud(writer: &mut Writer<'_>, hud: &SetHud) -> Result<(), ProtocolError> {
    write_len(writer, hud.elements.len())?;
    for element in &hud.elements {
        writer.write_var_i32(*element as i32);
    }
    writer.write_var_i32(if hud.is_shown { HUD_RESET } else { HUD_HIDE });
    Ok(())
}

pub(crate) fn write_emote(writer: &mut Writer<'_>, emote: &Emote) -> Result<(), ProtocolError> {
    writer.write_var_u64(emote.runtime_id);
    writer.write_str(&emote.emote)?;
    writer.write_var_u32(emote.ticks);
    writer.write_str("")?;
    writer.write_str("")?;
    writer.write_u8(EMOTE_FROM_SERVER | EMOTE_WITHOUT_CHAT);
    Ok(())
}

pub(crate) fn read_emote(reader: &mut Reader<'_>) -> Result<Emote, ProtocolError> {
    let runtime_id = reader.read_var_u64()?;
    let emote = reader.read_str(MAX_EMOTE_TEXT_BYTES)?.to_owned();
    let ticks = reader.read_var_u32()?;
    for _ in 0..2 {
        reader.read_str(MAX_EMOTE_TEXT_BYTES)?;
    }
    reader.read_u8()?;
    Ok(Emote {
        runtime_id,
        emote,
        ticks,
    })
}

pub(crate) fn write_transfer(
    writer: &mut Writer<'_>,
    transfer: &Transfer,
) -> Result<(), ProtocolError> {
    writer.write_str(&transfer.address)?;
    writer.write_u16_le(transfer.port);
    for _ in 0..3 {
        writer.write_bool(false);
    }
    Ok(())
}

pub(crate) fn write_form_request(
    writer: &mut Writer<'_>,
    form: &FormRequest,
) -> Result<(), ProtocolError> {
    writer.write_var_u32(form.id);
    writer.write_str(&form.json)?;
    Ok(())
}

pub(crate) fn read_form_response(reader: &mut Reader<'_>) -> Result<FormResponse, ProtocolError> {
    let id = reader.read_var_u32()?;
    let submitted = if reader.read_bool()? {
        Some(reader.read_str(MAX_FORM_RESPONSE_BYTES)?.to_owned())
    } else {
        None
    };
    let reason = if reader.read_bool()? {
        Some(reader.read_u8()?)
    } else {
        None
    };
    let answer = match (submitted, reason) {
        (_, Some(FORM_BUSY)) => FormAnswer::Busy,
        (_, Some(FORM_CLOSED)) | (None, None) => FormAnswer::Closed,
        (_, Some(reason)) => return Err(ProtocolError::UnknownFormCancelReason(reason)),
        (Some(submitted), None) => FormAnswer::Submitted(submitted),
    };
    Ok(FormResponse { id, answer })
}

pub(crate) fn write_network_stack_latency(writer: &mut Writer<'_>, latency: &NetworkStackLatency) {
    writer.write_u64_le(latency.timestamp);
    writer.write_bool(latency.needs_response);
}

pub(crate) fn read_network_stack_latency(
    reader: &mut Reader<'_>,
) -> Result<NetworkStackLatency, ProtocolError> {
    Ok(NetworkStackLatency {
        timestamp: reader.read_u64_le()?,
        needs_response: reader.read_bool()?,
    })
}
