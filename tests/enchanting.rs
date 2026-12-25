use xo_gameplay::enchanting;
use xo_player::{
    Control, Experience, Module, Modules, PlayerId, enchantment_fits, enchantment_rivals,
    highest_enchantment_level,
};
use xo_protocol::{
    CONTAINER_TYPE_ENCHANTING_TABLE, EnchantOption, Enchantment, GameMode, GamePacket, ItemStack,
    SlotRef, StackAction,
};
use xo_testing::{GROUND, SPAWN, TestServer};

const TABLE: [i32; 3] = [3, GROUND + 1, 0];
const ITEM: u8 = 0;
const LAPIS: u8 = 1;
const TAKEN: u8 = 30;

struct Learned(u16);

impl Module for Learned {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let experience = Experience {
            level: self.0,
            progress: 0.5,
        };
        if let Some(mut player) = level.player(id) {
            player.set_experience(experience);
        }
    }
}

fn server(mode: GameMode, levels: u16) -> (TestServer, PlayerId) {
    let modules = Modules::default()
        .with(enchanting::module)
        .with(move || Learned(levels));
    let mut server = TestServer::with_modules(mode, &modules).unwrap();
    server.start();
    let id = server.join("Ana");
    server.tick();
    (server, id)
}

fn build(server: &mut TestServer, has_shelves: bool) {
    let [x, y, z] = TABLE;
    let floor = y + 1;
    if has_shelves {
        let (west, east, north, south) = (x - 2, x + 2, z - 2, z + 2);
        server.console(&format!(
            "fill {west} {y} {north} {east} {floor} {south} bookshelf"
        ));
        let (west, east, north, south) = (x - 1, x + 1, z - 1, z + 1);
        server.console(&format!(
            "fill {west} {y} {north} {east} {floor} {south} air"
        ));
    }
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} enchanting_table"));
}

fn open(server: &mut TestServer, id: PlayerId) -> bool {
    server.packets(id);
    server.click_block(id, TABLE);
    let sent = server.packets(id);
    sent.iter().any(|packet| {
        matches!(packet, GamePacket::ContainerOpen(open)
            if open.container_type == CONTAINER_TYPE_ENCHANTING_TABLE && open.position == TABLE)
    })
}

fn at_the_table(mode: GameMode, levels: u16, has_shelves: bool) -> (TestServer, PlayerId) {
    let (mut server, id) = server(mode, levels);
    build(&mut server, has_shelves);
    assert!(open(&mut server, id));
    (server, id)
}

fn options(server: &mut TestServer, id: PlayerId) -> Option<Vec<EnchantOption>> {
    server.tick();
    let sent = server.packets(id).into_iter().rev();
    let mut shown = sent.filter_map(|packet| match packet {
        GamePacket::PlayerEnchantOptions(options) => Some(options),
        _ => None,
    });
    shown.next()
}

fn offered(server: &mut TestServer, id: PlayerId, item: &str) -> Vec<EnchantOption> {
    server.packets(id);
    assert!(server.lay(id, ITEM, item, 1));
    options(server, id).unwrap()
}

fn request(server: &TestServer, id: PlayerId, recipe_id: u32, to: SlotRef) -> Vec<StackAction> {
    vec![
        StackAction::CraftRecipe {
            recipe_id,
            times: 1,
        },
        StackAction::CraftResultsDeprecated,
        StackAction::Consume {
            count: 1,
            source: server.grid_slot(id, ITEM),
        },
        StackAction::Place {
            count: 1,
            source: TestServer::created_slot(),
            destination: to,
        },
    ]
}

fn choose(server: &mut TestServer, id: PlayerId, recipe_id: u32) -> bool {
    let to = server.inventory_slot(id, TAKEN);
    let actions = request(server, id, recipe_id, to);
    server.move_items(id, actions)
}

fn level(server: &TestServer, id: PlayerId) -> u16 {
    server.player(id).unwrap().experience().level
}

fn stacks(server: &TestServer, id: PlayerId) -> Vec<ItemStack> {
    let items = server.player(id).unwrap().inventory().items();
    let slots = items.slots.into_iter().chain([items.offhand, items.cursor]);
    slots.chain(items.grid).flatten().collect()
}

fn total(server: &TestServer, id: PlayerId, name: &str) -> u16 {
    let wanted = server.level().item(name, 1).unwrap().network_id;
    let stacks = stacks(server, id).into_iter();
    let same = stacks.filter(|stack| stack.network_id == wanted);
    same.map(|stack| stack.count).sum()
}

