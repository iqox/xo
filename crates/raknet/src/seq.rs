use std::cmp::Ordering;

pub const SEQ24_MASK: u32 = 0x00ff_ffff;
const SEQ24_HALF: i32 = 0x0080_0000;
const SEQ24_MODULUS: i32 = 0x0100_0000;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub struct Seq24(u32);

impl Seq24 {
    #[must_use]
    #[inline]
    pub const fn new(raw: u32) -> Self {
        Self(raw & SEQ24_MASK)
    }

    #[must_use]
    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }

    #[must_use]
    #[inline]
    pub const fn next(self) -> Self {
        Self((self.0 + 1) & SEQ24_MASK)
    }

    #[must_use]
    #[inline]
    pub const fn wrapping_add(self, delta: u32) -> Self {
        Self(self.0.wrapping_add(delta) & SEQ24_MASK)
    }

    #[must_use]
    #[inline]
    pub const fn wrapping_sub(self, other: Self) -> i32 {
        let mut diff = (self.0 as i32) - (other.0 as i32);
        if diff >= SEQ24_HALF {
            diff -= SEQ24_MODULUS;
        } else if diff < -SEQ24_HALF {
            diff += SEQ24_MODULUS;
        }
        diff
    }

    #[must_use]
    #[inline]
    pub fn cmp_wrapped(self, other: Self) -> Ordering {
        self.wrapping_sub(other).cmp(&0)
    }

    #[must_use]
    #[inline]
    pub const fn is_after(self, other: Self) -> bool {
        self.wrapping_sub(other) > 0
    }

    #[must_use]
    #[inline]
    pub const fn is_before(self, other: Self) -> bool {
        self.wrapping_sub(other) < 0
    }
}
