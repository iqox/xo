use std::collections::VecDeque;
use std::sync::Arc;

use thiserror::Error;
use xo_protocol::{
    GamePacket, ResourcePackChunkData, ResourcePackChunkRequest, ResourcePackDataInfo, uuid_text,
};

use crate::pack::{Pack, PackSet};

pub const CHUNK_BYTES: usize = 128 * 1024;
pub const CHUNK_INTERVAL_MS: u64 = 200;

const TIMES_A_CHUNK_IS_SENT: u8 = 2;

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum DeliveryError {
    #[error("the client asked for the pack {0:?}, which was not offered")]
    UnknownPack(String),
    #[error("the client asked for the pack {0:?} twice")]
    RepeatedPack(String),
    #[error("the client asked for packs when it was not its turn")]
    OutOfTurn,
    #[error("the client asked for the part {0} of a pack, which does not exist")]
    UnknownChunk(i32),
    #[error("the client asked for the part {0} of a pack too many times")]
    RepeatedChunk(i32),
}

#[derive(Debug)]
struct WantedPack {
    id: String,
    number: usize,
    asked: Vec<u8>,
    unsent: usize,
}

#[derive(Debug)]
pub struct PackDelivery {
    packs: Arc<PackSet>,
    wanted: Vec<WantedPack>,
    announced: usize,
    queue: VecDeque<(usize, usize)>,
    next_at_ms: u64,
    is_travelling: bool,
    is_open: bool,
}

impl PackDelivery {
    #[must_use]
    pub fn new(packs: Arc<PackSet>) -> Self {
        Self {
            packs,
            wanted: Vec::new(),
            announced: 0,
            queue: VecDeque::new(),
            next_at_ms: 0,
            is_travelling: false,
            is_open: false,
        }
    }

    pub fn open(&mut self) {
        self.is_open = !self.packs.packs().is_empty();
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.queue.clear();
        self.wanted.clear();
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    #[must_use]
    pub fn is_unfinished(&self) -> bool {
        self.wanted.iter().any(|wanted| wanted.unsent > 0)
    }

    pub fn begin(&mut self, ids: &[String]) -> Result<Option<GamePacket>, DeliveryError> {
        if !self.is_open || !self.wanted.is_empty() || ids.is_empty() {
            return Err(DeliveryError::OutOfTurn);
        }
        let mut wanted: Vec<WantedPack> = Vec::new();
        for id in ids {
            let number = self.packs.packs().iter().position(|pack| names(id, pack));
            let number = number.ok_or_else(|| DeliveryError::UnknownPack(id.clone()))?;
            if wanted.iter().any(|known| known.number == number) {
                return Err(DeliveryError::RepeatedPack(id.clone()));
            }
            let chunks = chunk_count(&self.packs.packs()[number]);
            wanted.push(WantedPack {
                id: id.clone(),
                number,
                asked: vec![0; chunks],
                unsent: chunks,
            });
        }
        self.wanted = wanted;
        self.announced = 0;
        Ok(self.announce())
    }

    pub fn request(&mut self, request: &ResourcePackChunkRequest) -> Result<(), DeliveryError> {
        if !self.is_open {
            return Err(DeliveryError::OutOfTurn);
        }
        let announced = self.wanted.iter_mut().take(self.announced).enumerate();
        let mut named = announced.filter(|(_, wanted)| {
            let pack = self.packs.packs().get(wanted.number);
            pack.is_some_and(|pack| names(&request.id, pack))
        });
        let (place, wanted) = named
            .next()
            .ok_or_else(|| DeliveryError::UnknownPack(request.id.clone()))?;
        let index = usize::try_from(request.index).ok();
        let known = index.and_then(|index| Some((index, wanted.asked.get_mut(index)?)));
        let (index, asked) = known.ok_or(DeliveryError::UnknownChunk(request.index))?;
        if *asked == TIMES_A_CHUNK_IS_SENT {
            return Err(DeliveryError::RepeatedChunk(request.index));
        }
        *asked += 1;
        if *asked == 1 {
            wanted.unsent -= 1;
        }
        self.queue.push_back((place, index));
        Ok(())
    }

    #[must_use]
    pub fn due_at_ms(&self) -> Option<u64> {
        (!self.is_travelling && !self.queue.is_empty()).then_some(self.next_at_ms)
    }

    pub fn next(&mut self, now_ms: u64) -> Vec<GamePacket> {
        if self.due_at_ms().is_none_or(|due| now_ms < due) {
            return Vec::new();
        }
        let Some((place, index)) = self.queue.pop_front() else {
            return Vec::new();
        };
        let Some(wanted) = self.wanted.get(place) else {
            return Vec::new();
        };
        let archive = self.packs.packs()[wanted.number].archive();
        let offset = index * CHUNK_BYTES;
        let end = archive.len().min(offset + CHUNK_BYTES);
        let mut packets = vec![GamePacket::ResourcePackChunkData(ResourcePackChunkData {
            id: wanted.id.clone(),
            index: u32::try_from(index).unwrap_or(u32::MAX),
            offset: offset as u64,
            data: archive.slice(offset..end),
        })];
        self.next_at_ms = now_ms + CHUNK_INTERVAL_MS;
        self.is_travelling = true;
        let current = self.wanted.get(self.announced.saturating_sub(1));
        if self.queue.is_empty() && current.is_some_and(|pack| pack.unsent == 0) {
            packets.extend(self.announce());
        }
        packets
    }

    pub fn delivered(&mut self) {
        self.is_travelling = false;
    }

    fn announce(&mut self) -> Option<GamePacket> {
        let wanted = self.wanted.get(self.announced)?;
        let pack = self.packs.packs().get(wanted.number)?;
        self.announced += 1;
        Some(GamePacket::ResourcePackDataInfo(Box::new(
            ResourcePackDataInfo {
                id: wanted.id.clone(),
                chunk_size: CHUNK_BYTES as u32,
                chunk_count: u32::try_from(chunk_count(pack)).unwrap_or(u32::MAX),
                size: pack.offered().size,
                sha256: *pack.sha256(),
            },
        )))
    }
}

fn chunk_count(pack: &Pack) -> usize {
    pack.archive().len().div_ceil(CHUNK_BYTES)
}

fn names(id: &str, pack: &Pack) -> bool {
    let offered = pack.offered();
    let (uuid, version) = id.split_once('_').unwrap_or((id, &offered.version));
    uuid.eq_ignore_ascii_case(&uuid_text(offered.uuid)) && version == offered.version
}