fn taken(server: &TestServer, id: PlayerId) -> ItemStack {
    let inventory = server.player(id).unwrap().inventory();
    inventory.slot(TAKEN.into()).unwrap().clone()
}

#[test]
fn an_offer_costs_levels_and_lapis_and_enchants() {
    for choice in 0..3_u8 {
        let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
        let options = offered(&mut server, id, "diamond_sword");
        assert_eq!(options.len(), 3);
        assert!(server.lay(id, LAPIS, "lapis_lazuli", 10));
        let option = &options[usize::from(choice)];
        assert!(choose(&mut server, id, option.id));
        let price = choice + 1;
        assert_eq!(level(&server, id), 40 - u16::from(price));
        assert_eq!(server.player(id).unwrap().experience().progress, 0.5);
        assert_eq!(total(&server, id, "lapis_lazuli"), 10 - u16::from(price));
        assert_eq!(total(&server, id, "diamond_sword"), 1);
        let mut expected = option.enchantments.clone();
        expected.sort_by_key(|(enchantment, _)| enchantment.id());
        assert_eq!(taken(&server, id).enchantments(), expected);
    }
}

#[test]
fn the_result_can_go_back_to_its_own_slot() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, false);
    let options = offered(&mut server, id, "iron_pickaxe");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 1));
    let number = -101;
    let to = SlotRef {
        stack_id: number,
        ..server.grid_slot(id, ITEM)
    };
    let actions = request(&server, id, options[0].id, to);
    let sent = xo_protocol::StackRequest {
        id: number,
        actions,
    };
    assert!(server.send_request(id, sent));
    let [item, lapis, ..] = server.player(id).unwrap().inventory().grid();
    assert!(!item.stack.enchantments().is_empty());
    assert_eq!(lapis.stack.count, 0);
    assert_eq!(self::options(&mut server, id), Some(Vec::new()));
    assert!(!choose(&mut server, id, options[0].id));
    assert_eq!(level(&server, id), 39);
}

#[test]
fn lapis_is_spent_item_by_item_as_the_client_does() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
    let options = offered(&mut server, id, "diamond_sword");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 10));
    let number = -107;
    let to = server.inventory_slot(id, TAKEN);
    let mut actions = request(&server, id, options[2].id, to);
    let place = actions.pop().unwrap();
    let known = server.grid_slot(id, LAPIS);
    let again = SlotRef {
        stack_id: number,
        ..known
    };
    actions.extend([known, again, again].map(|source| StackAction::Consume { count: 1, source }));
    actions.push(place);
    let sent = xo_protocol::StackRequest {
        id: number,
        actions,
    };
    assert!(server.send_request(id, sent));
    assert_eq!(total(&server, id, "lapis_lazuli"), 7);
    assert_eq!(level(&server, id), 37);
}

#[test]
fn spending_from_the_slots_of_no_chest_is_refused() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, false);
    let options = offered(&mut server, id, "diamond_sword");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 5));
    for (container, slot) in [(7, 0), (7, 200), (58, 255), (30, 27)] {
        let to = server.inventory_slot(id, TAKEN);
        let mut actions = request(&server, id, options[0].id, to);
        let source = SlotRef {
            container,
            dynamic_id: None,
            slot,
            stack_id: 0,
        };
        actions.insert(2, StackAction::Consume { count: 1, source });
        assert!(!server.move_items(id, actions), "{container} {slot}");
    }
    assert_eq!(total(&server, id, "lapis_lazuli"), 5);
    assert_eq!(level(&server, id), 40);
}

#[test]
fn only_what_was_offered_can_be_chosen() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
    let old = offered(&mut server, id, "diamond_sword");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 64));
    for forged in [0, 1, 2, old[0].id - 1, old[2].id + 1, u32::MAX] {
        assert!(!choose(&mut server, id, forged), "{forged}");
    }
    let take = StackAction::Take {
        count: 1,
        source: server.grid_slot(id, ITEM),
        destination: server.inventory_slot(id, 20),
    };
    assert!(server.move_items(id, vec![take]));
    assert!(server.lay(id, ITEM, "bow", 1));
    assert!(!choose(&mut server, id, old[0].id));
    let new = options(&mut server, id).unwrap();
    assert!(new.iter().all(|new| old.iter().all(|old| old.id != new.id)));
    assert!(!choose(&mut server, id, old[0].id));
    assert_eq!(level(&server, id), 40);
    assert_eq!(total(&server, id, "lapis_lazuli"), 64);
    assert!(choose(&mut server, id, new[0].id));
    assert!(!choose(&mut server, id, new[0].id));
    assert_eq!(level(&server, id), 39);
}

