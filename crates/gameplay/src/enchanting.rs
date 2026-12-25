use std::collections::BTreeMap;

use xo_player::{
    Control, Craft, Crafted, Craftwork, EnchantOffer, Module, PlayerId, PlayerView, Station,
    enchantment_fits, enchantment_rivals, highest_enchantment_level,
};
use xo_protocol::Enchantment::{self, *};
use xo_protocol::{GameMode, ItemInstance, ItemStack};

const BOOKSHELF: &str = "minecraft:bookshelf";
const AIR: &str = "minecraft:air";
const MOST_SHELVES: u32 = 15;
const SHELF_DISTANCE: i32 = 2;
const BOOK_WORTH: u32 = 1;
const FEWEST_BONUS: u32 = 850;
const BONUS_STEPS: u32 = 151;
const WHOLE: u32 = 1_000;
const MORE_CHANCES: u32 = 50;
const STRONGEST: u32 = 100;
const WORDS_IN_NAME: usize = 3;
const WORDS: [&str; 16] = [
    "amber", "breeze", "cinder", "drift", "ember", "frost", "glimmer", "hollow", "ivory", "jade",
    "lantern", "moss", "north", "quartz", "river", "thunder",
];

const TOOL_WORTH: [(&str, u32); 7] = [
    ("wooden", 15),
    ("stone", 5),
    ("copper", 13),
    ("iron", 14),
    ("golden", 22),
    ("diamond", 10),
    ("netherite", 15),
];
const TOOLS: [&str; 6] = ["sword", "axe", "pickaxe", "shovel", "hoe", "spear"];
const ARMOUR_WORTH: [(&str, u32); 7] = [
    ("leather", 15),
    ("copper", 8),
    ("chainmail", 12),
    ("iron", 9),
    ("golden", 25),
    ("diamond", 10),
    ("netherite", 15),
];
const ARMOUR: [&str; 4] = ["helmet", "chestplate", "leggings", "boots"];
const OTHER_WORTH: [(&str, u32); 6] = [
    ("turtle_helmet", 9),
    ("mace", 15),
    ("bow", 1),
    ("crossbow", 1),
    ("trident", 1),
    ("fishing_rod", 1),
];

struct Odds {
    enchantment: Enchantment,
    first: u32,
    step: u32,
    reach: Reach,
}

enum Reach {
    Above(u32),
    UpTo(u32),
}

const fn odds(enchantment: Enchantment, first: u32, step: u32, reach: Reach) -> Odds {
    Odds {
        enchantment,
        first,
        step,
        reach,
    }
}

const ODDS: [Odds; 35] = [
    odds(Protection, 1, 11, Reach::Above(11)),
    odds(FireProtection, 10, 8, Reach::Above(8)),
    odds(FeatherFalling, 5, 6, Reach::Above(6)),
    odds(BlastProtection, 5, 8, Reach::Above(8)),
    odds(ProjectileProtection, 3, 6, Reach::Above(6)),
    odds(Thorns, 10, 20, Reach::Above(50)),
    odds(Respiration, 10, 10, Reach::Above(30)),
    odds(DepthStrider, 10, 10, Reach::Above(15)),
    odds(AquaAffinity, 1, 0, Reach::Above(40)),
    odds(Sharpness, 1, 11, Reach::Above(20)),
    odds(Smite, 5, 8, Reach::Above(20)),
    odds(BaneOfArthropods, 5, 8, Reach::Above(20)),
    odds(Knockback, 5, 20, Reach::Above(50)),
    odds(FireAspect, 10, 20, Reach::Above(50)),
    odds(Looting, 15, 9, Reach::Above(50)),
    odds(Efficiency, 1, 10, Reach::Above(50)),
    odds(SilkTouch, 15, 0, Reach::Above(50)),
    odds(Unbreaking, 5, 8, Reach::Above(50)),
    odds(Fortune, 15, 9, Reach::Above(50)),
    odds(Power, 1, 10, Reach::Above(15)),
    odds(Punch, 12, 20, Reach::Above(25)),
    odds(Flame, 20, 0, Reach::UpTo(50)),
    odds(Infinity, 20, 0, Reach::UpTo(50)),
    odds(LuckOfTheSea, 15, 9, Reach::Above(50)),
    odds(Lure, 15, 9, Reach::Above(50)),
    odds(Impaling, 1, 8, Reach::Above(20)),
    odds(Riptide, 17, 7, Reach::UpTo(50)),
    odds(Loyalty, 12, 7, Reach::UpTo(50)),
    odds(Channeling, 25, 0, Reach::UpTo(50)),
    odds(Multishot, 20, 0, Reach::UpTo(50)),
    odds(Piercing, 1, 10, Reach::UpTo(50)),
    odds(QuickCharge, 12, 20, Reach::UpTo(50)),
    odds(Density, 5, 8, Reach::Above(20)),
    odds(Breach, 15, 9, Reach::Above(50)),
    odds(Lunge, 5, 8, Reach::Above(20)),
];

