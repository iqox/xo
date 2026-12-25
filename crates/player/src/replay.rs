use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use bytes::BytesMut;
use thiserror::Error;
use xo_binary::{DecodeError, EncodeError, Reader, Writer};
use xo_nbt::{NbtEncoding, NbtError};
use xo_protocol::{ItemStack, Skin};
use xo_world::{MAX_Y, MIN_Y};

use crate::display::MAX_DISPLAY_TEXT_BYTES;
use crate::inventory::ARMOUR_SLOTS;
use crate::level::{EditError, MAX_KEPT_COLUMNS, is_inside};
use crate::replay_skin::{read_skin, write_skin};
use crate::zone::Zone;

pub const MAX_REPLAY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_REPLAY_TICKS: u32 = 72_000;
pub const MAX_REPLAYS: usize = 16;
pub const MAX_REPLAY_SPEED: f32 = 16.0;

const MAGIC: [u8; 4] = *b"xorp";
const VERSION: u8 = 1;
const MAX_EVENTS: usize = 524_288;
const MAX_SKINS: usize = 1_024;
const MAX_ITEM_NBT_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum ReplayError {
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error(transparent)]
    Nbt(#[from] NbtError),
    #[error(transparent)]
    Edit(#[from] EditError),
    #[error("the replay has no valid {0}")]
    Invalid(&'static str),
    #[error("{0} is not an item of the game")]
    UnknownItem(i32),
    #[error("a level holds up to {MAX_REPLAYS} recordings and {MAX_REPLAYS} replays")]
    TooMany,
    #[error("another replay is using the same blocks")]
    Occupied,
    #[error("the level is closed")]
    Closed,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pose {
    pub(crate) position: [f32; 3],
    pub(crate) rotation: [f32; 2],
    pub(crate) held: Option<ItemStack>,
    pub(crate) armour: [Option<ItemStack>; ARMOUR_SLOTS],
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ReplayEvent {
    Enter {
        name: String,
        skin: usize,
        pose: Box<Pose>,
    },
    Move(u32, [f32; 3]),
    Turn(u32, [f32; 2]),
    Hold(u32, Option<ItemStack>),
    Wear(u32, u8, Option<ItemStack>),
    Swing(u32),
    Hurt(u32),
    Leave(u32),
    Block {
        position: [i32; 3],
        before: u32,
        after: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    pub(crate) zone: Zone,
    pub(crate) ticks: u32,
    pub(crate) skins: Vec<Arc<Skin>>,
    pub(crate) events: Vec<(u32, ReplayEvent)>,
}

impl Replay {
    pub(crate) fn empty(zone: Zone) -> Self {
        Self {
            zone,
            ticks: 0,
            skins: Vec::new(),
            events: Vec::new(),
        }
    }

    #[must_use]
    pub fn zone(&self) -> Zone {
        self.zone
    }

    #[must_use]
    pub fn ticks(&self) -> u32 {
        self.ticks
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, ReplayError> {
        let mut bytes = BytesMut::new();
        let mut writer = Writer::new(&mut bytes);
        self.write_header(&mut writer)?;
        self.write_events(&mut writer, &self.events, 0, 0)?;
        Ok(bytes.into())
    }

    pub(crate) fn write_header(&self, writer: &mut Writer<'_>) -> Result<(), ReplayError> {
        writer.write_slice(&MAGIC);
        writer.write_u8(VERSION);
        for corner in [self.zone.min(), self.zone.max()] {
            for axis in corner {
                writer.write_i32_le(axis);
            }
        }
        writer.write_u32_le(self.ticks);
        let count = u32::try_from(self.events.len());
        writer.write_u32_le(count.map_err(|_| ReplayError::Invalid("length"))?);
        Ok(())
    }

    pub(crate) fn write_events(
        &self,
        writer: &mut Writer<'_>,
        events: &[(u32, ReplayEvent)],
        mut now: u32,
        mut known_skins: usize,
    ) -> Result<(), ReplayError> {
        for (tick, event) in events {
            writer.write_var_u32(tick.saturating_sub(now));
            now = *tick;
            match event {
                ReplayEvent::Enter { name, skin, pose } => {
                    writer.write_u8(0);
                    writer.write_str(name)?;
                    writer.write_var_u32(u32::try_from(*skin).unwrap_or(u32::MAX));
                    if *skin == known_skins {
                        let skin = self.skins.get(*skin);
                        write_skin(writer, skin.ok_or(ReplayError::Invalid("skin"))?)?;
                        known_skins += 1;
                    }
                    write_numbers(writer, &pose.position);
                    write_numbers(writer, &pose.rotation);
                    for item in [&pose.held].into_iter().chain(&pose.armour) {
                        write_item(writer, item.as_ref())?;
                    }
                }
                ReplayEvent::Move(actor, position) => {
                    write_tag(writer, 1, *actor);
                    write_numbers(writer, position);
                }
                ReplayEvent::Turn(actor, rotation) => {
                    write_tag(writer, 2, *actor);
                    write_numbers(writer, rotation);
                }
                ReplayEvent::Hold(actor, item) => {
                    write_tag(writer, 3, *actor);
                    write_item(writer, item.as_ref())?;
                }
                ReplayEvent::Wear(actor, slot, item) => {
                    write_tag(writer, 4, *actor);
                    writer.write_u8(*slot);
                    write_item(writer, item.as_ref())?;
                }
                ReplayEvent::Swing(actor) => write_tag(writer, 5, *actor),
                ReplayEvent::Hurt(actor) => write_tag(writer, 6, *actor),
                ReplayEvent::Leave(actor) => write_tag(writer, 7, *actor),
                ReplayEvent::Block {
                    position,
                    before,
                    after,
                } => {
                    writer.write_u8(8);
                    for (axis, low) in position.iter().zip(self.zone.min()) {
                        writer.write_var_u32(axis.abs_diff(low));
                    }
                    writer.write_u32_le(*before);
                    writer.write_u32_le(*after);
                }
            }
        }
        Ok(())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ReplayError> {
        if bytes.len() > MAX_REPLAY_BYTES {
            return Err(ReplayError::Invalid("size"));
        }
        let mut reader = Reader::new(bytes);
        if reader.read_array()? != MAGIC || reader.read_u8()? != VERSION {
            return Err(ReplayError::Invalid("header"));
        }
        let mut corners = [[0; 3]; 2];
        for axis in corners.iter_mut().flatten() {
            *axis = reader.read_i32_le()?;
        }
        let zone = Zone::between(corners[0], corners[1]);
        if corners != [zone.min(), zone.max()] || !is_recordable(zone) {
            return Err(ReplayError::Invalid("zone"));
        }
        let ticks = reader.read_u32_le()?;
        let count = reader.read_u32_le()?;
        if ticks > MAX_REPLAY_TICKS || usize::try_from(count).is_ok_and(|count| count > MAX_EVENTS)
        {
            return Err(ReplayError::Invalid("length"));
        }
        let mut replay = Self {
            ticks,
            ..Self::empty(zone)
        };
        let mut cast = Cast::default();
        let mut now = 0_u32;
        for _ in 0..count {
            now = now.saturating_add(reader.read_var_u32()?);
            if now >= ticks {
                return Err(ReplayError::Invalid("length"));
            }
            let event = replay.read_event(&mut reader, &mut cast)?;
            replay.events.push((now, event));
        }
        if !reader.is_empty() {
            return Err(ReplayError::Invalid("end"));
        }
        Ok(replay)
    }

    fn read_event(
        &mut self,
        reader: &mut Reader<'_>,
        cast: &mut Cast,
    ) -> Result<ReplayEvent, ReplayError> {
        Ok(match reader.read_u8()? {
            0 => {
                let name = reader.read_str(MAX_DISPLAY_TEXT_BYTES)?.to_owned();
                let skin = usize::try_from(reader.read_var_u32()?).unwrap_or(usize::MAX);
                if skin == self.skins.len() && skin < MAX_SKINS {
                    self.skins.push(Arc::new(read_skin(reader)?));
                }
                if skin >= self.skins.len() {
                    return Err(ReplayError::Invalid("skin"));
                }
                let position = read_position(reader)?;
                let rotation = read_rotation(reader)?;
                let held = read_item(reader)?;
                let mut armour = [const { None }; ARMOUR_SLOTS];
                for piece in &mut armour {
                    *piece = read_item(reader)?;
                }
                cast.enter();
                let pose = Box::new(Pose {
                    position,
                    rotation,
                    held,
                    armour,
                });
                ReplayEvent::Enter { name, skin, pose }
            }
            1 => ReplayEvent::Move(cast.read(reader)?, read_position(reader)?),
            2 => ReplayEvent::Turn(cast.read(reader)?, read_rotation(reader)?),
            3 => ReplayEvent::Hold(cast.read(reader)?, read_item(reader)?),
            4 => {
                let (actor, slot) = (cast.read(reader)?, reader.read_u8()?);
                if usize::from(slot) >= ARMOUR_SLOTS {
                    return Err(ReplayError::Invalid("armour slot"));
                }
                ReplayEvent::Wear(actor, slot, read_item(reader)?)
            }
            5 => ReplayEvent::Swing(cast.read(reader)?),
            6 => ReplayEvent::Hurt(cast.read(reader)?),
            7 => {
                let actor = cast.read(reader)?;
                cast.present.remove(&actor);
                ReplayEvent::Leave(actor)
            }
            8 => {
                let mut position = self.zone.min();
                for axis in &mut position {
                    let moved = axis.checked_add_unsigned(reader.read_var_u32()?);
                    *axis = moved.ok_or(ReplayError::Invalid("block"))?;
                }
                if !self.zone.contains(position) {
                    return Err(ReplayError::Invalid("block"));
                }
                ReplayEvent::Block {
                    position,
                    before: reader.read_u32_le()?,
                    after: reader.read_u32_le()?,
                }
            }
            _ => return Err(ReplayError::Invalid("event")),
        })
    }

    pub(crate) fn has_room(&self, new: usize) -> bool {
        self.events.len() + new <= MAX_EVENTS && self.skins.len() <= MAX_SKINS
    }

    pub(crate) fn first_blocks(&self) -> BTreeMap<[i32; 3], u32> {
        let mut blocks = BTreeMap::new();
        for (_, event) in &self.events {
            if let ReplayEvent::Block {
                position, before, ..
            } = event
            {
                blocks.entry(*position).or_insert(*before);
            }
        }
        blocks
    }

    pub(crate) fn blocks(&self) -> BTreeSet<u32> {
        let events = self.events.iter();
        let blocks = events.filter_map(|(_, event)| match event {
            ReplayEvent::Block { before, after, .. } => Some([*before, *after]),
            _ => None,
        });
        blocks.flatten().collect()
    }

    pub(crate) fn items(&self) -> impl Iterator<Item = &ItemStack> {
        self.events.iter().flat_map(|(_, event)| {
            let (one, more) = match event {
                ReplayEvent::Enter { pose, .. } => (pose.held.as_ref(), pose.armour.as_slice()),
                ReplayEvent::Hold(_, item) | ReplayEvent::Wear(_, _, item) => {
                    (item.as_ref(), [].as_slice())
                }
                _ => (None, [].as_slice()),
            };
            one.into_iter().chain(more.iter().flatten())
        })
    }
}

#[derive(Default)]
struct Cast {
    entered: u32,
    present: BTreeSet<u32>,
}

impl Cast {
    fn enter(&mut self) {
        self.present.insert(self.entered);
        self.entered += 1;
    }

    fn read(&self, reader: &mut Reader<'_>) -> Result<u32, ReplayError> {
        let actor = reader.read_var_u32()?;
        let is_present = self.present.contains(&actor);
        is_present
            .then_some(actor)
            .ok_or(ReplayError::Invalid("player"))
    }
}

pub(crate) fn is_recordable(zone: Zone) -> bool {
    zone.min()[1] >= MIN_Y
        && zone.max()[1] <= MAX_Y
        && zone.column_count() <= MAX_KEPT_COLUMNS as u64
}

fn write_tag(writer: &mut Writer<'_>, tag: u8, actor: u32) {
    writer.write_u8(tag);
    writer.write_var_u32(actor);
}

fn write_numbers(writer: &mut Writer<'_>, numbers: &[f32]) {
    for number in numbers {
        writer.write_f32_le(*number);
    }
}

fn read_position(reader: &mut Reader<'_>) -> Result<[f32; 3], ReplayError> {
    let mut position = [0.0; 3];
    for axis in &mut position {
        *axis = reader.read_f32_le()?;
    }
    is_inside(position)
        .then_some(position)
        .ok_or(ReplayError::Invalid("position"))
}

fn read_rotation(reader: &mut Reader<'_>) -> Result<[f32; 2], ReplayError> {
    let rotation = [reader.read_f32_le()?, reader.read_f32_le()?];
    let is_valid = rotation.iter().all(|angle| angle.is_finite());
    is_valid
        .then_some(rotation)
        .ok_or(ReplayError::Invalid("rotation"))
}

fn write_item(writer: &mut Writer<'_>, item: Option<&ItemStack>) -> Result<(), ReplayError> {
    let Some(item) = item else {
        writer.write_var_i32(0);
        return Ok(());
    };
    writer.write_var_i32(item.network_id);
    writer.write_var_u32(item.metadata);
    writer.write_var_i32(item.block_runtime_id);
    let mut nbt = BytesMut::new();
    if let Some(tag) = &item.nbt {
        let mut writer = Writer::new(&mut nbt);
        xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", tag)?;
    }
    if nbt.len() > MAX_ITEM_NBT_BYTES {
        return Err(ReplayError::Invalid("item"));
    }
    writer.write_byte_array(&nbt)?;
    Ok(())
}

fn read_item(reader: &mut Reader<'_>) -> Result<Option<ItemStack>, ReplayError> {
    let network_id = reader.read_var_i32()?;
    if network_id == 0 {
        return Ok(None);
    }
    let metadata = reader.read_var_u32()?;
    let block_runtime_id = reader.read_var_i32()?;
    let mut nbt = Reader::new(reader.read_byte_array(MAX_ITEM_NBT_BYTES)?);
    let tag = if nbt.is_empty() {
        None
    } else {
        let (_, tag) = xo_nbt::decode(&mut nbt, NbtEncoding::LittleEndian)?;
        Some(Arc::new(tag))
    };
    if !nbt.is_empty() {
        return Err(ReplayError::Invalid("item"));
    }
    Ok(Some(ItemStack {
        network_id,
        count: 1,
        metadata,
        block_runtime_id,
        nbt: tag,
    }))
}
