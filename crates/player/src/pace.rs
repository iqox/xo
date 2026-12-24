use std::collections::VecDeque;

pub const INITIAL_WINDOW_BYTES: u64 = 64 * 1024;
pub const MIN_WINDOW_BYTES: u64 = 8 * 1024;
pub const MAX_WINDOW_BYTES: u64 = 1024 * 1024;
pub const MAX_QUEUE_MS: u64 = 150;

const LIGHTEST_CHUNK_BYTES: u64 = 2 * 1024;
const MAX_ROUND_TRIP_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug)]
struct SentMessage {
    bytes: u64,
    chunks: u64,
    sent_at_ms: u64,
    delivered_before: u64,
    filled_window: bool,
}

#[derive(Clone, Debug)]
pub struct ChunkPace {
    window: u64,
    bytes_per_second: u64,
    fastest_ms: u64,
    chunk_bytes: u64,
    waiting_bytes: u64,
    waiting_chunks: u64,
    delivered_bytes: u64,
    delivered_messages: u64,
    chunks: u64,
    sent: VecDeque<SentMessage>,
}

impl Default for ChunkPace {
    fn default() -> Self {
        Self {
            window: INITIAL_WINDOW_BYTES,
            bytes_per_second: 0,
            fastest_ms: MAX_ROUND_TRIP_MS,
            chunk_bytes: LIGHTEST_CHUNK_BYTES,
            waiting_bytes: 0,
            waiting_chunks: 0,
            delivered_bytes: 0,
            delivered_messages: 0,
            chunks: 0,
            sent: VecDeque::new(),
        }
    }
}

impl ChunkPace {
    pub fn send(&mut self, bytes: usize, chunks: usize, now_ms: u64) {
        let (bytes, chunks) = (bytes as u64, chunks as u64);
        if let Some(each) = bytes.checked_div(chunks) {
            let known = self.chunk_bytes - self.chunk_bytes / 8;
            self.chunk_bytes = known.max(each).max(LIGHTEST_CHUNK_BYTES);
        }
        self.chunks += chunks;
        self.waiting_bytes += bytes;
        self.waiting_chunks += chunks;
        self.sent.push_back(SentMessage {
            bytes,
            chunks,
            sent_at_ms: now_ms,
            delivered_before: self.delivered_bytes,
            filled_window: self.waiting_bytes >= self.window / 2,
        });
    }

    pub fn deliver(&mut self, messages: u64, now_ms: u64) {
        while self.delivered_messages < messages
            && let Some(sent) = self.sent.pop_front()
        {
            self.delivered_messages += 1;
            self.waiting_bytes -= sent.bytes;
            self.waiting_chunks -= sent.chunks;
            self.delivered_bytes += sent.bytes;
            let taken = now_ms.saturating_sub(sent.sent_at_ms).max(1);
            self.fastest_ms = self.fastest_ms.min(taken);
            let received = self.delivered_bytes - sent.delivered_before;
            self.measure(received * 1_000 / taken, sent.filled_window);
        }
    }

    fn measure(&mut self, bytes_per_second: u64, filled_window: bool) {
        if bytes_per_second > self.bytes_per_second {
            self.bytes_per_second = bytes_per_second;
        } else if filled_window {
            self.bytes_per_second = (self.bytes_per_second * 7 + bytes_per_second) / 8;
        }
        let fitting = self.bytes_per_second * (self.fastest_ms + MAX_QUEUE_MS) / 1_000;
        if filled_window || fitting > self.window {
            self.window = fitting.clamp(MIN_WINDOW_BYTES, MAX_WINDOW_BYTES);
        }
    }

    #[must_use]
    pub fn window(&self) -> u64 {
        self.window
    }

    #[must_use]
    pub fn allowed(&self) -> u64 {
        let free = self.window.saturating_sub(self.waiting_bytes) / self.chunk_bytes;
        let least = u64::from(self.waiting_chunks == 0);
        self.chunks + free.max(least)
    }
}
