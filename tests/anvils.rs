use xo_gameplay::anvils::{self, MAX_NAME_CHARACTERS};
use xo_player::{Control, Decision, Experience, Module, Modules, PlayerId, Terrain, Zone};
use xo_protocol::Enchantment::*;
use xo_protocol::{CONTAINER_TYPE_ANVIL, GameMode, GamePacket, ItemStack, SlotRef, StackAction};
use xo_testing::{GROUND, TestServer};

const ANVIL: [i32; 3] = [2, GROUND + 1, 0];
const INPUT: u8 = 0;
const MATERIAL: u8 = 1;
const TAKEN: u8 = 30;
const SWORD_USES: i32 = 1_561;

type Items = fn(&Control<'_, Kit>) -> Vec<ItemStack>;

struct Kit {
    levels: u16,
    items: Items,
    protects: bool,
}

impl Module for Kit {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let items = (self.items)(level);
        let experience = Experience {
            level: self.levels,
            progress: 0.0,
        };
        if let Some(mut player) = level.player(id) {
            player.set_experience(experience);
            for (slot, item) in items.into_iter().enumerate() {
                player.set_item(slot, Some(item));
            }
        }
    }

    fn may_edit(&mut self, _terrain: &Terrain<'_>, _zone: Zone) -> Decision {
        Decision::allow_if(!self.protects, "")
    }
}

fn item(level: &Control<'_, Kit>, name: &str) -> ItemStack {
    level.item(name, 1).unwrap()
}

fn equipped(mode: GameMode, levels: u16, protects: bool, items: Items) -> (TestServer, PlayerId) {
    let modules = Modules::default().with(anvils::module).with(move || Kit {
        levels,
        items,
        protects,
    });
    let mut server = TestServer::with_modules(mode, &modules).unwrap();
    server.start();
    let id = server.join("Ana");
    server.tick();
    place(&mut server);
    assert!(open(&mut server, id));
    (server, id)
}

fn survivor(levels: u16, items: Items) -> (TestServer, PlayerId) {
    equipped(GameMode::Survival, levels, false, items)
}

fn place(server: &mut TestServer) {
    let [x, y, z] = ANVIL;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} anvil"));
}

fn open(server: &mut TestServer, id: PlayerId) -> bool {
    server.packets(id);
    server.click_block(id, ANVIL);
    let sent = server.packets(id);
    sent.iter().any(|packet| {
        matches!(packet, GamePacket::ContainerOpen(open)
            if open.container_type == CONTAINER_TYPE_ANVIL && open.position == ANVIL)
    })
}

fn lay(server: &mut TestServer, id: PlayerId, slot: u8, cell: u8) {
    let count = server
        .player(id)
        .and_then(|session| session.inventory().slot(slot.into()))
        .map_or(0, |stack| stack.count);
    let place = StackAction::Place {
        count: u8::try_from(count).unwrap(),
        source: server.inventory_slot(id, slot),
        destination: server.grid_slot(id, cell),
    };
    assert!(server.move_items(id, vec![place]));
}

fn request(server: &TestServer, id: PlayerId, name: Option<&str>, count: u8) -> Vec<StackAction> {
    vec![
        StackAction::CraftRecipeOptional {
            recipe_id: 0,
            name: name.map(str::to_owned),
        },
        StackAction::CraftResultsDeprecated,
        StackAction::Consume {
            count,
            source: server.grid_slot(id, INPUT),
        },
        StackAction::Take {
            count,
            source: TestServer::created_slot(),
            destination: server.inventory_slot(id, TAKEN),
        },
    ]
}

fn combine(server: &mut TestServer, id: PlayerId, name: Option<&str>) -> bool {
    let actions = request(server, id, name, 1);
    server.move_items(id, actions)
}

fn both(server: &mut TestServer, id: PlayerId) {
    lay(server, id, 0, INPUT);
    lay(server, id, 1, MATERIAL);
}

fn taken(server: &TestServer, id: PlayerId) -> ItemStack {
    let inventory = server.player(id).unwrap().inventory();
    inventory.slot(TAKEN.into()).unwrap().clone()
}

