use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::SocketAddr;

pub const COOKIE_ROTATION_MS: u64 = 120_000;

pub struct CookieJar {
    current: RandomState,
    previous: RandomState,
    last_rotated_ms: u64,
}

impl CookieJar {
    #[must_use]
    pub fn new(now_ms: u64) -> Self {
        Self {
            current: RandomState::new(),
            previous: RandomState::new(),
            last_rotated_ms: now_ms,
        }
    }

    pub fn maybe_rotate(&mut self, now_ms: u64) {
        if now_ms.saturating_sub(self.last_rotated_ms) >= COOKIE_ROTATION_MS {
            self.rotate(now_ms);
        }
    }

    pub fn rotate(&mut self, now_ms: u64) {
        let next = RandomState::new();
        self.previous = std::mem::replace(&mut self.current, next);
        self.last_rotated_ms = now_ms;
    }

    #[must_use]
    pub fn issue(&self, addr: SocketAddr) -> u32 {
        hash_addr(&self.current, addr)
    }

    #[must_use]
    pub fn verify(&self, addr: SocketAddr, cookie: u32) -> bool {
        hash_addr(&self.current, addr) == cookie || hash_addr(&self.previous, addr) == cookie
    }
}

fn hash_addr(state: &RandomState, addr: SocketAddr) -> u32 {
    let raw = state.hash_one(addr);
    (raw ^ (raw >> 32)) as u32
}