#[test]
fn the_item_cannot_be_changed_in_the_same_request() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
    let options = offered(&mut server, id, "diamond_sword");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 64));
    assert!(server.hold(id, "bow", 1));
    let held = server.player(id).unwrap().inventory().held_slot();
    let mut actions = vec![StackAction::Swap {
        source: server.inventory_slot(id, held),
        destination: server.grid_slot(id, ITEM),
    }];
    let to = server.inventory_slot(id, TAKEN);
    actions.extend(request(&server, id, options[0].id, to));
    assert!(!server.move_items(id, actions));
    assert_eq!(level(&server, id), 40);
    assert_eq!(total(&server, id, "bow"), 1);
    assert_eq!(total(&server, id, "diamond_sword"), 1);
}

#[test]
fn levels_and_lapis_must_be_enough() {
    let (mut server, id) = at_the_table(GameMode::Survival, 5, true);
    let options = offered(&mut server, id, "diamond_sword");
    assert!(options[2].levels >= 30);
    assert!(!choose(&mut server, id, options[0].id));
    assert!(server.lay(id, LAPIS, "dirt", 64));
    assert!(!choose(&mut server, id, options[0].id));
    let swap = StackAction::Take {
        count: 64,
        source: server.grid_slot(id, LAPIS),
        destination: server.inventory_slot(id, 25),
    };
    assert!(server.move_items(id, vec![swap]));
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 2));
    assert!(!choose(&mut server, id, options[2].id));
    assert_eq!(level(&server, id), 5);
    assert_eq!(total(&server, id, "lapis_lazuli"), 2);
    assert!(
        stacks(&server, id)
            .iter()
            .all(|stack| stack.enchantments().is_empty())
    );

    let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
    let options = offered(&mut server, id, "diamond_sword");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 2));
    assert!(!choose(&mut server, id, options[2].id));
    assert!(choose(&mut server, id, options[1].id));
}

#[test]
fn a_result_left_behind_costs_nothing() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, false);
    let options = offered(&mut server, id, "diamond_sword");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 5));
    let to = server.inventory_slot(id, TAKEN);
    let mut actions = request(&server, id, options[0].id, to);
    let place = actions.pop().unwrap();
    assert!(!server.move_items(id, actions.clone()));
    actions.push(place.clone());
    actions.push(place);
    assert!(!server.move_items(id, actions.clone()));
    actions.extend(actions.clone());
    assert!(!server.move_items(id, actions));
    assert_eq!(level(&server, id), 40);
    assert_eq!(total(&server, id, "lapis_lazuli"), 5);
    assert_eq!(total(&server, id, "diamond_sword"), 1);
}

#[test]
fn the_slots_of_other_windows_are_refused() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, false);
    assert!(server.hold(id, "diamond_sword", 1));
    let held = server.player(id).unwrap().inventory().held_slot();
    let source = server.inventory_slot(id, held);
    for (container, slot) in [
        (0, 1),
        (1, 2),
        (13, 28),
        (13, 32),
        (22, 15),
        (23, 14),
        (22, 0),
    ] {
        let destination = SlotRef {
            container,
            dynamic_id: None,
            slot,
            stack_id: 0,
        };
        let place = StackAction::Place {
            count: 1,
            source,
            destination,
        };
        assert!(!server.move_items(id, vec![place]), "{container} {slot}");
    }
}

#[test]
fn walking_away_or_closing_returns_the_items() {
    let ways: [fn(&mut TestServer, PlayerId); 3] = [
        |server, _| {
            server.console("tp Ana 40 80 40");
        },
        |server, id| server.close_window(id),
        |server, _| {
            let [x, y, z] = TABLE;
            server.console(&format!("fill {x} {y} {z} {x} {y} {z} air"));
        },
    ];
    for leave in ways {
        let (mut server, id) = at_the_table(GameMode::Survival, 40, false);
        let options = offered(&mut server, id, "diamond_sword");
        assert!(server.lay(id, LAPIS, "lapis_lazuli", 9));
        leave(&mut server, id);
        assert!(!choose(&mut server, id, options[0].id));
        server.ticks(3);
        let grid = server.player(id).unwrap().inventory().grid();
        assert!(grid.iter().all(|cell| cell.stack.count == 0));
        assert_eq!(total(&server, id, "diamond_sword"), 1);
        assert_eq!(total(&server, id, "lapis_lazuli"), 9);
        assert_eq!(level(&server, id), 40);
        assert_eq!(server.level().dropped_items().iter().count(), 0);
    }
}