impl Odds {
    fn level_at(&self, power: u32) -> Option<u8> {
        let highest = highest_enchantment_level(self.enchantment);
        (1..=highest).rev().find(|level| {
            let first = self.first + self.step * (u32::from(*level) - 1);
            let last = match self.reach {
                Reach::Above(more) => first + more,
                Reach::UpTo(last) => last,
            };
            (first..=last).contains(&power)
        })
    }
}

pub(crate) const fn rarity(enchantment: Enchantment) -> u32 {
    match enchantment {
        Protection | Sharpness | Efficiency | Power | Piercing => 1,
        FireProtection | FeatherFalling | ProjectileProtection | Smite | BaneOfArthropods
        | Knockback | Unbreaking | Loyalty | QuickCharge | Density | Lunge => 2,
        BlastProtection | Respiration | DepthStrider | AquaAffinity | FireAspect | Looting
        | Fortune | Punch | Flame | LuckOfTheSea | Lure | FrostWalker | Mending | Impaling
        | Riptide | Multishot | WindBurst | Breach => 4,
        Thorns | SilkTouch | Infinity | Binding | Vanishing | Channeling | SoulSpeed
        | SwiftSneak => 8,
    }
}

const fn weight(enchantment: Enchantment) -> u32 {
    match rarity(enchantment) {
        1 => 10,
        2 => 5,
        4 => 2,
        _ => 1,
    }
}

struct Kind {
    worth: u32,
    odds: Vec<&'static Odds>,
}

#[derive(Default)]
pub struct Enchanting {
    kinds: BTreeMap<i32, Kind>,
    book: Option<i32>,
    enchanted_book: Option<ItemStack>,
    lapis: Option<i32>,
}

#[must_use]
pub fn module() -> Enchanting {
    Enchanting::default()
}

#[derive(Debug, Default)]
pub struct Enchanter {
    seed: Option<u64>,
    laid: Option<ItemInstance>,
    offers: Vec<EnchantOffer>,
}

