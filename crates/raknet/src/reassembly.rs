use std::collections::BTreeMap;

use bytes::{BufMut, Bytes, BytesMut};

use crate::error::RakNetError;
use crate::frame::{MAX_SPLIT_PARTS, SplitHeader};

pub const MAX_CONCURRENT_SPLITS: usize = 16;
pub const MAX_REASSEMBLED_BYTES: usize = 4 * 1024 * 1024;
pub const SPLIT_TIMEOUT_MS: u64 = 10_000;

struct SplitEntry {
    count: u32,
    parts: Vec<Option<Bytes>>,
    received: u32,
    total_bytes: usize,
    updated_at_ms: u64,
}

#[derive(Default)]
pub struct Reassembler {
    entries: BTreeMap<u16, SplitEntry>,
    inflight_bytes: usize,
}

impl Reassembler {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            inflight_bytes: 0,
        }
    }

    #[must_use]
    #[inline]
    pub fn active_splits(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    #[inline]
    pub const fn inflight_bytes(&self) -> usize {
        self.inflight_bytes
    }

    pub fn push(
        &mut self,
        split: SplitHeader,
        payload: Bytes,
        now_ms: u64,
    ) -> Result<Option<Bytes>, RakNetError> {
        if split.count == 0 || split.count > MAX_SPLIT_PARTS || split.index >= split.count {
            return Err(RakNetError::InvalidSplitHeader {
                count: split.count,
                index: split.index,
            });
        }

        if !self.entries.contains_key(&split.id) {
            if self.entries.len() >= MAX_CONCURRENT_SPLITS {
                return Err(RakNetError::WindowLimitExceeded {
                    max: MAX_CONCURRENT_SPLITS,
                });
            }
            self.entries.insert(
                split.id,
                SplitEntry {
                    count: split.count,
                    parts: vec![None; split.count as usize],
                    received: 0,
                    total_bytes: 0,
                    updated_at_ms: now_ms,
                },
            );
        }

        let Some(entry) = self.entries.get_mut(&split.id) else {
            return Ok(None);
        };
        if entry.count != split.count {
            return Err(RakNetError::SplitCountMismatch {
                expected: entry.count,
                got: split.count,
            });
        }
        let slot_idx = split.index as usize;
        if entry.parts[slot_idx].is_some() {
            return Ok(None);
        }

        let next_inflight = self.inflight_bytes.checked_add(payload.len()).ok_or(
            RakNetError::SplitBufferLimitExceeded {
                max: MAX_REASSEMBLED_BYTES,
            },
        )?;
        if next_inflight > MAX_REASSEMBLED_BYTES {
            return Err(RakNetError::SplitBufferLimitExceeded {
                max: MAX_REASSEMBLED_BYTES,
            });
        }

        self.inflight_bytes = next_inflight;
        entry.total_bytes += payload.len();
        entry.parts[slot_idx] = Some(Bytes::copy_from_slice(&payload));
        entry.received += 1;
        entry.updated_at_ms = now_ms;

        if entry.received < entry.count {
            return Ok(None);
        }

        let Some(finished) = self.entries.remove(&split.id) else {
            return Ok(None);
        };
        self.inflight_bytes = self.inflight_bytes.saturating_sub(finished.total_bytes);

        let mut merged = BytesMut::with_capacity(finished.total_bytes);
        for part in finished.parts.into_iter().flatten() {
            merged.put_slice(&part);
        }
        Ok(Some(merged.freeze()))
    }

    pub fn prune_expired(&mut self, now_ms: u64) -> usize {
        let before = self.entries.len();
        let mut expired_bytes = 0_usize;
        self.entries.retain(|_, entry| {
            let expired = now_ms.saturating_sub(entry.updated_at_ms) >= SPLIT_TIMEOUT_MS;
            if expired {
                expired_bytes = expired_bytes.saturating_add(entry.total_bytes);
            }
            !expired
        });
        self.inflight_bytes = self.inflight_bytes.saturating_sub(expired_bytes);
        before - self.entries.len()
    }
}