fn laid(server: &TestServer, id: PlayerId, cell: u8) -> ItemStack {
    let grid = server.player(id).unwrap().inventory().grid();
    grid[usize::from(cell)].stack.clone()
}

fn level(server: &TestServer, id: PlayerId) -> u16 {
    server.player(id).unwrap().experience().level
}

fn held(server: &TestServer, id: PlayerId) -> Vec<ItemStack> {
    let items = server.player(id).unwrap().inventory().items();
    items
        .slots
        .into_iter()
        .chain(items.grid)
        .flatten()
        .collect()
}

#[test]
fn two_worn_swords_become_a_better_one() {
    let (mut server, id) = survivor(10, |level| {
        let sword = item(level, "diamond_sword");
        vec![
            sword.clone().with_damage(1_500).enchanted(Sharpness, 2),
            sword
                .with_damage(1_400)
                .enchanted(Sharpness, 2)
                .enchanted(Smite, 5),
        ]
    });
    both(&mut server, id);
    assert!(combine(&mut server, id, None));
    let sword = taken(&server, id);
    let left = 61 + 161 + SWORD_USES * 12 / 100;
    assert_eq!(sword.damage(), SWORD_USES - left);
    assert_eq!(sword.enchantments(), [(Sharpness, 3)]);
    assert_eq!(sword.repair_cost(), 1);
    assert_eq!(level(&server, id), 10 - 3);
    assert_eq!(held(&server, id).len(), 1);
}

#[test]
fn diamonds_repair_a_quarter_each_and_the_rest_stays() {
    let (mut server, id) = survivor(10, |level| {
        let diamonds = level.item("diamond", 5).unwrap();
        let sword = item(level, "diamond_sword");
        vec![sword.with_damage(500), diamonds]
    });
    both(&mut server, id);
    assert!(combine(&mut server, id, None));
    assert_eq!(taken(&server, id).damage(), 0);
    assert_eq!(laid(&server, id, MATERIAL).count, 3);
    assert_eq!(level(&server, id), 8);
    server.close_window(id);
    let left = held(&server, id).into_iter().map(|stack| stack.count);
    assert_eq!(left.sum::<u16>(), 4);
}

#[test]
fn material_is_spent_item_by_item_as_the_client_does() {
    let (mut server, id) = survivor(10, |level| {
        let diamonds = level.item("diamond", 5).unwrap();
        vec![item(level, "diamond_sword").with_damage(500), diamonds]
    });
    both(&mut server, id);
    let number = -107;
    let mut actions = request(&server, id, None, 1);
    let known = server.grid_slot(id, MATERIAL);
    let again = SlotRef {
        stack_id: number,
        ..known
    };
    let spent = [known, again].map(|source| StackAction::Consume { count: 1, source });
    actions.splice(3..3, spent);
    let sent = xo_protocol::StackRequest {
        id: number,
        actions,
    };
    assert!(server.send_request(id, sent));
    assert_eq!(laid(&server, id, MATERIAL).count, 3);
    assert_eq!(taken(&server, id).damage(), 0);
}

#[test]
fn a_tag_gives_the_materials_of_wood_and_stone() {
    let (mut server, id) = survivor(10, |level| {
        let axe = item(level, "stone_axe");
        vec![axe.with_damage(30), item(level, "cobblestone")]
    });
    both(&mut server, id);
    assert!(combine(&mut server, id, None));
    assert_eq!(taken(&server, id).damage(), 0);
}

#[test]
fn books_cost_half_and_leave_out_what_does_not_fit() {
    let (mut server, id) = survivor(30, |level| {
        let book = item(level, "enchanted_book");
        let book = book.enchanted(FireAspect, 2).enchanted(Power, 5);
        let sword = item(level, "iron_sword").enchanted(Sharpness, 3);
        vec![sword, book.enchanted(Smite, 4)]
    });
    both(&mut server, id);
    assert!(combine(&mut server, id, None));
    let sword = taken(&server, id);
    assert_eq!(sword.enchantments(), [(Sharpness, 3), (FireAspect, 2)]);
    assert_eq!(level(&server, id), 30 - 4);
}

