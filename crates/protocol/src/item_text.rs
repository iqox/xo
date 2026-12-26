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
const DAMAGE: &str = "Damage";
const REPAIR_COST: &str = "RepairCost";
const TAGS: &str = "xo";
const DYE: &str = "customColor";
const CHARGED_ITEM: &str = "chargedItem";
const CHARGED_NAME: &str = "Name";
const CHARGED_COUNT: &str = "Count";
const CHARGED_DAMAGE: &str = "Damage";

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
    pub const ALL: [Self; 42] = [
        Self::Protection,
        Self::FireProtection,
        Self::FeatherFalling,
        Self::BlastProtection,
        Self::ProjectileProtection,
        Self::Thorns,
        Self::Respiration,
        Self::DepthStrider,
        Self::AquaAffinity,
        Self::Sharpness,
        Self::Smite,
        Self::BaneOfArthropods,
        Self::Knockback,
        Self::FireAspect,
        Self::Looting,
        Self::Efficiency,
        Self::SilkTouch,
        Self::Unbreaking,
        Self::Fortune,
        Self::Power,
        Self::Punch,
        Self::Flame,
        Self::Infinity,
        Self::LuckOfTheSea,
        Self::Lure,
        Self::FrostWalker,
        Self::Mending,
        Self::Binding,
        Self::Vanishing,
        Self::Impaling,
        Self::Riptide,
        Self::Loyalty,
        Self::Channeling,
        Self::Multishot,
        Self::Piercing,
        Self::QuickCharge,
        Self::SoulSpeed,
        Self::SwiftSneak,
        Self::WindBurst,
        Self::Density,
        Self::Breach,
        Self::Lunge,
    ];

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
    pub fn enchantments(&self) -> Vec<(Enchantment, u8)> {
        let levels = Enchantment::ALL.map(|known| (known, self.enchantment_level(known)));
        levels.into_iter().filter(|(_, level)| *level > 0).collect()
    }

    #[must_use]
    pub fn damage(&self) -> i32 {
        self.number(DAMAGE)
    }

    #[must_use]
    pub fn with_damage(self, damage: i32) -> Self {
        self.with_number(DAMAGE, damage)
    }

    #[must_use]
    pub fn repair_cost(&self) -> i32 {
        self.number(REPAIR_COST)
    }

    #[must_use]
    pub fn with_repair_cost(self, levels: i32) -> Self {
        self.with_number(REPAIR_COST, levels)
    }

    #[must_use]
    pub fn unnamed(self) -> Self {
        if self.custom_name().is_none() {
            return self;
        }
        self.with_fields(|fields| {
            let current = fields.get(DISPLAY).and_then(NbtTag::as_compound);
            let mut display = current.cloned().unwrap_or_default();
            display.remove(NAME);
            if display.is_empty() {
                fields.remove(DISPLAY);
            } else {
                fields.insert(DISPLAY.to_owned(), NbtTag::Compound(display));
            }
        })
    }

    #[must_use]
    pub fn unbreakable(self) -> Self {
        self.with_fields(|fields| {
            fields.insert(UNBREAKABLE.to_owned(), NbtTag::Byte(1));
        })
    }

    #[must_use]
    pub fn is_unbreakable(&self) -> bool {
        self.nbt
            .as_deref()
            .and_then(|nbt| nbt.get(UNBREAKABLE)?.as_i8())
            .is_some_and(|flag| flag != 0)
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

    #[must_use]
    pub fn charged_with(self, name: &str, metadata: u32) -> Self {
        let damage = i16::try_from(metadata).unwrap_or(0);
        let item = NbtTag::Compound(Fields::from([
            (CHARGED_NAME.to_owned(), NbtTag::String(name.to_owned())),
            (CHARGED_COUNT.to_owned(), NbtTag::Byte(1)),
            (CHARGED_DAMAGE.to_owned(), NbtTag::Short(damage)),
        ]));
        self.with_fields(|fields| {
            fields.insert(CHARGED_ITEM.to_owned(), item);
        })
    }

    #[must_use]
    pub fn charged(&self) -> Option<(&str, u32)> {
        let item = self.nbt.as_deref()?.get(CHARGED_ITEM)?;
        let name = item.get(CHARGED_NAME)?.as_str()?;
        let damage = item
            .get(CHARGED_DAMAGE)
            .and_then(NbtTag::as_i16)
            .unwrap_or(0);
        let metadata = u32::try_from(damage).ok()?;
        Some((name, metadata))
    }

    #[must_use]
    pub fn uncharged(self) -> Self {
        self.without(CHARGED_ITEM)
    }

    fn number(&self, name: &str) -> i32 {
        let number = self.nbt.as_deref().and_then(|nbt| nbt.get(name)?.as_i32());
        number.unwrap_or(0).max(0)
    }

    fn with_number(self, name: &str, number: i32) -> Self {
        if number <= 0 {
            return self.without(name);
        }
        self.with_fields(|fields| {
            fields.insert(name.to_owned(), NbtTag::Int(number));
        })
    }

    fn without(self, name: &str) -> Self {
        if self
            .nbt
            .as_deref()
            .is_none_or(|nbt| nbt.get(name).is_none())
        {
            return self;
        }
        self.with_fields(|fields| {
            fields.remove(name);
        })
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
        self.nbt = (!fields.is_empty()).then(|| Arc::new(NbtTag::Compound(fields)));
        self
    }
}
