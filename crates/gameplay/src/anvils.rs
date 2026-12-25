use std::collections::BTreeMap;

use xo_player::{
    Control, Craft, Crafted, Craftwork, Module, PlayerId, PlayerView, Sound, Station, Zone,
    enchantment_fits, enchantment_rivals, highest_enchantment_level,
};
use xo_protocol::{Enchantment, GameMode, ItemStack};

use crate::crafting::items_tagged;
use crate::enchanting::rarity;

pub const MAX_NAME_CHARACTERS: usize = 50;
pub const TOO_EXPENSIVE: u32 = 40;
const WEAR_CHANCE: f64 = 0.12;
const REPAIRS_PER_ITEM: i32 = 4;
const BONUS_PERCENT: i32 = 12;
const REPAIR_LEVELS: u32 = 2;
const USE_SOUND: &str = "random.anvil_use";
const BREAK_SOUND: &str = "random.anvil_break";
const NEXT_STATES: [(&str, Option<&str>); 3] = [
    ("minecraft:anvil", Some("minecraft:chipped_anvil")),
    ("minecraft:chipped_anvil", Some("minecraft:damaged_anvil")),
    ("minecraft:damaged_anvil", None),
];

const OTHER_DURABILITY: [(&str, u16); 9] = [
    ("bow", 384),
    ("crossbow", 464),
    ("shield", 336),
    ("elytra", 432),
    ("fishing_rod", 384),
    ("flint_and_steel", 64),
    ("brush", 64),
    ("carrot_on_a_stick", 25),
    ("warped_fungus_on_a_stick", 100),
];
const MATERIALS: [(&str, &str); 13] = [
    ("wooden_", "#planks"),
    ("stone_", "#stone_tool_materials"),
    ("copper_", "copper_ingot"),
    ("iron_", "iron_ingot"),
    ("chainmail_", "iron_ingot"),
    ("golden_", "gold_ingot"),
    ("diamond_", "diamond"),
    ("netherite_", "netherite_ingot"),
    ("leather_", "leather"),
    ("turtle_helmet", "turtle_scute"),
    ("elytra", "phantom_membrane"),
    ("shield", "#planks"),
    ("mace", "breeze_rod"),
];

#[derive(Debug)]
struct Kind {
    name: String,
    durability: Option<i32>,
    materials: Vec<i32>,
}

#[derive(Debug, Default)]
pub struct Anvils {
    kinds: BTreeMap<i32, Kind>,
    enchanted_book: Option<i32>,
}

#[must_use]
pub fn module() -> Anvils {
    Anvils::default()
}