impl Module for Enchanting {
    type Player = Enchanter;

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let tools = made_of(&TOOL_WORTH, &TOOLS);
        let armour = made_of(&ARMOUR_WORTH, &ARMOUR);
        let others = OTHER_WORTH.map(|(name, worth)| (name.to_owned(), worth));
        for (name, worth) in tools.chain(armour).chain(others) {
            let fitting = ODDS.iter().filter(|odds| {
                let is_first_choice = odds.enchantment != Thorns || name.ends_with("_chestplate");
                is_first_choice && enchantment_fits(odds.enchantment, &name)
            });
            if let Some(item) = level.item(&name, 1) {
                let odds = fitting.collect();
                self.kinds.insert(item.network_id, Kind { worth, odds });
            }
        }
        self.book = level.item("book", 1).map(|item| item.network_id);
        if let Some(book) = self.book {
            let odds = ODDS.iter().collect();
            let worth = BOOK_WORTH;
            self.kinds.insert(book, Kind { worth, odds });
        }
        self.enchanted_book = level.item("enchanted_book", 1);
        self.lapis = level.item("lapis_lazuli", 1).map(|item| item.network_id);
        level.open_stations(&[Station::EnchantingTable]);
    }

    fn laid(&mut self, level: &mut Control<'_, Self>, id: PlayerId, station: Station) {
        if station != Station::EnchantingTable {
            return;
        }
        let session = level.player(id).and_then(|player| {
            let session = player.session()?;
            let is_open = session.open_station() == Some(station);
            let [laid, ..] = session.inventory().grid();
            is_open.then_some((session.open_container()?, laid))
        });
        let Some((table, laid)) = session else {
            return;
        };
        let roll = level.roll().to_bits();
        let shelves = shelves_around(level, table);
        let Some(enchanter) = level.data(id) else {
            return;
        };
        if enchanter.laid.as_ref() == Some(&laid) {
            return;
        }
        let seed = *enchanter.seed.get_or_insert(roll);
        let is_plain = laid.stack.count == 1 && laid.stack.enchantments().is_empty();
        let kind = self.kinds.get(&laid.stack.network_id);
        let kind = kind.filter(|_| is_plain);
        let offers = kind.map_or_else(Vec::new, |kind| kind.offers(seed, shelves));
        enchanter.laid = Some(laid);
        enchanter.offers.clone_from(&offers);
        if let Some(mut player) = level.player(id) {
            player.offer_enchantments(&offers);
        }
    }

    fn closed(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _position: [i32; 3]) {
        if let Some(enchanter) = level.data(id) {
            enchanter.laid = None;
            enchanter.offers.clear();
        }
    }

    fn may_craft(
        &mut self,
        player: &mut PlayerView<'_, Enchanter>,
        _station: Station,
        craft: &Craft,
        inputs: &[ItemStack],
    ) -> Option<Crafted> {
        let (Craft::Enchant { offer }, [item, lapis]) = (craft, inputs) else {
            return None;
        };
        let offered = player.data.offers.get(*offer)?;
        let laid = player.data.laid.as_ref()?;
        if laid.stack != *item || item.count != 1 {
            return None;
        }
        let price = u8::try_from(*offer).ok()?.checked_add(1)?;
        let is_free = player.session.game_mode() == GameMode::Creative;
        let is_affordable = is_free
            || (player.session.experience().level >= u16::from(offered.levels.max(price))
                && Some(lapis.network_id) == self.lapis
                && lapis.count >= u16::from(price));
        if !is_affordable {
            return None;
        }
        let blank = if Some(item.network_id) == self.book {
            ItemStack {
                nbt: item.nbt.clone(),
                ..self.enchanted_book.clone()?
            }
        } else {
            item.clone()
        };
        let enchantments = offered.enchantments.iter();
        let result = enchantments.fold(blank, |item, (enchantment, level)| {
            item.enchanted(*enchantment, *level)
        });
        let spent = if is_free { 0 } else { price };
        Some(Crafted {
            consumed: vec![(0, 1), (1, spent)],
            results: vec![result],
            levels: spent.into(),
        })
    }

    fn crafted(&mut self, level: &mut Control<'_, Self>, id: PlayerId, work: &Craftwork) {
        if work.station != Station::EnchantingTable {
            return;
        }
        let seed = level.roll().to_bits();
        if let Some(enchanter) = level.data(id) {
            enchanter.seed = Some(seed);
            enchanter.laid = None;
            enchanter.offers.clear();
        }
    }
}

impl Kind {
    fn offers(&self, seed: u64, shelves: u32) -> Vec<EnchantOffer> {
        let mut dice = Dice(seed);
        let base = 1 + dice.below(8) + shelves / 2 + dice.below(shelves + 1);
        let levels = [(base / 3).max(1), base * 2 / 3 + 1, base.max(shelves * 2)];
        let offers = levels.map(|levels| EnchantOffer {
            levels: u8::try_from(levels).unwrap_or(u8::MAX),
            enchantments: self.choose(&mut dice, levels),
            name: dice.name(),
        });
        offers.into()
    }

