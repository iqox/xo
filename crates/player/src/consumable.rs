const USUAL_TICKS: u8 = 32;
const QUICK_TICKS: u8 = 16;
const SLOW_TICKS: u8 = 40;
pub(crate) const EARLIEST_TICKS: u8 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Consumable {
    pub(crate) ticks: u8,
    pub(crate) leaves: Option<&'static str>,
}

pub(crate) fn needs_hunger(name: &str) -> bool {
    !matches!(
        name,
        "minecraft:golden_apple"
            | "minecraft:enchanted_golden_apple"
            | "minecraft:chorus_fruit"
            | "minecraft:honey_bottle"
            | "minecraft:milk_bucket"
            | "minecraft:potion"
            | "minecraft:suspicious_stew"
    )
}

pub(crate) fn is_releasable(name: &str) -> bool {
    matches!(
        name,
        "minecraft:bow" | "minecraft:crossbow" | "minecraft:trident"
    )
}

pub(crate) fn consumable(name: &str) -> Option<Consumable> {
    let (ticks, leaves) = match name.strip_prefix("minecraft:")? {
        "golden_apple"
        | "enchanted_golden_apple"
        | "chorus_fruit"
        | "apple"
        | "baked_potato"
        | "beef"
        | "beetroot"
        | "bread"
        | "carrot"
        | "chicken"
        | "cod"
        | "cooked_beef"
        | "cooked_chicken"
        | "cooked_cod"
        | "cooked_mutton"
        | "cooked_porkchop"
        | "cooked_rabbit"
        | "cooked_salmon"
        | "cookie"
        | "glow_berries"
        | "golden_carrot"
        | "melon_slice"
        | "mutton"
        | "poisonous_potato"
        | "porkchop"
        | "potato"
        | "pufferfish"
        | "pumpkin_pie"
        | "rabbit"
        | "rotten_flesh"
        | "salmon"
        | "spider_eye"
        | "sweet_berries"
        | "tropical_fish" => (USUAL_TICKS, None),
        "dried_kelp" => (QUICK_TICKS, None),
        "honey_bottle" => (SLOW_TICKS, Some("minecraft:glass_bottle")),
        "potion" => (USUAL_TICKS, Some("minecraft:glass_bottle")),
        "milk_bucket" => (USUAL_TICKS, Some("minecraft:bucket")),
        "beetroot_soup" | "mushroom_stew" | "rabbit_stew" | "suspicious_stew" => {
            (USUAL_TICKS, Some("minecraft:bowl"))
        }
        _ => return None,
    };
    Some(Consumable { ticks, leaves })
}