impl Module for Anvils {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        for (full_name, network_id) in level.items() {
            let name = full_name.strip_prefix("minecraft:").unwrap_or(full_name);
            let other = OTHER_DURABILITY.iter().find(|(known, _)| *known == name);
            let durability = level
                .durability(network_id)
                .or(other.map(|(_, uses)| *uses));
            let mut known = Enchantment::ALL.into_iter();
            if durability.is_none() && !known.any(|known| enchantment_fits(known, name)) {
                continue;
            }
            let materials = MATERIALS.iter().filter(|_| durability.is_some());
            let material = materials
                .filter(|(kind, _)| name.starts_with(kind))
                .map(|(_, material)| *material)
                .next();
            let materials = material.map_or_else(Vec::new, |name| {
                let names: Vec<&str> = match name.strip_prefix('#') {
                    Some(tag) => items_tagged(tag).collect(),
                    None => vec![name],
                };
                let items = names.iter().filter_map(|name| level.item(name, 1));
                items.map(|item| item.network_id).collect()
            });
            let kind = Kind {
                name: name.to_owned(),
                durability: durability.map(i32::from),
                materials,
            };
            self.kinds.insert(network_id, kind);
        }
        self.enchanted_book = level.item("enchanted_book", 1).map(|item| item.network_id);
        level.open_stations(&[Station::Anvil]);
    }

    fn may_craft(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        _station: Station,
        craft: &Craft,
        inputs: &[ItemStack],
    ) -> Option<Crafted> {
        let (Craft::Combine { name }, [input, material]) = (craft, inputs) else {
            return None;
        };
        let is_free = player.session.game_mode() == GameMode::Creative;
        self.combine(input, material, name.as_deref(), is_free)
    }

    fn crafted(&mut self, level: &mut Control<'_, Self>, id: PlayerId, work: &Craftwork) {
        let (Station::Anvil, Some(position)) = (work.station, work.position) else {
            return;
        };
        let player = level.player(id);
        let mode = player.and_then(|player| Some(player.session()?.game_mode()));
        let is_worn = mode != Some(GameMode::Creative) && level.roll() < WEAR_CHANCE;
        let is_broken = is_worn && wear(level, position) == Some(Wear::Broken);
        let sound = if is_broken { BREAK_SOUND } else { USE_SOUND };
        let centre = position.map(|side| side as f32 + 0.5);
        level.play_sound(&Sound::new(sound), centre);
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Wear {
    Cracked,
    Broken,
}

fn wear(level: &mut Control<'_, Anvils>, position: [i32; 3]) -> Option<Wear> {
    let next = {
        let terrain = level.terrain();
        let state = terrain.palette.state(terrain.block(position)?)?;
        let (_, next) = NEXT_STATES.iter().find(|(name, _)| *name == state.name)?;
        next.map(|name| terrain.palette.hash(name, &state.states))
    };
    let (block, wear) = match next {
        Some(cracked) => (cracked?, Wear::Cracked),
        None => (level.block("air")?, Wear::Broken),
    };
    let is_allowed = level.may_edit(Zone::between(position, position));
    let is_set = is_allowed && level.set_block(position, block).is_ok();
    is_set.then_some(wear)
}

impl Anvils {
    fn combine(
        &self,
        input: &ItemStack,
        material: &ItemStack,
        name: Option<&str>,
        is_free: bool,
    ) -> Option<Crafted> {
        if input.count == 0 {
            return None;
        }
        let joined = if material.count > 0 {
            self.joined(input, material)?
        } else {
            Joined::untouched(input)
        };
        let renamed = match name {
            Some(name) => renamed(joined.result.clone(), name)?,
            None => None,
        };
        let is_joined = joined.levels > 0;
        let work = joined.levels + u32::from(renamed.is_some());
        if work == 0 || (material.count > 0 && !is_joined) {
            return None;
        }
        let costs = [input, material].map(|item| u32::try_from(item.repair_cost()).unwrap_or(0));
        let total = costs[0].saturating_add(costs[1]).saturating_add(work);
        let total = match is_joined {
            true => total,
            false => total.min(TOO_EXPENSIVE - 1),
        };
        if total >= TOO_EXPENSIVE && !is_free {
            return None;
        }
        let dearest = input.repair_cost().max(material.repair_cost());
        let next_cost = match is_joined {
            true => dearest.saturating_mul(2).saturating_add(1),
            false => dearest,
        };
        let result = renamed.unwrap_or(joined.result);
        Some(Crafted {
            consumed: vec![(0, u8::try_from(input.count).ok()?), (1, joined.spent)],
            results: vec![result.with_repair_cost(next_cost)],
            levels: if is_free {
                0
            } else {
                u16::try_from(total).ok()?
            },
        })
    }

    fn joined(&self, input: &ItemStack, material: &ItemStack) -> Option<Joined> {
        let kind = self.kinds.get(&input.network_id);
        if let Some((kind, durability)) = kind.and_then(|kind| Some((kind, kind.durability?)))
            && kind.materials.contains(&material.network_id)
        {
            return repaired(input, material, durability);
        }
        let is_book = Some(material.network_id) == self.enchanted_book;
        let durability = kind.and_then(|kind| kind.durability);
        let twin = durability.filter(|_| input.network_id == material.network_id);
        if input.count != 1 || (!is_book && twin.is_none()) {
            return None;
        }
        let mut joined = Joined::untouched(input);
        joined.spent = 1;
        if let Some(durability) = twin {
            let left = [input, material].map(|item| (durability - item.damage()).max(0));
            let bonus = durability * BONUS_PERCENT / 100;
            let damage = (durability - left[0] - left[1] - bonus).max(0);
            if damage < input.damage() {
                joined.result = joined.result.with_damage(damage);
                joined.levels += REPAIR_LEVELS;
            }
        }
        for (enchantment, level) in material.enchantments() {
            joined.add(enchantment, level, is_book, |enchantment| {
                Some(input.network_id) == self.enchanted_book
                    || kind.is_some_and(|kind| enchantment_fits(enchantment, &kind.name))
            });
        }
        Some(joined)
    }
}

struct Joined {
    result: ItemStack,
    levels: u32,
    spent: u8,
}

impl Joined {
    fn untouched(input: &ItemStack) -> Self {
        Self {
            result: input.clone(),
            levels: 0,
            spent: 0,
        }
    }

    fn add(
        &mut self,
        enchantment: Enchantment,
        level: u8,
        is_book: bool,
        fits: impl Fn(Enchantment) -> bool,
    ) {
        let mut rivals = enchantment_rivals(enchantment);
        let has_rival = rivals.any(|(rival, _)| self.result.enchantment_level(rival) > 0);
        let current = self.result.enchantment_level(enchantment);
        let highest = highest_enchantment_level(enchantment);
        let level = match level == current {
            true => level.saturating_add(1),
            false => level,
        };
        let level = level.min(highest);
        if has_rival || !fits(enchantment) || level <= current {
            return;
        }
        let price = match is_book {
            true => (rarity(enchantment) / 2).max(1),
            false => rarity(enchantment),
        };
        self.levels += price * u32::from(level - current);
        self.result = self.result.clone().enchanted(enchantment, level);
    }
}

fn repaired(input: &ItemStack, material: &ItemStack, durability: i32) -> Option<Joined> {
    let step = (durability / REPAIRS_PER_ITEM).max(1);
    let most = i32::from(material.count.min(u16::from(u8::MAX)));
    let needed = input.damage().min(durability).saturating_add(step - 1) / step;
    let spent = u8::try_from(needed.min(most)).ok()?;
    (spent > 0 && input.count == 1).then(|| Joined {
        result: input
            .clone()
            .with_damage((input.damage() - step * i32::from(spent)).max(0)),
        levels: spent.into(),
        spent,
    })
}

fn renamed(item: ItemStack, name: &str) -> Option<Option<ItemStack>> {
    if name.chars().any(char::is_control) || name.chars().count() > MAX_NAME_CHARACTERS {
        return None;
    }
    let current = item.custom_name();
    if name.trim().is_empty() {
        return Some(current.is_some().then(|| item.clone().unnamed()));
    }
    Some((current != Some(name)).then(|| item.clone().named(name)))
}
