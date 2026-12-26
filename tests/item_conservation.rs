use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_gameplay::{anvils, crafting, enchanting, frames, furnaces};
use xo_nbt::NbtTag;
use xo_player::{
    Control, Experience, Module, Modules, PlayerId, PlayerProfile, PlayerRecord, Station,
    WINDOW_ARMOUR, WINDOW_INTERFACE, WINDOW_INVENTORY, WINDOW_OFFHAND,
};
use xo_protocol::{
    CONTAINER_ANVIL_INPUT, CONTAINER_ANVIL_MATERIAL, CONTAINER_ARMOUR, CONTAINER_BARREL,
    CONTAINER_COMBINED_HOTBAR_AND_INVENTORY, CONTAINER_CRAFTING_INPUT, CONTAINER_CURSOR,
    CONTAINER_ENCHANTING_INPUT, CONTAINER_ENCHANTING_MATERIAL, CONTAINER_FURNACE_FUEL,
    CONTAINER_FURNACE_INGREDIENT, CONTAINER_FURNACE_RESULT, CONTAINER_HOTBAR, CONTAINER_INVENTORY,
    CONTAINER_LEVEL_ENTITY, CONTAINER_OFFHAND, CONTAINER_SHULKER_BOX, GameMode, GamePacket,
    ItemInstance, ItemStack, Skin, SlotRef, StackAction, StackOutcome, StackRequest,
};
use xo_testing::{GROUND, TestServer, catalog};

const FLOOR: i32 = GROUND + 1;
const BLOCKS: [([i32; 3], &str); 9] = [
    ([3, FLOOR, 0], "chest"),
    ([3, FLOOR, 1], "chest"),
    ([3, FLOOR, 3], "barrel"),
    ([0, FLOOR, 3], "crafting_table"),
    ([1, FLOOR, 3], "enchanting_table"),
    ([-1, FLOOR, 3], "anvil"),
    ([-3, FLOOR, 0], "furnace"),
    ([-3, FLOOR, 1], BOX),
    ([-3, FLOOR, -2], "blast_furnace"),
];
const GIFTS: [(&str, u16); 12] = [
    ("oak_log", 64),
    ("oak_planks", 64),
    ("oak_planks", 30),
    ("stick", 17),
    ("raw_iron", 40),
    ("coal", 20),
    ("lapis_lazuli", 64),
    ("honey_bottle", 16),
    ("diamond_sword", 1),
    ("diamond_sword", 1),
    ("book", 9),
    ("iron_helmet", 1),
];
const WORTH: [(&str, &[(&str, u64)]); 16] = [
    ("oak_log", &[("wood", 8)]),
    ("oak_planks", &[("wood", 2)]),
    ("stick", &[("wood", 1)]),
    ("crafting_table", &[("wood", 8)]),
    ("chest", &[("wood", 16)]),
    ("raw_iron", &[("iron", 1)]),
    ("iron_ingot", &[("iron", 1)]),
    ("coal", &[("coal", 1)]),
    ("lapis_lazuli", &[("lapis", 1)]),
    ("honey_bottle", &[("honey", 1), ("glass", 1)]),
    ("honey_block", &[("honey", 4)]),
    ("glass_bottle", &[("glass", 1)]),
    ("diamond_sword", &[("sword", 1)]),
    ("book", &[("book", 1)]),
    ("enchanted_book", &[("book", 1)]),
    ("iron_helmet", &[("helmet", 1)]),
];
const SPENT_BY_WORK: [&str; 5] = ["lapis", "sword", "book", "helmet", "coal"];
const BOX: &str = "undyed_shulker_box";
const MARK: &str = "mine:mark";
const STEPS: u32 = 700;
const SEEDS: u64 = 10;

type Totals = BTreeMap<&'static str, u64>;

struct Purse {
    given: BTreeSet<PlayerId>,
    is_full: bool,
}

