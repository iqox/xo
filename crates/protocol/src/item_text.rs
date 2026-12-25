use std::collections::BTreeMap;
use std::sync::Arc;

use xo_nbt::NbtTag;

use crate::item::ItemStack;

const DISPLAY: &str = "display";
const NAME: &str = "Name";
const LORE: &str = "Lore";
const ENCHANTMENTS: &str = "ench";
const ENCHANTMENT_ID: &str = "id";
const ENCHANTMENT_LEVEL: &str = "lvl";
const UNBREAKABLE: &str = "Unbreakable";
const TAGS: &str = "xo";
const DYE: &str = "customColor";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Enchantment {
    Protection = 0,
    FireProtection = 1,
    FeatherFalling = 2,
    BlastProtection = 3,
    ProjectileProtection = 4,
    Thorns = 5,
    Respiration = 6,
    DepthStrider = 7,
    AquaAffinity = 8,
    Sharpness = 9,
    Smite = 10,
    BaneOfArthropods = 11,
    Knockback = 12,
    FireAspect = 13,
    Looting = 14,
    Efficiency = 15,
    SilkTouch = 16,
    Unbreaking = 17,
    Fortune = 18,
    Power = 19,
    Punch = 20,
    Flame = 21,
    Infinity = 22,
    LuckOfTheSea = 23,
    Lure = 24,
    FrostWalker = 25,
    Mending = 26,
    Binding = 27,
    Vanishing = 28,
    Impaling = 29,
    Riptide = 30,
    Loyalty = 31,
    Channeling = 32,
    Multishot = 33,
    Piercing = 34,
    QuickCharge = 35,
    SoulSpeed = 36,
    SwiftSneak = 37,
    WindBurst = 38,
    Density = 39,
    Breach = 40,
    Lunge = 41,
}

impl Enchantment {
    #[must_use]
    pub const fn id(self) -> i16 {
        self as i16
    }
}

type Fields = BTreeMap<String, NbtTag>;

impl ItemStack {
    #[must_use]
    pub fn named(self, name: impl Into<String>) -> Self {
        self.with_section(DISPLAY, |display| {
            display.insert(NAME.to_owned(), NbtTag::String(name.into()));
        })
    }

    #[must_use]
    pub fn lore<L: Into<String>>(self, lines: impl IntoIterator<Item = L>) -> Self {
        let lines = lines.into_iter().map(|line| NbtTag::String(line.into()));
        self.with_section(DISPLAY, |display| {
            display.insert(LORE.to_owned(), NbtTag::List(lines.collect()));
        })
    }

    #[must_use]
    pub fn enchanted(self, enchantment: Enchantment, level: u8) -> Self {
        self.with_fields(|fields| {
            let current = fields.get(ENCHANTMENTS).and_then(NbtTag::as_list);
            let others = current.into_iter().flatten().filter(|other| {
                other.get(ENCHANTMENT_ID).and_then(NbtTag::as_i16) != Some(enchantment.id())
            });
            let added = NbtTag::Compound(Fields::from([
                (ENCHANTMENT_ID.to_owned(), NbtTag::Short(enchantment.id())),
                (ENCHANTMENT_LEVEL.to_owned(), NbtTag::Short(level.into())),
            ]));
            let all = others.cloned().chain([added]).collect();
            fields.insert(ENCHANTMENTS.to_owned(), NbtTag::List(all));
        })
    }

    #[must_use]
    pub fn enchantment_level(&self, enchantment: Enchantment) -> u8 {
        let enchantments = self
            .nbt
            .as_deref()
            .and_then(|nbt| nbt.get(ENCHANTMENTS)?.as_list());
        let levels = enchantments.into_iter().flatten().filter_map(|entry| {
            let id = entry.get(ENCHANTMENT_ID)?.as_i16()?;
            let level = entry.get(ENCHANTMENT_LEVEL)?.as_i16()?;
            (id == enchantment.id()).then(|| u8::try_from(level).ok())?
        });
        levels.max().unwrap_or(0)
    }

    #[must_use]
    pub fn unbreakable(self) -> Self {
        self.with_fields(|fields| {
            fields.insert(UNBREAKABLE.to_owned(), NbtTag::Byte(1));
        })
    }

    #[must_use]
    pub fn dyed(self, [red, green, blue]: [u8; 3]) -> Self {
        self.with_fields(|fields| {
            let colour = i32::from_be_bytes([u8::MAX, red, green, blue]);
            fields.insert(DYE.to_owned(), NbtTag::Int(colour));
        })
    }

    #[must_use]
    pub fn tagged(self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.with_section(TAGS, |tags| {
            tags.insert(key.into(), NbtTag::String(value.into()));
        })
    }

    #[must_use]
    pub fn custom_name(&self) -> Option<&str> {
        self.nbt.as_deref()?.get(DISPLAY)?.get(NAME)?.as_str()
    }

    #[must_use]
    pub fn tag(&self, key: &str) -> Option<&str> {
        self.nbt.as_deref()?.get(TAGS)?.get(key)?.as_str()
    }

    fn with_section(self, name: &str, change: impl FnOnce(&mut Fields)) -> Self {
        self.with_fields(|fields| {
            let current = fields.get(name).and_then(NbtTag::as_compound);
            let mut section = current.cloned().unwrap_or_default();
            change(&mut section);
            fields.insert(name.to_owned(), NbtTag::Compound(section));
        })
    }

    fn with_fields(mut self, change: impl FnOnce(&mut Fields)) -> Self {
        let current = self.nbt.as_deref().and_then(NbtTag::as_compound);
        let mut fields = current.cloned().unwrap_or_default();
        change(&mut fields);
        self.nbt = Some(Arc::new(NbtTag::Compound(fields)));
        self
    }
}