    fn choose(&self, dice: &mut Dice, levels: u32) -> Vec<(Enchantment, u8)> {
        let half = self.worth / 4 + 1;
        let power = levels + 1 + dice.below(half) + dice.below(half);
        let bonus = FEWEST_BONUS + dice.below(BONUS_STEPS) + dice.below(BONUS_STEPS);
        let power = ((power * bonus + WHOLE / 2) / WHOLE).max(1);
        let mut possible = (power..=STRONGEST)
            .map(|power| self.possible(power))
            .find(|possible| !possible.is_empty())
            .unwrap_or_default();
        let mut chosen = Vec::new();
        let mut chance = power;
        while let Some((enchantment, level)) = dice.pick(&possible) {
            chosen.push((enchantment, level));
            if dice.below(MORE_CHANCES) > chance {
                break;
            }
            chance /= 2;
            possible.retain(|(other, _)| {
                let mut rivals = enchantment_rivals(enchantment);
                *other != enchantment && !rivals.any(|(rival, _)| rival == *other)
            });
        }
        chosen
    }

    fn possible(&self, power: u32) -> Vec<(Enchantment, u8)> {
        let odds = self.odds.iter();
        odds.filter_map(|odds| Some((odds.enchantment, odds.level_at(power)?)))
            .collect()
    }
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let [.., a, b, c, d] = (mixed ^ (mixed >> 31)).to_le_bytes();
        u32::from_le_bytes([a, b, c, d])
    }

    fn below(&mut self, limit: u32) -> u32 {
        self.next().checked_rem(limit).unwrap_or(0)
    }

    fn pick(&mut self, possible: &[(Enchantment, u8)]) -> Option<(Enchantment, u8)> {
        let total = possible.iter().map(|(known, _)| weight(*known)).sum();
        let mut left = self.below(total);
        let mut possible = possible.iter();
        possible
            .find(|(known, _)| match left.checked_sub(weight(*known)) {
                Some(rest) => {
                    left = rest;
                    false
                }
                None => true,
            })
            .copied()
    }

    fn name(&mut self) -> String {
        let mut word = || {
            let index = usize::try_from(self.next()).unwrap_or(0) % WORDS.len();
            WORDS[index]
        };
        [(); WORDS_IN_NAME].map(|()| word()).join(" ")
    }
}

fn made_of(
    materials: &'static [(&str, u32)],
    pieces: &'static [&str],
) -> impl Iterator<Item = (String, u32)> {
    materials.iter().flat_map(move |(material, worth)| {
        let pieces = pieces.iter();
        pieces.map(move |piece| (format!("{material}_{piece}"), *worth))
    })
}

fn shelves_around(level: &Control<'_, Enchanting>, [x, y, z]: [i32; 3]) -> u32 {
    let terrain = level.terrain();
    let is = |[dx, dz]: [i32; 2], up: i32, name: &str| {
        terrain.name_at([x + dx, y + up, z + dz]) == Some(name)
    };
    let reach = -SHELF_DISTANCE..=SHELF_DISTANCE;
    let around = reach
        .clone()
        .flat_map(|dx| reach.clone().map(move |dz| [dx, dz]));
    let open = around.filter(|offset| {
        let is_apart = offset.iter().any(|side| side.abs() == SHELF_DISTANCE);
        let between = offset.map(|side| side.clamp(-1, 1));
        is_apart && [0, 1].into_iter().all(|up| is(between, up, AIR))
    });
    let shelves = open.flat_map(|offset| [(offset, 0), (offset, 1)]);
    let shelves = shelves.filter(|(offset, up)| is(*offset, *up, BOOKSHELF));
    (0..MOST_SHELVES).zip(shelves).map(|_| 1).sum()
}