#[test]
fn creative_players_pay_nothing() {
    let (mut server, id) = at_the_table(GameMode::Creative, 0, true);
    let options = offered(&mut server, id, "diamond_sword");
    assert!(choose(&mut server, id, options[2].id));
    assert_eq!(level(&server, id), 0);
    assert!(!taken(&server, id).enchantments().is_empty());
}

#[test]
fn a_book_becomes_an_enchanted_book() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
    let options = offered(&mut server, id, "book");
    assert!(server.lay(id, LAPIS, "lapis_lazuli", 3));
    assert!(choose(&mut server, id, options[2].id));
    assert_eq!(total(&server, id, "book"), 0);
    assert_eq!(total(&server, id, "enchanted_book"), 1);
    assert!(!taken(&server, id).enchantments().is_empty());
}

#[test]
fn what_cannot_be_enchanted_gets_no_offers() {
    let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
    assert_eq!(offered(&mut server, id, "dirt"), Vec::new());
    server.close_window(id);
    server.ticks(10);
    server.click_block(id, TABLE);
    assert_eq!(options(&mut server, id), Some(Vec::new()));
    assert!(server.lay(id, ITEM, "book", 2));
    assert_eq!(options(&mut server, id), Some(Vec::new()));
}

#[test]
fn shelves_count_only_with_air_between() {
    let highest = |server: &mut TestServer, id| {
        let options = offered(server, id, "diamond_sword");
        assert!(
            options
                .windows(2)
                .all(|pair| pair[0].levels <= pair[1].levels)
        );
        options[2].levels
    };
    let (mut server, id) = at_the_table(GameMode::Survival, 40, true);
    assert_eq!(highest(&mut server, id), 30);
    server.close_window(id);
    let [x, y, z] = TABLE;
    for (dx, dz) in [
        (-1, -1),
        (-1, 0),
        (-1, 1),
        (0, -1),
        (0, 1),
        (1, -1),
        (1, 0),
        (1, 1),
    ] {
        let (x, z, top) = (x + dx, z + dz, y + 1);
        server.console(&format!("fill {x} {top} {z} {x} {top} {z} torch"));
    }
    server.ticks(10);
    assert!(open(&mut server, id));
    assert!(highest(&mut server, id) <= 8);
}

#[test]
fn every_offer_fits_the_item_and_itself() {
    for item in [
        "fishing_rod",
        "golden_helmet",
        "crossbow",
        "trident",
        "mace",
        "stone_axe",
    ] {
        let (mut server, id) = at_the_table(GameMode::Creative, 40, item != "fishing_rod");
        for _ in 0..12 {
            let options = offered(&mut server, id, item);
            assert_eq!(options.len(), 3, "{item}");
            for option in &options {
                check(item, &option.enchantments);
            }
            assert!(choose(&mut server, id, options[2].id));
            server.console("clear Ana");
            server.ticks(5);
        }
    }
}

fn check(item: &str, enchantments: &[(Enchantment, u8)]) {
    assert!(!enchantments.is_empty(), "{item}");
    for (enchantment, level) in enchantments {
        assert!(enchantment_fits(*enchantment, item));
        assert!((1..=highest_enchantment_level(*enchantment)).contains(level));
        assert!(!matches!(
            enchantment,
            Enchantment::Mending | Enchantment::Vanishing | Enchantment::Binding
        ));
        let mut rivals = enchantment_rivals(*enchantment);
        assert!(!rivals.any(|(rival, _)| enchantments.iter().any(|(other, _)| *other == rival)));
    }
}

#[test]
fn the_table_stays_closed_without_the_part() {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    server.start();
    let id = server.join("Ana");
    build(&mut server, false);
    assert!(!open(&mut server, id));
    assert_eq!(server.player(id).unwrap().position(), SPAWN);
}