#[test]
fn what_changes_nothing_is_refused_and_kept() {
    let pairs: [Items; 5] = [
        |level| vec![item(level, "iron_sword"), item(level, "diamond_sword")],
        |level| vec![item(level, "iron_sword"), item(level, "iron_ingot")],
        |level| vec![item(level, "iron_sword"), item(level, "enchanted_book")],
        |level| {
            let book = item(level, "enchanted_book").enchanted(Power, 1);
            vec![item(level, "dirt"), book]
        },
        |level| {
            let book = item(level, "enchanted_book").enchanted(SilkTouch, 1);
            vec![item(level, "iron_pickaxe").enchanted(Fortune, 3), book]
        },
    ];
    for items in pairs {
        let (mut server, id) = survivor(100, items);
        let before = held(&server, id);
        both(&mut server, id);
        assert!(!combine(&mut server, id, None));
        assert!(!combine(&mut server, id, Some("Hidden")));
        server.close_window(id);
        assert_eq!(held(&server, id), before);
        assert_eq!(level(&server, id), 100);
    }
}

#[test]
fn a_name_costs_one_level_and_can_be_taken_away() {
    let (mut server, id) = survivor(10, |level| vec![item(level, "stick")]);
    lay(&mut server, id, 0, INPUT);
    assert!(!combine(&mut server, id, None));
    assert!(!combine(&mut server, id, Some(" ")));
    assert!(combine(&mut server, id, Some("Vara ñ")));
    let stick = taken(&server, id);
    assert_eq!(stick.custom_name(), Some("Vara ñ"));
    assert_eq!(stick.repair_cost(), 0);
    assert_eq!(level(&server, id), 9);
    lay(&mut server, id, TAKEN, INPUT);
    assert!(!combine(&mut server, id, Some("Vara ñ")));
    assert!(combine(&mut server, id, Some("")));
    assert_eq!(taken(&server, id).nbt, None);
    assert_eq!(level(&server, id), 8);
}

#[test]
fn a_whole_stack_is_renamed_at_once() {
    let (mut server, id) = survivor(10, |level| vec![level.item("stick", 64).unwrap()]);
    lay(&mut server, id, 0, INPUT);
    let actions = request(&server, id, Some("Vara"), 64);
    assert!(server.move_items(id, actions));
    assert_eq!(taken(&server, id).count, 64);
    assert_eq!(held(&server, id).len(), 1);
    assert_eq!(level(&server, id), 9);
}

#[test]
fn bad_names_are_refused() {
    let (mut server, id) = survivor(10, |level| vec![item(level, "stick")]);
    lay(&mut server, id, 0, INPUT);
    let long = "ñ".repeat(MAX_NAME_CHARACTERS + 1);
    for name in ["a\nb", "\0", "a\u{7f}", "\u{85}", long.as_str()] {
        assert!(!combine(&mut server, id, Some(name)), "{name:?}");
    }
    let longest = "ñ".repeat(MAX_NAME_CHARACTERS);
    assert!(combine(&mut server, id, Some(&longest)));
}

#[test]
fn levels_must_be_enough_and_the_highest_price_is_too_much() {
    let worn: Items = |level| {
        let sword = item(level, "diamond_sword").with_damage(100);
        vec![sword.with_repair_cost(38), item(level, "diamond")]
    };
    let (mut server, id) = survivor(38, worn);
    both(&mut server, id);
    assert!(!combine(&mut server, id, None));
    let (mut server, id) = survivor(39, worn);
    both(&mut server, id);
    assert!(!combine(&mut server, id, Some("Vieja")));
    assert!(combine(&mut server, id, None));
    assert_eq!(level(&server, id), 0);
    assert_eq!(taken(&server, id).repair_cost(), 77);

    let ancient: Items = |level| {
        let sword = item(level, "diamond_sword").with_damage(100);
        vec![sword.with_repair_cost(i32::MAX), item(level, "diamond")]
    };
    let (mut server, id) = survivor(1_000, ancient);
    both(&mut server, id);
    assert!(!combine(&mut server, id, None));
    server.close_window(id);
    server.ticks(10);
    assert!(open(&mut server, id));
    lay(&mut server, id, 0, INPUT);
    assert!(combine(&mut server, id, Some("Vieja")));
    assert_eq!(level(&server, id), 1_000 - 39);

    let (mut server, id) = equipped(GameMode::Creative, 0, false, ancient);
    both(&mut server, id);
    assert!(combine(&mut server, id, None));
    assert_eq!(taken(&server, id).repair_cost(), i32::MAX);
}

