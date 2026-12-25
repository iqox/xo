use std::collections::BTreeMap;

use xo_nbt::NbtTag;

pub const MAX_FIREWORK_BURSTS: usize = 7;
pub const MAX_BURST_COLOURS: usize = 8;
pub const MAX_FIREWORK_FLIGHT: u32 = 100;

const USUAL_FLIGHT: u32 = 30;
const TICKS_PER_POWDER: u32 = 10;
const BLAST: &str = "firework.blast";
const LARGE_BLAST: &str = "firework.large_blast";
const TWINKLE: &str = "firework.twinkle";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BurstShape {
    SmallBall = 0,
    LargeBall = 1,
    Star = 2,
    Creeper = 3,
    Spray = 4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dye {
    Black = 0,
    Red = 1,
    Green = 2,
    Brown = 3,
    Blue = 4,
    Purple = 5,
    Cyan = 6,
    LightGray = 7,
    Gray = 8,
    Pink = 9,
    Lime = 10,
    Yellow = 11,
    LightBlue = 12,
    Magenta = 13,
    Orange = 14,
    White = 15,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Burst {
    shape: BurstShape,
    colours: Vec<Dye>,
    fades: Vec<Dye>,
    twinkles: bool,
    has_trail: bool,
}

impl Burst {
    #[must_use]
    pub fn new(shape: BurstShape, colours: &[Dye]) -> Self {
        Self {
            shape,
            colours: bounded(colours),
            fades: Vec::new(),
            twinkles: false,
            has_trail: false,
        }
    }

    #[must_use]
    pub fn fading_to(self, colours: &[Dye]) -> Self {
        Self {
            fades: bounded(colours),
            ..self
        }
    }

    #[must_use]
    pub fn twinkling(self) -> Self {
        Self {
            twinkles: true,
            ..self
        }
    }

    #[must_use]
    pub fn with_trail(self) -> Self {
        Self {
            has_trail: true,
            ..self
        }
    }

    fn to_nbt(&self) -> NbtTag {
        let dyes = |dyes: &[Dye]| NbtTag::ByteArray(dyes.iter().map(|dye| *dye as u8).collect());
        let colours: &[Dye] = if self.colours.is_empty() {
            &[Dye::White]
        } else {
            self.colours.as_slice()
        };
        compound([
            ("FireworkType", NbtTag::Byte(self.shape as i8)),
            ("FireworkColor", dyes(colours)),
            ("FireworkFade", dyes(&self.fades)),
            ("FireworkFlicker", NbtTag::Byte(self.twinkles.into())),
            ("FireworkTrail", NbtTag::Byte(self.has_trail.into())),
        ])
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Firework {
    bursts: Vec<Burst>,
    flight: u32,
}

impl Default for Firework {
    fn default() -> Self {
        Self {
            bursts: Vec::new(),
            flight: USUAL_FLIGHT,
        }
    }
}

impl Firework {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn burst(mut self, burst: Burst) -> Self {
        if self.bursts.len() < MAX_FIREWORK_BURSTS {
            self.bursts.push(burst);
        }
        self
    }

    #[must_use]
    pub fn flying_for(self, ticks: u32) -> Self {
        Self {
            flight: ticks.clamp(1, MAX_FIREWORK_FLIGHT),
            ..self
        }
    }

    pub(crate) fn flight(&self) -> u32 {
        self.flight
    }

    pub(crate) fn to_nbt(&self) -> NbtTag {
        let powder = i8::try_from(self.flight / TICKS_PER_POWDER).unwrap_or(i8::MAX);
        let bursts = self.bursts.iter().map(Burst::to_nbt).collect();
        compound([(
            "Fireworks",
            compound([
                ("Explosions", NbtTag::List(bursts)),
                ("Flight", NbtTag::Byte(powder)),
            ]),
        )])
    }

    pub(crate) fn sounds(&self) -> impl Iterator<Item = &'static str> {
        let is_large = |burst: &Burst| burst.shape == BurstShape::LargeBall;
        let has_large = self.bursts.iter().any(is_large);
        let blast = if has_large { LARGE_BLAST } else { BLAST };
        let twinkles = self.bursts.iter().any(|burst| burst.twinkles);
        let blast = (!self.bursts.is_empty()).then_some(blast);
        blast.into_iter().chain(twinkles.then_some(TWINKLE))
    }
}

fn bounded(dyes: &[Dye]) -> Vec<Dye> {
    dyes.iter().copied().take(MAX_BURST_COLOURS).collect()
}

fn compound<const N: usize>(fields: [(&str, NbtTag); N]) -> NbtTag {
    let fields = fields.map(|(name, value)| (name.to_owned(), value));
    NbtTag::Compound(BTreeMap::from(fields))
}
