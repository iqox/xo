use std::collections::VecDeque;

use xo_player::{
    ChunkPace, INITIAL_WINDOW_BYTES, MAX_CHUNKS_PER_TICK, MAX_QUEUE_MS, MAX_WINDOW_BYTES,
    MIN_WINDOW_BYTES,
};

const TICK_MS: u64 = 50;
const VIEW_CHUNKS: u64 = 197;
const CHUNK_BYTES: usize = 4_096;

struct Link {
    bytes_per_ms: u64,
    ping_ms: u64,
    now_ms: u64,
    free_at_ms: u64,
    arriving: VecDeque<u64>,
    delivered: u64,
    sent_chunks: u64,
    pace: ChunkPace,
}

impl Link {
    fn new(bytes_per_ms: u64, ping_ms: u64) -> Self {
        Self {
            bytes_per_ms,
            ping_ms,
            now_ms: 0,
            free_at_ms: 0,
            arriving: VecDeque::new(),
            delivered: 0,
            sent_chunks: 0,
            pace: ChunkPace::default(),
        }
    }

    fn send(&mut self, bytes: usize, chunks: usize) {
        self.pace.send(bytes, chunks, self.now_ms);
        self.free_at_ms = self.free_at_ms.max(self.now_ms) + bytes as u64 / self.bytes_per_ms;
        self.arriving.push_back(self.free_at_ms + self.ping_ms);
        self.sent_chunks += chunks as u64;
    }

    fn advance(&mut self) {
        self.now_ms += 1;
        while self
            .arriving
            .pop_front_if(|at| *at <= self.now_ms)
            .is_some()
        {
            self.delivered += 1;
            self.pace.deliver(self.delivered, self.now_ms);
        }
    }

    fn load_view(&mut self) -> (u64, u64) {
        let started = self.now_ms;
        let last = self.sent_chunks + VIEW_CHUNKS;
        let mut longest_queue = 0;
        while self.sent_chunks < last || !self.arriving.is_empty() {
            assert!(self.now_ms - started < 60_000, "the view never finished");
            if (self.now_ms - started).is_multiple_of(TICK_MS) {
                let free = self.pace.allowed().saturating_sub(self.sent_chunks);
                let batch = free
                    .min(MAX_CHUNKS_PER_TICK as u64)
                    .min(last - self.sent_chunks);
                for _ in 0..batch {
                    self.send(CHUNK_BYTES, 1);
                }
                longest_queue = longest_queue.max(self.free_at_ms.saturating_sub(self.now_ms));
            }
            self.advance();
        }
        (self.now_ms - started, longest_queue)
    }
}

#[test]
fn a_fast_connection_receives_the_view_in_less_than_a_second() {
    for ping in [5, 50, 100] {
        let mut link = Link::new(12_500, ping);
        let (taken, _) = link.load_view();
        assert!(taken < 1_000, "{ping}: {taken}");
        assert!(link.pace.window() > INITIAL_WINDOW_BYTES, "{ping}");
    }
}

#[test]
fn a_slow_connection_is_kept_busy_without_a_long_queue() {
    for (bytes_per_ms, ping) in [(625, 100), (188, 150), (64, 200)] {
        let mut link = Link::new(bytes_per_ms, ping);
        link.load_view();
        let (taken, queue) = link.load_view();
        let least = VIEW_CHUNKS * CHUNK_BYTES as u64 / bytes_per_ms + ping;
        assert!(taken < least * 3 / 2, "{bytes_per_ms}: {taken} of {least}");
        let chunk = CHUNK_BYTES as u64 / bytes_per_ms;
        let most = MAX_QUEUE_MS + ping + chunk * 2;
        assert!(queue <= most, "{bytes_per_ms}: {queue} of {most}");
    }
}

#[test]
fn a_connection_that_slows_down_and_recovers_is_followed() {
    let mut link = Link::new(12_500, 40);
    link.load_view();
    let fast = link.pace.window();
    link.bytes_per_ms = 125;
    link.load_view();
    let slow = link.pace.window();
    assert!(slow < fast / 4, "{slow} of {fast}");
    link.bytes_per_ms = 12_500;
    link.load_view();
    let (taken, _) = link.load_view();
    assert!(taken < 1_500, "{taken}");
}

#[test]
fn a_connection_that_answers_nothing_receives_only_the_first_window() {
    let mut pace = ChunkPace::default();
    let mut sent = 0;
    while pace.allowed() > sent {
        pace.send(CHUNK_BYTES, 1, 0);
        sent += 1;
    }
    assert!(sent * CHUNK_BYTES as u64 <= INITIAL_WINDOW_BYTES + CHUNK_BYTES as u64);
    pace.deliver(0, 10_000);
    assert_eq!(pace.allowed(), sent);
}

#[test]
fn a_chunk_heavier_than_the_window_still_leaves_when_nothing_waits() {
    let mut pace = ChunkPace::default();
    for message in 1..=20 {
        assert_eq!(pace.allowed().min(message), message);
        pace.send(2 * 1024 * 1024, 1, message * 60_000);
        assert_eq!(pace.allowed(), message);
        pace.deliver(message, message * 60_000 + 50_000);
        assert!((MIN_WINDOW_BYTES..=MAX_WINDOW_BYTES).contains(&pace.window()));
    }
}

#[test]
fn constant_small_packets_never_stop_the_chunks() {
    let mut pace = ChunkPace::default();
    pace.send(2 * 1024 * 1024, 1, 0);
    pace.deliver(1, 60_000);
    for message in 2..100 {
        let now = 60_000 + message * TICK_MS;
        pace.send(60, 0, now);
        pace.deliver(message - 1, now);
        assert!(pace.allowed() > 1, "{message}");
    }
    pace.send(CHUNK_BYTES, 1, 70_000);
    assert_eq!(pace.allowed(), 2);
}

#[test]
fn small_packets_do_not_make_a_fast_connection_look_slow() {
    let mut link = Link::new(12_500, 40);
    link.load_view();
    let window = link.pace.window();
    for _ in 0..2_000 {
        link.send(60, 0);
        for _ in 0..TICK_MS {
            link.advance();
        }
    }
    assert_eq!(link.pace.window(), window);
}