impl Module for Purse {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let owner = level.player(id).map(|player| {
            let xuid = player.profile().map(|profile| profile.xuid.clone());
            xuid.and_then(|xuid| xuid.parse().ok()).unwrap_or(id)
        });
        let is_new = owner.is_some_and(|owner| owner <= 3 && self.given.insert(owner));
        for (name, count) in GIFTS.iter().filter(|_| is_new) {
            let Some(mut stack) = level.item(name, *count) else {
                continue;
            };
            if *name == "diamond_sword" {
                let mark = [(MARK.to_owned(), NbtTag::Byte(1))];
                stack.nbt = Some(Arc::new(NbtTag::Compound(mark.into())));
                stack = stack.with_damage(700);
            }
            if let Some(mut player) = level.player(id) {
                player.give(stack);
            }
        }
        let more = if self.is_full && is_new { 23 } else { 0 };
        for _ in 0..more {
            let stick = level.item("stick", 64);
            if let Some((mut player, stick)) = level.player(id).zip(stick) {
                player.give(stick);
            }
        }
        if let Some(mut player) = level.player(id) {
            player.set_experience(Experience {
                level: 20_000,
                progress: 0.0,
            });
        }
    }
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % limit.max(1) as u64).unwrap()
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> Option<T> {
        from.get(self.below(from.len())).cloned()
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Place {
    Slot(u8),
    Armour(u8),
    Offhand,
    Interface(u8),
    Window(u8),
}

fn place_of(container: u8, slot: u8) -> Option<Place> {
    Some(match container {
        CONTAINER_HOTBAR | CONTAINER_INVENTORY | CONTAINER_COMBINED_HOTBAR_AND_INVENTORY => {
            Place::Slot(slot)
        }
        CONTAINER_ARMOUR => Place::Armour(slot),
        CONTAINER_OFFHAND => Place::Offhand,
        CONTAINER_CURSOR => Place::Interface(0),
        CONTAINER_CRAFTING_INPUT
        | CONTAINER_ENCHANTING_INPUT
        | CONTAINER_ENCHANTING_MATERIAL
        | CONTAINER_ANVIL_INPUT
        | CONTAINER_ANVIL_MATERIAL => Place::Interface(slot),
        CONTAINER_LEVEL_ENTITY
        | CONTAINER_BARREL
        | CONTAINER_SHULKER_BOX
        | CONTAINER_FURNACE_INGREDIENT
        | CONTAINER_FURNACE_FUEL
        | CONTAINER_FURNACE_RESULT
        | 45 => Place::Window(slot),
        _ => return None,
    })
}

#[derive(Default)]
struct Screen {
    slots: BTreeMap<Place, (u16, i32, i32)>,
    window: Option<u8>,
    size: u8,
    offers: Vec<u32>,
    accepted: bool,
}

impl Screen {
    fn show(&mut self, place: Place, item: &ItemInstance) {
        self.slots.insert(
            place,
            (item.stack.count, item.stack_id, item.stack.damage()),
        );
    }

    fn see(&mut self, packet: &GamePacket) {
        match packet {
            GamePacket::InventoryContent(content) => {
                for (slot, item) in (0..).zip(&content.items) {
                    if let Some(place) = self.place_in(content.window, slot) {
                        self.show(place, item);
                    }
                }
                if Some(content.window) == self.window.map(u32::from) {
                    self.size = u8::try_from(content.items.len()).unwrap();
                }
            }
            GamePacket::InventorySlot(slot) => {
                let number = u8::try_from(slot.slot).unwrap();
                if let Some(place) = self.place_in(slot.window, number) {
                    self.show(place, &slot.item);
                }
            }
            GamePacket::ContainerOpen(open) if open.window != 0 => {
                self.window = Some(open.window);
                self.size = 0;
            }
            GamePacket::ContainerClose(_) => self.window = None,
            GamePacket::PlayerEnchantOptions(options) => {
                self.offers = options.iter().map(|option| option.id).collect();
            }
            GamePacket::ItemStackResponse(responses) => {
                for response in responses {
                    let StackOutcome::Accepted(containers) = &response.outcome else {
                        continue;
                    };
                    self.accepted = true;
                    for container in containers {
                        for info in &container.slots {
                            let place = place_of(container.container, info.slot).unwrap();
                            let shown = (info.count.into(), info.stack_id, info.damage);
                            self.slots.insert(place, shown);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn place_in(&self, window: u32, slot: u8) -> Option<Place> {
        match window {
            WINDOW_INVENTORY => Some(Place::Slot(slot)),
            WINDOW_ARMOUR => Some(Place::Armour(slot)),
            WINDOW_OFFHAND => Some(Place::Offhand),
            WINDOW_INTERFACE => Some(Place::Interface(slot)),
            other if Some(other) == self.window.map(u32::from) => Some(Place::Window(slot)),
            _ => None,
        }
    }

    fn at(&self, reference: &SlotRef) -> (u16, i32, i32) {
        let place = place_of(reference.container, reference.slot);
        place
            .and_then(|place| self.slots.get(&place))
            .copied()
            .unwrap_or_default()
    }
}

struct Shop {
    server: TestServer,
    dice: Dice,
    players: Vec<(PlayerProfile, Option<PlayerId>)>,
    screens: BTreeMap<PlayerId, Screen>,
    names: BTreeMap<i32, String>,
    recipes: Vec<u32>,
    last_request: i32,
    has_worked: bool,
    is_ana_creative: bool,
    accepted: BTreeMap<&'static str, u32>,
}

fn modules() -> Modules {
    Modules::default()
        .with(crafting::module)
        .with(enchanting::module)
        .with(anvils::module)
        .with(furnaces::module)
        .with(frames::module)
}

fn slot(container: u8, slot: u8) -> SlotRef {
    SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id: 0,
    }
}

impl Shop {
    fn new(seed: u64) -> Self {
        let main = modules().with(move || Purse {
            given: BTreeSet::new(),
            is_full: seed % 2 == 1,
        });
        let mut server = TestServer::with_modules(GameMode::Survival, &main).unwrap();
        server
            .add_world_with("arena", GameMode::Survival, |level| {
                modules().install_in(level)
            })
            .unwrap();
        server.start();
        let items = server.level().items();
        let names = items.map(|(name, id)| (id, short(name).to_owned()));
        let names: BTreeMap<i32, String> = names.collect();
        let wanted = [
            "oak_planks",
            "stick",
            "crafting_table",
            "chest",
            "honey_block",
            "honey_bottle",
        ];
        let recipes = server.level().recipes().iter().filter(|(_, recipe)| {
            let made = recipe.results.first();
            let made = made.and_then(|made| names.get(&made.network_id));
            recipe.station == Station::CraftingTable
                && made.is_some_and(|made| wanted.contains(&made.as_str()))
        });
        let recipes = recipes.map(|(id, _)| id).collect();
        let profile = |(number, name): (u8, &str)| PlayerProfile {
            name: name.to_owned(),
            uuid: [number; 16],
            xuid: number.to_string(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        };
        let players = [(1, "Ana"), (2, "Ben"), (3, "Eva")];
        let players = players.map(|player| (profile(player), None));
        let mut shop = Self {
            server,
            dice: Dice(seed),
            players: players.into(),
            screens: BTreeMap::new(),
            names,
            recipes,
            last_request: 1,
            has_worked: false,
            is_ana_creative: false,
            accepted: BTreeMap::new(),
        };
        for player in 0..shop.players.len() {
            shop.join(player);
        }
        shop.build();
        shop.server.join("Sol");
        shop.server.console("gamemode spectator Sol");
        shop.server.console("world tp arena Sol");
        shop.settle(12);
        shop
    }

    fn join(&mut self, player: usize) {
        let account = self.players[player].0.account();
        if let Some(record) = self.server.stored(&account).cloned() {
            let catalog = catalog().unwrap();
            let bytes = record.to_disk(catalog).unwrap();
            let read = PlayerRecord::from_disk(&bytes, catalog).unwrap();
            assert_eq!(read, record);
            self.server.store(account, read);
        }
        let id = self.server.join_as(self.players[player].0.clone());
        self.players[player].1 = Some(id);
        self.screens.insert(id, Screen::default());
        self.watch();
    }

    fn build(&mut self) {
        for (position, name) in BLOCKS {
            if self.server.block_at(position) == Some("minecraft:air") {
                let [x, y, z] = position;
                let line = format!("fill {x} {y} {z} {x} {y} {z} {name}");
                self.server.console(&line);
            }
        }
        self.watch();
    }

    fn watch(&mut self) {
        for (id, screen) in &mut self.screens {
            for packet in self.server.packets(*id) {
                screen.see(&packet);
            }
        }
    }

    fn settle(&mut self, ticks: u32) {
        self.server.ticks(ticks);
        self.watch();
    }

    fn reachable(&self, id: PlayerId) -> Vec<SlotRef> {
        let mut known: Vec<SlotRef> = (0..9).map(|n| slot(CONTAINER_HOTBAR, n)).collect();
        known.extend((9..36).map(|n| slot(CONTAINER_INVENTORY, n)));
        known.extend([slot(CONTAINER_CURSOR, 0), slot(CONTAINER_CURSOR, 0)]);
        known.extend([slot(CONTAINER_OFFHAND, 1), slot(CONTAINER_ARMOUR, 0)]);
        let session = self.server.player(id);
        let station = session.and_then(|session| session.open_station());
        for cell in 0..9 {
            known.extend(station.and_then(|station| station.grid_slot(cell, 0)));
        }
        let size = self.screens[&id].size;
        let opened = self.screens[&id].window.is_some();
        match station {
            Some(Station::Furnace | Station::BlastFurnace) => {
                let input = match station {
                    Some(Station::Furnace) => CONTAINER_FURNACE_INGREDIENT,
                    _ => 45,
                };
                known.extend([
                    slot(input, 0),
                    slot(CONTAINER_FURNACE_FUEL, 1),
                    slot(CONTAINER_FURNACE_RESULT, 2),
                ]);
            }
            None if opened => known.extend((0..size).map(|n| slot(CONTAINER_LEVEL_ENTITY, n))),
            _ => {}
        }
        known
    }

    fn reference(&mut self, id: PlayerId, request: i32, wants_items: bool) -> SlotRef {
        if self.dice.chance(3) {
            let container = u8::try_from(self.dice.below(64)).unwrap();
            let number = u8::try_from(self.dice.below(60)).unwrap();
            return SlotRef {
                stack_id: i32::try_from(self.dice.below(90)).unwrap(),
                ..slot(container, number)
            };
        }
        let known = self.reachable(id);
        let screen = &self.screens[&id];
        let filled = known
            .iter()
            .filter(|known| screen.at(known).0 > 0)
            .copied()
            .collect::<Vec<SlotRef>>();
        let chosen = if wants_items {
            self.dice.pick(&filled)
        } else {
            self.dice.pick(&known)
        };
        let chosen = chosen.unwrap_or(slot(CONTAINER_CURSOR, 0));
        let (_, stack_id, _) = self.screens[&id].at(&chosen);
        let stack_id = match self.dice.below(40) {
            0 => 0,
            1 => stack_id + 1,
            2 => -1,
            3 | 4 => request,
            5 => request + 2,
            _ => stack_id,
        };
        SlotRef { stack_id, ..chosen }
    }

    fn count(&mut self, held: u16) -> u8 {
        let held = u8::try_from(held).unwrap_or(u8::MAX);
        match self.dice.below(14) {
            0 => 0,
            1 => u8::MAX,
            2 => held.saturating_add(1),
            3..=5 => 1,
            6..=8 => held / 2,
            _ => held,
        }
    }

    fn moves(&mut self, id: PlayerId, request: i32) -> Vec<StackAction> {
        let many = 1 + self.dice.below(2) * self.dice.below(4);
        let mut actions = Vec::new();
        for _ in 0..many {
            let mut source = self.reference(id, request, true);
            if self.dice.chance(3) {
                source = TestServer::created_slot();
            }
            let destination = self.reference(id, request, false);
            let count = self.screens[&id].at(&source).0;
            let count = self.count(count);
            actions.push(match self.dice.below(12) {
                0..=3 => StackAction::Take {
                    count,
                    source,
                    destination,
                },
                4..=7 => StackAction::Place {
                    count,
                    source,
                    destination,
                },
                8 | 9 => StackAction::Swap {
                    source,
                    destination,
                },
                10 => StackAction::Drop { count, source },
                _ => match self.dice.below(6) {
                    0 => StackAction::Destroy { count, source },
                    1 => StackAction::Consume { count, source },
                    2 => StackAction::Create { results_slot: 0 },
                    3 => StackAction::CraftCreative {
                        creative_id: 7,
                        crafts: 1,
                    },
                    4 => StackAction::CraftResultsDeprecated,
                    _ => StackAction::Unsupported(9),
                },
            });
        }
        actions
    }

    fn named(&self, id: PlayerId, reference: &SlotRef) -> Option<&str> {
        let inventory = self.server.player(id)?.inventory();
        let stack = inventory.slot(reference.slot.into())?;
        Some(self.names.get(&stack.network_id)?.as_str())
    }

    fn slots_with(&self, id: PlayerId, wanted: &str) -> Vec<SlotRef> {
        let slots = (0..36).map(|n| slot(CONTAINER_COMBINED_HOTBAR_AND_INVENTORY, n));
        let screen = &self.screens[&id];
        let slots = slots.map(|known| SlotRef {
            stack_id: screen.at(&known).1,
            ..known
        });
        slots
            .filter(|known| self.named(id, known) == Some(wanted))
            .collect()
    }

    fn lay(&mut self, id: PlayerId, cell: u8, name: &str, most: u8) -> bool {
        let Some(source) = self.dice.pick(&self.slots_with(id, name)) else {
            return false;
        };
        let session = self.server.player(id);
        let station = session.and_then(|session| session.open_station());
        let Some(to) = station.and_then(|station| station.grid_slot(cell, 0)) else {
            return false;
        };
        let (held, stack_id, _) = self.screens[&id].at(&to);
        let count = self.screens[&id].at(&source).0.min(most.into());
        if held > 0 {
            return false;
        }
        let place = StackAction::Place {
            count: u8::try_from(count).unwrap(),
            source,
            destination: SlotRef { stack_id, ..to },
        };
        self.request(id, "lay", vec![place])
    }

    fn deliver(&mut self, id: PlayerId, mut left: u16, actions: &mut Vec<StackAction>) {
        while left > 0 {
            let count = left.min(64);
            let source = TestServer::created_slot();
            let count = u8::try_from(count).unwrap();
            let screen = &self.screens[&id];
            let free = (0..36).map(|n| slot(CONTAINER_INVENTORY, n));
            let free: Vec<SlotRef> = free.filter(|to| screen.at(to).0 == 0).collect();
            let destination = self.dice.pick(&free);
            actions.push(match destination {
                Some(destination) if !self.dice.chance(10) => StackAction::Take {
                    count,
                    source,
                    destination,
                },
                _ => StackAction::Drop { count, source },
            });
            left -= u16::from(count);
        }
    }

    fn craft(&mut self, id: PlayerId) {
        let Some(recipe_id) = self.dice.pick(&self.recipes) else {
            return;
        };
        let Some(recipe) = self.server.level().recipes().get(recipe_id).cloned() else {
            return;
        };
        let is_auto = self.dice.chance(40);
        let times = u8::try_from(self.dice.below(6)).unwrap();
        let made = self.names[&recipe.results[0].network_id].clone();
        let needed: &[(&str, &[u8])] = match made.as_str() {
            "oak_planks" => &[("oak_log", &[0])],
            "stick" => &[("oak_planks", &[0, 3])],
            "crafting_table" => &[("oak_planks", &[0, 1, 3, 4])],
            "chest" => &[("oak_planks", &[0, 1, 2, 3, 5, 6, 7, 8])],
            "honey_block" => &[("honey_bottle", &[0, 1, 3, 4])],
            _ => &[("honey_block", &[0]), ("glass_bottle", &[1, 2, 3, 4])],
        };
        let session = self.server.player(id);
        let station = session.and_then(|session| session.open_station());
        let mut consumed = Vec::new();
        if is_auto {
            for (name, cells) in needed {
                let mut left = u16::try_from(cells.len()).unwrap() * u16::from(times);
                for source in self.slots_with(id, name) {
                    let taken = self.screens[&id].at(&source).0.min(left);
                    left -= taken;
                    let count = u8::try_from(taken).unwrap();
                    if count > 0 {
                        consumed.push(StackAction::Consume { count, source });
                    }
                }
            }
        } else {
            for (name, cells) in needed {
                for cell in *cells {
                    let cell = match station {
                        Some(Station::Inventory) if *cell >= 3 => cell - 1,
                        _ => *cell,
                    };
                    self.lay(id, cell, name, times.saturating_add(1));
                }
            }
            for cell in 0..9 {
                let known = station.and_then(|station| station.grid_slot(cell, 0));
                let Some(known) = known else {
                    continue;
                };
                let (held, stack_id, _) = self.screens[&id].at(&known);
                if held > 0 {
                    let source = SlotRef { stack_id, ..known };
                    let count = times;
                    consumed.push(StackAction::Consume { count, source });
                }
            }
        }
        if self.dice.chance(12) && !consumed.is_empty() {
            let index = self.dice.below(consumed.len());
            if self.dice.chance(50) {
                consumed.remove(index);
            } else {
                consumed.push(consumed[index].clone());
            }
        }
        let start = match is_auto {
            true => StackAction::CraftRecipeAuto { recipe_id, times },
            false => StackAction::CraftRecipe { recipe_id, times },
        };
        let mut actions = vec![start.clone()];
        actions.extend(consumed);
        for (results_slot, result) in (0..).zip(&recipe.results) {
            if recipe.results.len() > 1 {
                actions.push(StackAction::Create { results_slot });
            }
            let extra = u16::from(self.dice.chance(5));
            let made = result.count * u16::from(times) + extra;
            self.deliver(id, made, &mut actions);
        }
        if self.dice.chance(6) {
            actions.push(start);
        }
        self.request(id, if is_auto { "auto" } else { "craft" }, actions);
    }

    fn enchant(&mut self, id: PlayerId) {
        let name = self.dice.pick(&["diamond_sword", "book", "iron_helmet"]);
        self.lay(id, 0, name.unwrap_or("book"), 1);
        self.lay(id, 1, "lapis_lazuli", 5);
        self.settle(1);
        let offers = self.screens[&id].offers.clone();
        let Some(recipe_id) = self.dice.pick(&offers) else {
            return;
        };
        let mut actions = vec![StackAction::CraftRecipe {
            recipe_id,
            times: 1,
        }];
        self.deliver(id, 1, &mut actions);
        self.has_worked |= self.request(id, "enchant", actions);
    }

    fn combine(&mut self, id: PlayerId) {
        self.lay(id, 0, "diamond_sword", 1);
        let material = self.dice.pick(&["diamond_sword", "enchanted_book"]);
        self.lay(id, 1, material.unwrap_or("book"), 1);
        let name = self
            .dice
            .pick(&[None, Some("Edge"), Some(""), Some("Other")]);
        let name = name.flatten().map(str::to_owned);
        let mut actions = vec![StackAction::CraftRecipeOptional { recipe_id: 0, name }];
        self.deliver(id, 1, &mut actions);
        self.has_worked |= self.request(id, "combine", actions);
    }

    fn request(&mut self, id: PlayerId, kind: &'static str, actions: Vec<StackAction>) -> bool {
        self.last_request -= 2;
        let request = StackRequest {
            id: self.last_request,
            actions,
        };
        if let Some(screen) = self.screens.get_mut(&id) {
            screen.accepted = false;
        }
        let mut requests = vec![request];
        if self.dice.chance(4) {
            requests.push(requests[0].clone());
        }
        self.server.send(id, GamePacket::ItemStackRequest(requests));
        self.watch();
        let is_accepted = self.screens[&id].accepted;
        *self.accepted.entry(kind).or_default() += u32::from(is_accepted);
        is_accepted
    }

    fn step(&mut self) {
        let player = self.dice.below(self.players.len());
        let Some(id) = self.players[player].1 else {
            return self.join(player);
        };
        let name = self.players[player].0.name.clone();
        let session = self.server.player(id);
        let station = session.and_then(|session| session.open_station());
        let may_go = player > 0;
        let choice = self.dice.below(100);
        match choice {
            0..=3 => self.server.open_inventory(id),
            4..=13 => {
                let blocks = &BLOCKS[..if self.dice.chance(40) { 2 } else { 9 }];
                let block = self.dice.pick(blocks);
                self.server.click_block(id, block.unwrap().0);
            }
            14..=17 => self.server.close_window(id),
            18 | 19 => self.server.drop_held(id),
            20 => {
                let hotbar = u8::try_from(self.dice.below(9)).unwrap();
                self.server.select(id, hotbar);
            }
            21..=24 => {
                let ticks = u32::try_from(self.dice.below(45)).unwrap();
                self.settle(ticks);
            }
            25 => {
                let (position, _) = self.dice.pick(&BLOCKS).unwrap();
                let is_creative = self.is_ana_creative && player == 0;
                let usual = if is_creative { "creative" } else { "survival" };
                self.server.console(&format!("gamemode creative {name}"));
                self.server.break_block(id, position);
                self.server.console(&format!("gamemode {usual} {name}"));
            }
            26 => self.build(),
            27 if self.dice.chance(50) => {
                self.server.console(&format!("kill {name}"));
                self.server.respawn(id);
            }
            28 => {
                self.server.console(&format!("tp {name} -12 64 -12"));
                self.settle(3);
                self.server.console(&format!("tp {name} 0 64 0"));
            }
            29 if may_go && self.dice.chance(50) => {
                self.server.leave(id);
                self.players[player].1 = None;
                self.screens.remove(&id);
            }
            30 if may_go && self.dice.chance(50) => {
                let is_away = self.server.whereabouts(id) == Some("arena");
                let world = if is_away { "main" } else { "arena" };
                self.server.console(&format!("world tp {world} {name}"));
                self.settle(3);
            }
            31..=60 => match station {
                Some(Station::Inventory | Station::CraftingTable) => self.craft(id),
                Some(Station::EnchantingTable) => self.enchant(id),
                Some(Station::Anvil) => self.combine(id),
                _ => {
                    let actions = self.moves(id, self.last_request - 2);
                    self.request(id, "move", actions);
                }
            },
            _ => {
                let actions = self.moves(id, self.last_request - 2);
                self.request(id, "move", actions);
            }
        }
        self.watch();
    }

    fn check_stacks(&self) {
        let level = self.server.level();
        let is_possible = |stack: &ItemStack| {
            let most = catalog().unwrap().stack_sizes.max(stack.network_id);
            stack.network_id != 0 && (1..=most.into()).contains(&stack.count)
        };
        for session in self.screens.keys().filter_map(|id| self.server.player(*id)) {
            let items = session.inventory().items();
            let stacks = items.slots.into_iter().chain([items.offhand, items.cursor]);
            for stack in stacks.chain(items.grid).flatten() {
                assert!(is_possible(&stack), "{stack:?}");
            }
        }
        for (_, item) in level.dropped_items().iter() {
            assert!(is_possible(item.stack()), "{:?}", item.stack());
        }
    }

    fn worth(&self, totals: &mut Totals, stack: &ItemStack) {
        let name = &self.names[&stack.network_id];
        if name == BOX {
            assert_eq!(stack.count, 1);
            return stack.nbt.iter().for_each(|data| add_stored(totals, data));
        }
        add_worth(totals, name, stack.count.into());
        if name == "diamond_sword" {
            let is_marked = stack
                .nbt
                .as_ref()
                .is_some_and(|nbt| nbt.get(MARK).is_some());
            assert!(is_marked, "a sword lost its unknown tag: {stack:?}");
        }
        let most = match name.as_str() {
            "diamond_sword" | "iron_helmet" | "enchanted_book" => 1,
            "honey_bottle" => 16,
            _ => 64,
        };
        assert!((1..=most).contains(&stack.count), "{stack:?}");
    }

    fn totals(&self) -> Totals {
        let mut totals = Totals::new();
        for (profile, id) in &self.players {
            let items = match id {
                Some(id) => self
                    .server
                    .player(*id)
                    .map(|session| session.inventory().items()),
                None => self
                    .server
                    .stored(&profile.account())
                    .map(|record| record.items.clone()),
            };
            let items = items.unwrap();
            let stacks = items.slots.into_iter().chain(items.armour);
            let stacks = stacks.chain([items.offhand, items.cursor]);
            for stack in stacks.chain(items.grid).flatten() {
                self.worth(&mut totals, &stack);
            }
        }
        let arena = self.server.world("arena").unwrap();
        for level in [self.server.level(), arena] {
            for (_, item) in level.dropped_items().iter() {
                self.worth(&mut totals, item.stack());
            }
        }
        for (position, _) in BLOCKS {
            let data = self.server.level().world().block_data(position);
            data.into_iter()
                .for_each(|data| add_stored(&mut totals, data));
        }
        totals
    }

    fn check_screens(&self) {
        for (id, screen) in &self.screens {
            let Some(session) = self.server.player(*id) else {
                continue;
            };
            let inventory = session.inventory();
            let mut real: Vec<(Place, ItemInstance)> = Vec::new();
            real.extend((0..).map(Place::Slot).zip(inventory.instances()));
            real.extend((0..).map(Place::Armour).zip(inventory.armour()));
            real.push((Place::Offhand, inventory.offhand()));
            real.push((Place::Interface(0), inventory.cursor_instance()));
            if let Some(station) = session.open_station() {
                let cells = (0..).zip(inventory.grid());
                real.extend(cells.filter_map(|(cell, item)| {
                    let reference = station.grid_slot(cell, 0)?;
                    Some((Place::Interface(reference.slot), item))
                }));
            }
            let mut ids = BTreeSet::new();
            for (place, item) in real {
                let shown = screen.slots.get(&place).copied().unwrap_or_default();
                let truth = (item.stack.count, item.stack_id, item.stack.damage());
                assert_eq!(shown, truth, "{place:?}");
                assert!(item.stack_id == 0 || ids.insert(item.stack_id), "{place:?}");
            }
            let open = session.open_container().filter(|_| screen.window.is_some());
            let level = self.server.level();
            let is_here = self.server.whereabouts(*id) == Some("main");
            let chest = open.filter(|_| is_here);
            let Some(items) = chest.and_then(|open| level.chest_items(open)) else {
                continue;
            };
            for (number, item) in (0..).zip(items) {
                let shown = screen.slots.get(&Place::Window(number)).copied();
                let count = item.map_or(0, |item| item.count);
                assert_eq!(shown.unwrap_or_default().0, count, "window slot {number}");
            }
        }
    }
}

fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn add_stored(totals: &mut Totals, data: &NbtTag) {
    let items = data.get("Items").and_then(NbtTag::as_list);
    let mut seen = BTreeSet::new();
    for item in items.into_iter().flatten() {
        let count = item.get("Count").and_then(NbtTag::as_i8).unwrap();
        let name = short(item.get("Name").and_then(NbtTag::as_str).unwrap());
        assert!(seen.insert(item.get("Slot").and_then(NbtTag::as_i8)));
        if name == BOX {
            item.get("tag")
                .into_iter()
                .for_each(|tag| add_stored(totals, tag));
        } else {
            add_worth(totals, name, u64::try_from(count).unwrap());
        }
    }
}

fn add_worth(totals: &mut Totals, name: &str, count: u64) {
    let known = WORTH.iter().find(|(known, _)| *known == name);
    let (_, parts) = known.unwrap_or_else(|| unreachable!("nobody was given {name}"));
    for (part, worth) in *parts {
        *totals.entry(part).or_default() += worth * count;
    }
}

#[test]
fn no_sequence_of_requests_makes_or_loses_items() {
    let mut accepted: BTreeMap<&str, u32> = BTreeMap::new();
    for seed in 0..SEEDS {
        let mut shop = Shop::new(seed);
        let mut before = shop.totals();
        for step in 0..STEPS {
            shop.has_worked = false;
            shop.step();
            if step % 3 == 0 {
                shop.settle(1);
                shop.check_screens();
            }
            if shop.players.iter().any(|(_, id)| id.is_none()) {
                shop.server.save();
            }
            let after = shop.totals();
            for (part, had) in &before {
                let has = after.get(part).copied().unwrap_or(0);
                let may_shrink =
                    *part == "coal" || (shop.has_worked && SPENT_BY_WORK.contains(part));
                assert!(
                    has == *had || (may_shrink && has < *had),
                    "seed {seed}, step {step}: {part} went from {had} to {has}"
                );
            }
            before = after;
        }
        for (kind, count) in shop.accepted {
            *accepted.entry(kind).or_default() += count;
        }
    }
    for kind in ["move", "lay", "craft", "auto", "enchant", "combine"] {
        let count = accepted.get(kind).copied().unwrap_or(0);
        assert!(count > 5, "only {count} of {kind} were accepted");
    }
}

#[test]
fn a_creative_player_among_others_never_makes_impossible_stacks() {
    for seed in 100..100 + SEEDS / 2 {
        let mut shop = Shop::new(seed);
        shop.is_ana_creative = true;
        shop.server.console("gamemode creative Ana");
        for step in 0..STEPS {
            if shop.dice.chance(20) {
                let id = shop.players[0].1.unwrap();
                let creative_id = u32::try_from(1 + shop.dice.below(1_600)).unwrap();
                let source = TestServer::created_slot();
                let count = u8::try_from(shop.dice.below(70)).unwrap();
                let to = shop.reference(id, shop.last_request - 2, false);
                let from = shop.reference(id, shop.last_request - 2, true);
                let held = shop.screens[&id].at(&from).0;
                let actions = vec![
                    StackAction::CraftCreative {
                        creative_id,
                        crafts: 1,
                    },
                    StackAction::Take {
                        count,
                        source,
                        destination: to,
                    },
                ];
                shop.request(id, "create", actions);
                let count = shop.count(held);
                let destroy = StackAction::Destroy {
                    count,
                    source: from,
                };
                shop.request(id, "destroy", vec![destroy]);
            }
            shop.step();
            if step % 3 == 0 {
                shop.settle(1);
                shop.check_screens();
            }
            shop.check_stacks();
        }
        assert!(shop.accepted["create"] > 10);
        assert!(shop.accepted["destroy"] > 10);
    }
}
