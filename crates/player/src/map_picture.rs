use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{GamePacket, ItemStack, MAP_SIDE, MapItemData};

use crate::inventory::INVENTORY_SLOTS;

pub const MAX_MAP_PICTURES: usize = 256;

pub(crate) const MAP_ITEM: &str = "minecraft:filled_map";
const MAP_ID: &str = "map_uuid";
const TICKS_BETWEEN_ANSWERS: u64 = 20;
const MAX_ASKED_MAPS: usize = INVENTORY_SLOTS + 2;
const MAX_MAP_ANSWERS_PER_TICK: usize = 4;
const NAME_HASH_START: u64 = 0xcbf2_9ce4_8422_2325;
const NAME_HASH_FACTOR: u64 = 0x0100_0000_01b3;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MapPicture {
    width: u8,
    height: u8,
    pixels: Vec<[u8; 4]>,
}

impl MapPicture {
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn filled(colour: [u8; 4]) -> Self {
        Self {
            width: MAP_SIDE as u8,
            height: MAP_SIDE as u8,
            pixels: vec![colour; MAP_SIDE * MAP_SIDE],
        }
    }

    #[must_use]
    pub fn from_rgba(width: usize, height: usize, rgba: &[u8]) -> Option<Self> {
        if !(1..=MAP_SIDE).contains(&width) || !(1..=MAP_SIDE).contains(&height) {
            return None;
        }
        if rgba.len() != width * height * 4 {
            return None;
        }
        let (pixels, _) = rgba.as_chunks::<4>();
        Some(Self {
            width: u8::try_from(width).ok()?,
            height: u8::try_from(height).ok()?,
            pixels: pixels.to_vec(),
        })
    }

    #[must_use]
    pub const fn width(&self) -> usize {
        self.width as usize
    }

    #[must_use]
    pub const fn height(&self) -> usize {
        self.height as usize
    }

    #[must_use]
    pub fn pixel(&self, x: usize, y: usize) -> Option<[u8; 4]> {
        self.pixels.get(self.place(x, y)?).copied()
    }

    pub fn set_pixel(&mut self, x: usize, y: usize, colour: [u8; 4]) -> bool {
        let pixel = self
            .place(x, y)
            .and_then(|place| self.pixels.get_mut(place));
        pixel.map(|pixel| *pixel = colour).is_some()
    }

    fn place(&self, x: usize, y: usize) -> Option<usize> {
        let (width, height) = (usize::from(self.width), usize::from(self.height));
        (x < width && y < height).then_some(y * width + x)
    }

    fn whole(&self, id: i64) -> GamePacket {
        GamePacket::MapItemData(Box::new(MapItemData {
            id,
            is_new: true,
            start: [0; 2],
            width: self.width,
            pixels: self.pixels.clone(),
        }))
    }

    #[allow(clippy::cast_possible_truncation)]
    fn changes(&self, id: i64, seen: &Self) -> Option<GamePacket> {
        if (self.width, self.height) != (seen.width, seen.height) {
            let width = self.width.max(seen.width);
            let height = self.height.max(seen.height);
            let mut pixels = Vec::with_capacity(usize::from(width) * usize::from(height));
            for y in 0..usize::from(height) {
                for x in 0..usize::from(width) {
                    pixels.push(self.pixel(x, y).unwrap_or([0; 4]));
                }
            }
            return Some(GamePacket::MapItemData(Box::new(MapItemData {
                id,
                is_new: false,
                start: [0; 2],
                width,
                pixels,
            })));
        }
        let (width, height) = (usize::from(self.width), usize::from(self.height));
        let (mut low, mut high) = ([width, height], [0; 2]);
        let pairs = self.pixels.iter().zip(&seen.pixels).enumerate();
        for (index, _) in pairs.filter(|(_, (now, before))| now != before) {
            for (axis, value) in [index % width, index / width].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value + 1);
            }
        }
        if low[0] >= high[0] {
            return None;
        }
        let rows = self.pixels.chunks(width);
        let rows = rows.skip(low[1]).take(high[1] - low[1]);
        Some(GamePacket::MapItemData(Box::new(MapItemData {
            id,
            is_new: false,
            start: low.map(|side| side as u8),
            width: (high[0] - low[0]) as u8,
            pixels: rows
                .flat_map(|row| &row[low[0]..high[0]])
                .copied()
                .collect(),
        })))
    }
}

