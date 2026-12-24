use xo_protocol::Enchantment::{self, *};

const WORN: [&str; 4] = ["_helmet", "_chestplate", "_leggings", "_boots"];
const DIGGERS: [&str; 4] = ["_pickaxe", "_axe", "_shovel", "_hoe"];
const DURABLE: [&str; 22] = [
    "_helmet",
    "_chestplate",
    "_leggings",
    "_boots",
    "_pickaxe",
    "_axe",
    "_shovel",
    "_hoe",
    "_sword",
    "_spear",
    "mace",
    "bow",
    "crossbow",
    "trident",
    "shield",
    "elytra",
    "shears",
    "brush",
    "flint_and_steel",
    "fishing_rod",
    "carrot_on_a_stick",
    "warped_fungus_on_a_stick",
];
const HEADGEAR: [&str; 3] = ["carved_pumpkin", "_skull", "_head"];

const EXCLUSIVE: [&[Enchantment]; 8] = [
    &[
        Protection,
        FireProtection,
        BlastProtection,
        ProjectileProtection,
    ],
    &[Sharpness, Smite, BaneOfArthropods, Density, Breach],
    &[SilkTouch, Fortune],
    &[Infinity, Mending],
    &[DepthStrider, FrostWalker],
    &[Multishot, Piercing],
    &[Riptide, Loyalty],
    &[Riptide, Channeling],
];

pub(crate) const NAMES: [&str; 42] = [
    "protection",
    "fire_protection",
    "feather_falling",
    "blast_protection",
    "projectile_protection",
    "thorns",
    "respiration",
    "depth_strider",
    "aqua_affinity",
    "sharpness",
    "smite",
    "bane_of_arthropods",
    "knockback",
    "fire_aspect",
    "looting",
    "efficiency",
    "silk_touch",
    "unbreaking",
    "fortune",
    "power",
    "punch",
    "flame",
    "infinity",
    "luck_of_the_sea",
    "lure",
    "frost_walker",
    "mending",
    "binding",
    "vanishing",
    "impaling",
    "riptide",
    "loyalty",
    "channeling",
    "multishot",
    "piercing",
    "quick_charge",
    "soul_speed",
    "swift_sneak",
    "wind_burst",
    "density",
    "breach",
    "lunge",
];

const ALL: [Enchantment; NAMES.len()] = [
    Protection,
    FireProtection,
    FeatherFalling,
    BlastProtection,
    ProjectileProtection,
    Thorns,
    Respiration,
    DepthStrider,
    AquaAffinity,
    Sharpness,
    Smite,
    BaneOfArthropods,
    Knockback,
    FireAspect,
    Looting,
    Efficiency,
    SilkTouch,
    Unbreaking,
    Fortune,
    Power,
    Punch,
    Flame,
    Infinity,
    LuckOfTheSea,
    Lure,
    FrostWalker,
    Mending,
    Binding,
    Vanishing,
    Impaling,
    Riptide,
    Loyalty,
    Channeling,
    Multishot,
    Piercing,
    QuickCharge,
    SoulSpeed,
    SwiftSneak,
    WindBurst,
    Density,
    Breach,
    Lunge,
];

pub(crate) fn enchantment_named(name: &str) -> Option<Enchantment> {
    let index = NAMES.iter().position(|known| *known == name)?;
    ALL.get(index).copied()
}

pub(crate) const fn highest_level(enchantment: Enchantment) -> u8 {
    match enchantment {
        Sharpness | Smite | BaneOfArthropods | Efficiency | Power | Impaling | Density => 5,
        Protection | FireProtection | FeatherFalling | BlastProtection | ProjectileProtection
        | Piercing | Breach => 4,
        Thorns | Respiration | DepthStrider | Looting | Unbreaking | Fortune | LuckOfTheSea
        | Lure | Riptide | Loyalty | QuickCharge | SoulSpeed | SwiftSneak | WindBurst | Lunge => 3,
        Knockback | FireAspect | Punch | FrostWalker => 2,
        AquaAffinity | SilkTouch | Flame | Infinity | Mending | Binding | Vanishing
        | Channeling | Multishot => 1,
    }
}

pub(crate) fn fits(enchantment: Enchantment, item: &str) -> bool {
    let item = item.strip_prefix("minecraft:").unwrap_or(item);
    let is_one_of = |kinds: &[&str]| {
        kinds.iter().any(|kind| {
            if kind.starts_with('_') {
                item.ends_with(kind)
            } else {
                item == *kind
            }
        })
    };
    match enchantment {
        Protection | FireProtection | BlastProtection | ProjectileProtection | Thorns => {
            is_one_of(&WORN)
        }
        Respiration | AquaAffinity => is_one_of(&["_helmet"]),
        SwiftSneak => is_one_of(&["_leggings"]),
        FeatherFalling | DepthStrider | FrostWalker | SoulSpeed => is_one_of(&["_boots"]),
        Sharpness => is_one_of(&["_sword", "_axe", "_spear"]),
        Smite | BaneOfArthropods => is_one_of(&["_sword", "_axe", "_spear", "mace"]),
        Knockback | Looting => is_one_of(&["_sword", "_spear"]),
        FireAspect => is_one_of(&["_sword", "_spear", "mace"]),
        Efficiency => is_one_of(&DIGGERS) || item == "shears",
        SilkTouch | Fortune => is_one_of(&DIGGERS),
        Unbreaking | Mending => is_one_of(&DURABLE),
        Binding => is_one_of(&WORN) || is_one_of(&HEADGEAR) || item == "elytra",
        Vanishing => is_one_of(&DURABLE) || is_one_of(&HEADGEAR) || item == "compass",
        Power | Punch | Flame | Infinity => item == "bow",
        LuckOfTheSea | Lure => item == "fishing_rod",
        Impaling | Riptide | Loyalty | Channeling => item == "trident",
        Multishot | Piercing | QuickCharge => item == "crossbow",
        WindBurst | Density | Breach => item == "mace",
        Lunge => is_one_of(&["_spear"]),
    }
}

pub(crate) fn rivals(
    enchantment: Enchantment,
) -> impl Iterator<Item = (Enchantment, &'static str)> {
    let groups = EXCLUSIVE
        .iter()
        .filter(move |group| group.contains(&enchantment));
    let rivals = groups.flat_map(|group| group.iter().copied());
    let rivals = rivals.filter(move |rival| *rival != enchantment);
    rivals.filter_map(|rival| Some((rival, *NAMES.get(usize::try_from(rival.id()).ok()?)?)))
}
