pub const BATCH_BUDGET_CAPACITY: u32 = 200;
pub const BATCH_BUDGET_PER_SECOND: u32 = 40;
pub const PACKET_BUDGET_CAPACITY: u32 = 2_000;
pub const PACKET_BUDGET_PER_SECOND: u32 = 400;

pub const UNPACKED_KIB_BUDGET_CAPACITY: u32 = 16 * 1_024;
pub const UNPACKED_KIB_BUDGET_PER_SECOND: u32 = 1_024;

const MILLIS_PER_SECOND: u64 = 1_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PacketBudget {
    capacity: u32,
    refill_per_second: u32,
    available_millis: u64,
    last_millis: u64,
}

impl PacketBudget {
    #[must_use]
    pub fn new(capacity: u32, refill_per_second: u32, now_millis: u64) -> Self {
        Self {
            capacity,
            refill_per_second,
            available_millis: u64::from(capacity) * MILLIS_PER_SECOND,
            last_millis: now_millis,
        }
    }

    #[must_use]
    pub fn available(&self) -> u32 {
        u32::try_from(self.available_millis / MILLIS_PER_SECOND).unwrap_or(u32::MAX)
    }

    pub fn admit(&mut self, now_millis: u64, amount: u32) -> bool {
        let elapsed = now_millis.saturating_sub(self.last_millis);
        self.last_millis = self.last_millis.max(now_millis);
        let ceiling = u64::from(self.capacity) * MILLIS_PER_SECOND;
        self.available_millis = self
            .available_millis
            .saturating_add(elapsed.saturating_mul(u64::from(self.refill_per_second)))
            .min(ceiling);
        let cost = u64::from(amount) * MILLIS_PER_SECOND;
        if cost > self.available_millis {
            return false;
        }
        self.available_millis -= cost;
        true
    }
}