fn id_of(name: &str) -> i64 {
    let hash = name.bytes().fold(NAME_HASH_START, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(NAME_HASH_FACTOR)
    });
    (hash >> 1).cast_signed()
}

pub(crate) fn with_map(stack: ItemStack, name: &str) -> ItemStack {
    let current = stack.nbt.as_deref().and_then(NbtTag::as_compound);
    let mut fields = current.cloned().unwrap_or_default();
    fields.insert(MAP_ID.to_owned(), NbtTag::Long(id_of(name)));
    ItemStack {
        nbt: Some(Arc::new(NbtTag::Compound(fields))),
        ..stack
    }
}

pub(crate) fn map_of(stack: &ItemStack) -> Option<i64> {
    stack.nbt.as_deref()?.get(MAP_ID)?.as_i64()
}

#[derive(Debug, Default)]
pub(crate) struct MapPictures(BTreeMap<i64, Arc<MapPicture>>);

impl MapPictures {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn has(&self, id: i64) -> bool {
        self.0.contains_key(&id)
    }

    pub(crate) fn draw(&mut self, name: &str, picture: MapPicture) -> bool {
        let id = id_of(name);
        let has_room = self.0.len() < MAX_MAP_PICTURES || self.has(id);
        let is_same = self.0.get(&id).is_some_and(|drawn| **drawn == picture);
        if has_room && !is_same {
            self.0.insert(id, Arc::new(picture));
        }
        has_room
    }

    pub(crate) fn erase(&mut self, name: &str) -> Option<i64> {
        let id = id_of(name);
        self.0.remove(&id).map(|_| id)
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(Debug, Default)]
pub(crate) struct SeenMaps {
    sent: BTreeMap<i64, (Arc<MapPicture>, u64)>,
    asked: BTreeSet<i64>,
}

impl SeenMaps {
    pub(crate) fn can_ask(&self) -> bool {
        self.asked.len() < MAX_ASKED_MAPS
    }

    pub(crate) fn ask(&mut self, id: i64) {
        self.asked.insert(id);
    }

    pub(crate) fn forget(&mut self, id: i64) {
        self.sent.remove(&id);
        self.asked.remove(&id);
    }

    pub(crate) fn show(
        &mut self,
        pictures: &MapPictures,
        held: impl IntoIterator<Item = i64>,
        carries: impl Fn(i64) -> bool,
        now: u64,
    ) -> Vec<GamePacket> {
        let mut packets = Vec::new();
        let mut answered = 0;
        while answered < MAX_MAP_ANSWERS_PER_TICK {
            let Some(id) = self.asked.pop_first() else {
                break;
            };
            let is_early = self
                .sent
                .get(&id)
                .is_some_and(|(_, at)| now < at.saturating_add(TICKS_BETWEEN_ANSWERS));
            if !is_early && carries(id) {
                self.sent.remove(&id);
                if let Some(packet) = self.show_one(pictures, id, now) {
                    packets.push(packet);
                    answered += 1;
                }
            }
        }
        for id in held {
            packets.extend(self.show_one(pictures, id, now));
        }
        packets
    }

    fn show_one(&mut self, pictures: &MapPictures, id: i64, now: u64) -> Option<GamePacket> {
        let picture = pictures.0.get(&id)?;
        let (packet, at) = match self.sent.get(&id) {
            None => (Some(picture.whole(id)), now),
            Some((seen, _)) if Arc::ptr_eq(seen, picture) => return None,
            Some((seen, at)) => (picture.changes(id, seen), *at),
        };
        self.sent.insert(id, (Arc::clone(picture), at));
        packet
    }
}
