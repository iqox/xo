use std::collections::HashMap;
use std::net::IpAddr;

pub const RATE_WINDOW_MS: u64 = 10;
pub const DEFAULT_PACKET_LIMIT: u32 = 120;
pub const DEFAULT_GLOBAL_PACKET_LIMIT: u32 = 100_000;
pub const MAX_RATE_TRACKED_IPS: usize = 4_096;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Admission {
    Accept,
    Drop,
    Exceeded,
}

#[derive(Debug)]
pub struct RateLimiter {
    packet_limit: u32,
    global_packet_limit: u32,
    window_ms: u64,
    window_start_ms: u64,
    global: u32,
    per_ip: HashMap<IpAddr, u32>,
}

impl RateLimiter {
    #[must_use]
    pub fn new(packet_limit: u32, global_packet_limit: u32) -> Self {
        Self {
            packet_limit,
            global_packet_limit,
            window_ms: RATE_WINDOW_MS,
            window_start_ms: 0,
            global: 0,
            per_ip: HashMap::new(),
        }
    }

    #[must_use]
    pub fn with_bursts(self, windows: u32) -> Self {
        Self {
            packet_limit: self.packet_limit.saturating_mul(windows),
            global_packet_limit: self.global_packet_limit.saturating_mul(windows),
            window_ms: self.window_ms.saturating_mul(windows.into()),
            ..self
        }
    }

    pub fn admit(&mut self, ip: IpAddr, now_ms: u64) -> Admission {
        if now_ms.saturating_sub(self.window_start_ms) >= self.window_ms {
            self.window_start_ms = now_ms;
            self.global = 0;
            self.per_ip.clear();
        }
        if self.global >= self.global_packet_limit {
            return Admission::Drop;
        }
        self.global += 1;
        if !self.per_ip.contains_key(&ip) && self.per_ip.len() >= MAX_RATE_TRACKED_IPS {
            return Admission::Drop;
        }
        let count = self.per_ip.entry(ip).or_insert(0);
        *count = count.saturating_add(1);
        if *count > self.packet_limit {
            return Admission::Exceeded;
        }
        Admission::Accept
    }
}