#[test]
fn nothing_is_copied_or_lost_by_strange_requests() {
    let (mut server, id) = survivor(10, |level| {
        let sword = item(level, "diamond_sword");
        vec![sword.clone().with_damage(900), sword.with_damage(900)]
    });
    let before = held(&server, id);
    both(&mut server, id);
    let whole = request(&server, id, None, 1);
    let twice = [whole.clone(), whole.clone()].concat();
    let without_taking = whole[..3].to_vec();
    let mut taking_more = whole.clone();
    taking_more.push(whole[3].clone());
    let mut takes_the_material = whole.clone();
    takes_the_material.push(StackAction::Take {
        count: 1,
        source: server.grid_slot(id, MATERIAL),
        destination: server.inventory_slot(id, 20),
    });
    let from_book = vec![StackAction::CraftRecipe {
        recipe_id: 100_000,
        times: 1,
    }];
    for actions in [
        twice,
        without_taking,
        taking_more,
        takes_the_material,
        from_book,
    ] {
        assert!(!server.move_items(id, actions));
    }
    assert_eq!(level(&server, id), 10);
    server.console("tp Ana 40 80 40");
    server.ticks(3);
    assert_eq!(held(&server, id), before);
    assert!(!server.move_items(id, whole));
    assert_eq!(server.level().dropped_items().iter().count(), 0);
}

#[test]
fn the_slots_of_the_enchanting_table_are_refused() {
    let (mut server, id) = survivor(10, |level| vec![item(level, "stick")]);
    for (container, slot) in [(22, 14), (23, 15), (0, 2), (1, 1), (2, 3), (13, 28)] {
        let place = StackAction::Place {
            count: 1,
            source: server.inventory_slot(id, 0),
            destination: SlotRef {
                container,
                dynamic_id: None,
                slot,
                stack_id: 0,
            },
        };
        assert!(!server.move_items(id, vec![place]), "{container} {slot}");
    }
}

fn uses_until_broken(server: &mut TestServer, id: PlayerId, limit: u32) -> Vec<String> {
    let mut seen = Vec::new();
    for use_number in 0..limit {
        let block = server.block_at(ANVIL).unwrap_or_default().to_owned();
        if seen.last() != Some(&block) {
            seen.push(block);
        }
        if !open(server, id) {
            break;
        }
        let from = if use_number == 0 { 0 } else { TAKEN };
        lay(server, id, from, INPUT);
        assert!(combine(server, id, Some(&use_number.to_string())));
        server.tick();
        server.close_window(id);
        server.ticks(5);
    }
    seen
}

#[test]
fn an_anvil_cracks_and_breaks_but_not_in_creative_or_protected() {
    let stick: Items = |level| vec![item(level, "stick")];
    let (mut server, id) = survivor(2_000, stick);
    server.close_window(id);
    server.ticks(5);
    let seen = uses_until_broken(&mut server, id, 1_000);
    let states = ["anvil", "chipped_anvil", "damaged_anvil", "air"];
    assert_eq!(seen, states.map(|name| format!("minecraft:{name}")));
    assert_eq!(held(&server, id).len(), 1);
    for (mode, protects) in [(GameMode::Creative, false), (GameMode::Survival, true)] {
        let (mut server, id) = equipped(mode, 200, protects, stick);
        server.close_window(id);
        server.ticks(5);
        let seen = uses_until_broken(&mut server, id, 100);
        assert_eq!(seen, ["minecraft:anvil"]);
    }
}
