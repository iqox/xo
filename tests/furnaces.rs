use std::error::Error;

use xo_config::WorldName;
use xo_gameplay::{experience, furnaces};
use xo_player::{
    ChatLine, Control, Furnace, Module, Modules, PlayerId, Station, UNLOAD_INTERVAL_TICKS,
};
use xo_protocol::{
    CONTAINER_BLAST_FURNACE_INGREDIENT, CONTAINER_FURNACE_FUEL, CONTAINER_FURNACE_INGREDIENT,
    CONTAINER_FURNACE_RESULT, CONTAINER_LEVEL_ENTITY, CONTAINER_SMOKER_INGREDIENT,
    CONTAINER_TYPE_BLAST_FURNACE, CONTAINER_TYPE_SMOKER, GameMode, GamePacket, ItemStack, SlotRef,
    StackAction,
};
use xo_testing::{GROUND, TestServer};

type TestResult = Result<(), Box<dyn Error>>;

const PLACE: [i32; 3] = [2, GROUND + 1, 0];
const INGREDIENT: usize = 0;
const FUEL: usize = 1;
const RESULT: usize = 2;

fn modules() -> Modules {
    Modules::default()
        .with(furnaces::module)
        .with(experience::module)
}

fn server() -> Result<TestServer, Box<dyn Error>> {
    let modules = modules();
    let mut server = TestServer::new(GameMode::Survival)?;
    server
        .prepare(&modules)
        .map_err(|error| error.to_string())?;
    modules.install_in(server.level_mut())?;
    server.start();
    Ok(server)
}

fn put_block(server: &mut TestServer, block: &str) {
    let [x, y, z] = PLACE;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} {block}"));
    server.ticks(3);
}

fn at_the(block: &str) -> Result<(TestServer, PlayerId), Box<dyn Error>> {
    let mut server = server()?;
    let id = server.join("Ana");
    put_block(&mut server, block);
    Ok((server, id))
}

fn open(server: &mut TestServer, id: PlayerId) -> Option<(u8, [i32; 3])> {
    server.close_window(id);
    server.ticks(2);
    server.packets(id);
    server.click_block(id, PLACE);
    let sent = server.packets(id);
    let window = sent.iter().find_map(|packet| match packet {
        GamePacket::ContainerOpen(open) => Some((open.window, open.container_type)),
        _ => None,
    });
    let (window, kind) = window?;
    let ids = sent.iter().find_map(|packet| match packet {
        GamePacket::InventoryContent(content) if content.window == u32::from(window) => {
            let ids = content.items.iter().map(|item| item.stack_id);
            <[i32; 3]>::try_from(ids.collect::<Vec<i32>>()).ok()
        }
        _ => None,
    });
    Some((kind, ids?))
}

fn inside(kind: u8, slot: usize, stack_id: i32) -> SlotRef {
    let container = match (slot, kind) {
        (FUEL, _) => CONTAINER_FURNACE_FUEL,
        (RESULT, _) => CONTAINER_FURNACE_RESULT,
        (_, CONTAINER_TYPE_BLAST_FURNACE) => CONTAINER_BLAST_FURNACE_INGREDIENT,
        (_, CONTAINER_TYPE_SMOKER) => CONTAINER_SMOKER_INGREDIENT,
        _ => CONTAINER_FURNACE_INGREDIENT,
    };
    SlotRef {
        container,
        dynamic_id: None,
        slot: u8::try_from(slot).unwrap_or(u8::MAX),
        stack_id,
    }
}

fn put(server: &mut TestServer, id: PlayerId, slot: usize, item: &str, count: u8) -> bool {
    assert!(server.hold(id, item, count.into()));
    let held = server
        .player(id)
        .map(|session| session.inventory().held_slot());
    let Some((kind, ids)) = open(server, id) else {
        return false;
    };
    let place = StackAction::Place {
        count,
        source: server.inventory_slot(id, held.unwrap_or_default()),
        destination: inside(kind, slot, ids[slot]),
    };
    server.move_items(id, vec![place])
}

fn take(server: &mut TestServer, id: PlayerId, slot: usize, count: u8) -> bool {
    let Some((kind, ids)) = open(server, id) else {
        return false;
    };
    let take = StackAction::Take {
        count,
        source: inside(kind, slot, ids[slot]),
        destination: server.cursor_slot(id),
    };
    server.move_items(id, vec![take])
}

fn furnace(server: &TestServer) -> Result<Furnace, Box<dyn Error>> {
    Ok(server.level().furnace(PLACE).ok_or("there is no furnace")?)
}

fn held(server: &TestServer, stack: Option<&ItemStack>, name: &str) -> u16 {
    let wanted = server.level().item(name, 1).map(|item| item.network_id);
    stack
        .filter(|stack| Some(stack.network_id) == wanted)
        .map_or(0, |stack| stack.count)
}

fn counts(server: &TestServer, names: [&str; 3]) -> Result<[u16; 3], Box<dyn Error>> {
    let furnace = furnace(server)?;
    Ok([
        held(server, furnace.ingredient.as_ref(), names[0]),
        held(server, furnace.fuel.as_ref(), names[1]),
        held(server, furnace.result.as_ref(), names[2]),
    ])
}

fn owned(server: &TestServer, id: PlayerId, name: &str) -> u16 {
    let items = server.player(id).map(|session| session.inventory().items());
    let stacks = items.into_iter().flat_map(|items| {
        let slots = items.slots.into_iter();
        slots.chain([items.offhand, items.cursor]).chain(items.grid)
    });
    stacks.map(|stack| held(server, stack.as_ref(), name)).sum()
}

fn dropped(server: &TestServer, name: &str) -> u16 {
    let items = server.level().dropped_items().iter();
    items
        .map(|(_, item)| held(server, Some(item.stack()), name))
        .sum()
}

#[test]
fn iron_is_smelted_in_ten_seconds_with_the_window_closed() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 3));
    assert!(put(&mut server, id, FUEL, "coal", 2));
    server.close_window(id);
    server.ticks(150);
    let names = ["raw_iron", "coal", "iron_ingot"];
    assert_eq!(counts(&server, names)?, [3, 1, 0]);
    assert_eq!(server.block_at(PLACE), Some("minecraft:lit_furnace"));
    server.ticks(60);
    assert_eq!(counts(&server, names)?, [2, 1, 1]);
    server.ticks(400);
    assert_eq!(counts(&server, names)?, [0, 1, 3]);
    server.ticks(1_100);
    let cold = furnace(&server)?;
    assert_eq!((cold.burn_left, cold.is_cooking), (0, false));
    assert_eq!(counts(&server, names)?, [0, 1, 3]);
    assert_eq!(server.block_at(PLACE), Some("minecraft:furnace"));
    assert!(take(&mut server, id, RESULT, 3));
    assert_eq!(owned(&server, id, "iron_ingot"), 3);
    assert_eq!(counts(&server, names)?, [0, 1, 0]);
    Ok(())
}

#[test]
fn the_fast_furnaces_take_half_and_accept_only_their_own() -> TestResult {
    for (block, kind, raw, made, other) in [
        (
            "blast_furnace",
            CONTAINER_TYPE_BLAST_FURNACE,
            "raw_iron",
            "iron_ingot",
            "beef",
        ),
        (
            "smoker",
            CONTAINER_TYPE_SMOKER,
            "beef",
            "cooked_beef",
            "raw_iron",
        ),
    ] {
        let (mut server, id) = at_the(block)?;
        assert_eq!(open(&mut server, id).map(|(kind, _)| kind), Some(kind));
        assert!(put(&mut server, id, INGREDIENT, other, 1));
        assert!(put(&mut server, id, FUEL, "coal", 1));
        server.ticks(120);
        assert_eq!(counts(&server, [other, "coal", made])?, [1, 1, 0]);
        assert!(take(&mut server, id, INGREDIENT, 1));
        assert!(put(&mut server, id, INGREDIENT, raw, 9));
        server.ticks(110);
        assert_eq!(counts(&server, [raw, "coal", made])?, [8, 0, 1]);
        assert_eq!(furnace(&server)?.burn_total, 800);
        server.ticks(1_000);
        assert_eq!(counts(&server, [raw, "coal", made])?, [1, 0, 8]);
    }
    Ok(())
}

#[test]
fn a_lava_bucket_leaves_its_bucket() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 1));
    assert!(put(&mut server, id, FUEL, "lava_bucket", 1));
    server.ticks(210);
    assert_eq!(
        counts(&server, ["raw_iron", "bucket", "iron_ingot"])?,
        [0, 1, 1]
    );
    assert_eq!(furnace(&server)?.burn_total, 20_000);
    Ok(())
}

#[test]
fn a_full_result_or_another_result_stops_the_work_without_spending() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 64));
    assert!(put(&mut server, id, FUEL, "coal", 64));
    server.ticks(13_000);
    let names = ["raw_iron", "coal", "iron_ingot"];
    assert_eq!(counts(&server, names)?, [0, 56, 64]);
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 5));
    server.ticks(2_000);
    assert_eq!(counts(&server, names)?, [5, 56, 64]);
    assert!(take(&mut server, id, INGREDIENT, 5));
    server.close_window(id);
    assert!(put(&mut server, id, INGREDIENT, "raw_gold", 5));
    server.ticks(500);
    assert_eq!(
        counts(&server, ["raw_gold", "coal", "iron_ingot"])?,
        [5, 56, 64]
    );
    Ok(())
}

#[test]
fn a_hostile_client_gets_nothing_from_the_slots() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(!put(&mut server, id, RESULT, "raw_iron", 1));
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 4));
    assert!(put(&mut server, id, FUEL, "coal", 1));
    server.ticks(210);
    assert!(server.hold(id, "dirt", 5));
    let (kind, ids) = open(&mut server, id).ok_or("the furnace did not open")?;
    let slots = server.player(id).map(|session| session.inventory().items());
    let dirt = slots.into_iter().flat_map(|items| items.slots);
    let dirt = dirt
        .map(|stack| held(&server, stack.as_ref(), "dirt"))
        .position(|count| count == 5);
    let dirt = u8::try_from(dirt.ok_or("no dirt")?)?;
    let source = server.inventory_slot(id, dirt);
    let result = inside(kind, RESULT, ids[RESULT]);
    let cursor = server.cursor_slot(id);
    let swap = StackAction::Swap {
        source,
        destination: result,
    };
    let backwards = StackAction::Swap {
        source: result,
        destination: source,
    };
    let as_chest = StackAction::Take {
        count: 1,
        source: SlotRef {
            container: CONTAINER_LEVEL_ENTITY,
            ..result
        },
        destination: cursor,
    };
    let wrong_slot = StackAction::Take {
        count: 1,
        source: SlotRef { slot: 0, ..result },
        destination: cursor,
    };
    let other_block = StackAction::Take {
        count: 1,
        source: SlotRef {
            container: CONTAINER_SMOKER_INGREDIENT,
            ..inside(kind, INGREDIENT, ids[INGREDIENT])
        },
        destination: cursor,
    };
    let too_many = StackAction::Take {
        count: 255,
        source: result,
        destination: cursor,
    };
    let before = furnace(&server)?;
    for action in [swap, backwards, as_chest, wrong_slot, other_block, too_many] {
        assert!(!server.move_items(id, vec![action.clone()]), "{action:?}");
    }
    assert_eq!(furnace(&server)?.result, before.result);
    assert_eq!(furnace(&server)?.ingredient, before.ingredient);
    assert_eq!(owned(&server, id, "dirt"), 5);
    let take = StackAction::Take {
        count: 1,
        source: result,
        destination: cursor,
    };
    assert!(server.move_items(id, vec![take.clone()]));
    for _ in 0..5 {
        assert!(!server.move_items(id, vec![take.clone()]));
    }
    assert_eq!(owned(&server, id, "iron_ingot"), 1);
    assert_eq!(
        held(&server, furnace(&server)?.result.as_ref(), "iron_ingot"),
        0
    );
    Ok(())
}

#[test]
fn two_players_see_one_furnace_and_share_its_items() -> TestResult {
    let (mut server, ana) = at_the("furnace")?;
    let ben = server.join("Ben");
    assert!(put(&mut server, ana, INGREDIENT, "raw_iron", 1));
    assert!(put(&mut server, ana, FUEL, "coal", 1));
    server.ticks(210);
    let (kind, for_ana) = open(&mut server, ana).ok_or("closed to Ana")?;
    let (_, for_ben) = open(&mut server, ben).ok_or("closed to Ben")?;
    let mut taken = Vec::new();
    for (id, ids) in [(ana, for_ana), (ben, for_ben)] {
        let take = StackAction::Take {
            count: 1,
            source: inside(kind, RESULT, ids[RESULT]),
            destination: server.cursor_slot(id),
        };
        taken.push(server.move_items(id, vec![take]));
    }
    assert_eq!(taken, [true, false]);
    assert_eq!(owned(&server, ana, "iron_ingot"), 1);
    assert_eq!(owned(&server, ben, "iron_ingot"), 0);
    Ok(())
}

#[test]
fn only_viewers_are_told_of_the_progress() -> TestResult {
    let (mut server, ana) = at_the("furnace")?;
    let ben = server.join("Ben");
    assert!(put(&mut server, ana, INGREDIENT, "raw_iron", 2));
    assert!(put(&mut server, ana, FUEL, "coal", 1));
    server.ticks(20);
    server.packets(ana);
    server.packets(ben);
    server.ticks(10);
    let told = |packets: Vec<GamePacket>| {
        let told = packets.into_iter().filter_map(|packet| match packet {
            GamePacket::ContainerSetData(data) => Some((data.key, data.value)),
            _ => None,
        });
        told.collect::<Vec<(i32, i32)>>()
    };
    let to_ana = told(server.packets(ana));
    assert_eq!(told(server.packets(ben)), []);
    let furnace = furnace(&server)?;
    assert_eq!(to_ana.len(), 20);
    assert!(to_ana.contains(&(0, furnace.cooked.into())));
    assert!(to_ana.contains(&(1, furnace.burn_left.into())));
    open(&mut server, ben).ok_or("closed to Ben")?;
    server.tick();
    let keys: Vec<i32> = told(server.packets(ben))
        .iter()
        .map(|(key, _)| *key)
        .collect();
    assert!(!keys.is_empty());
    server.close_window(ana);
    server.packets(ana);
    server.ticks(5);
    assert_eq!(told(server.packets(ana)), []);
    Ok(())
}

#[test]
fn a_broken_furnace_drops_what_it_holds_once() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 5));
    assert!(put(&mut server, id, FUEL, "coal", 3));
    server.ticks(250);
    assert_eq!(server.block_at(PLACE), Some("minecraft:lit_furnace"));
    server.console("gamemode creative Ana");
    server.break_block(id, PLACE);
    server.tick();
    assert_eq!(server.block_at(PLACE), Some("minecraft:air"));
    let found = |server: &TestServer, name| dropped(server, name) + owned(server, id, name);
    assert_eq!(found(&server, "raw_iron"), 4);
    assert_eq!(found(&server, "coal"), 2);
    assert_eq!(found(&server, "iron_ingot"), 1);
    server.ticks(400);
    assert_eq!(server.level().furnace(PLACE), None);
    put_block(&mut server, "furnace");
    server.ticks(300);
    let empty = furnace(&server)?;
    assert_eq!((empty.burn_left, empty.cooked), (0, 0));
    assert_eq!(
        (empty.ingredient, empty.fuel, empty.result),
        (None, None, None)
    );
    Ok(())
}

#[test]
fn a_furnace_goes_on_after_a_stop_and_loses_nothing() -> TestResult {
    let mut server = server()?;
    let open_arena = |server: &mut TestServer| {
        let modules = modules();
        server.add_world_with("arena", GameMode::Survival, |level| {
            modules.install_in(level)
        })
    };
    open_arena(&mut server)?;
    server.start();
    let id = server.join("Ana");
    server.console("world tp arena Ana");
    server.ticks(3);
    let arena = WorldName::parse("arena")?;
    let [x, y, z] = PLACE;
    server.change_in(Some(&arena), |level, out| {
        level.run_console(&format!("fill {x} {y} {z} {x} {y} {z} furnace"), out);
    });
    server.ticks(3);
    let inside = |server: &TestServer| server.world("arena").and_then(|level| level.furnace(PLACE));
    assert!(give_and_put(
        &mut server,
        &arena,
        id,
        INGREDIENT,
        "raw_iron",
        3
    ));
    assert!(give_and_put(&mut server, &arena, id, FUEL, "coal", 1));
    server.ticks(100);
    let before = inside(&server).ok_or("no furnace")?;
    assert!(before.is_cooking && before.cooked >= 90);
    server.console("world tp main Ana");
    server.ticks(2);
    let before = inside(&server).ok_or("no furnace")?;
    server.save();
    server.close_world("arena");
    server.ticks(500);
    open_arena(&mut server)?;
    server.start();
    server.console("world tp arena Ana");
    server.ticks(4);
    let after = inside(&server).ok_or("no furnace after")?;
    assert_eq!(after.ingredient, before.ingredient);
    assert!(after.burn_left <= before.burn_left && after.burn_left + 20 > before.burn_left);
    assert!(after.cooked >= before.cooked && after.cooked < before.cooked + 20);
    server.ticks(130);
    let done = inside(&server).ok_or("no furnace at the end")?;
    assert_eq!(held(&server, done.result.as_ref(), "iron_ingot"), 1);
    assert_eq!(held(&server, done.ingredient.as_ref(), "raw_iron"), 2);
    Ok(())
}

fn give_and_put(
    server: &mut TestServer,
    world: &WorldName,
    id: PlayerId,
    slot: usize,
    item: &str,
    count: u8,
) -> bool {
    server.change_in(Some(world), |level, out| {
        level.run_console(&format!("give Ana {item} {count}"), out);
    });
    let wanted = server.level().item(item, 1).map(|item| item.network_id);
    let items = server.player(id).map(|session| session.inventory().items());
    let found = items.and_then(|items| {
        let mut slots = items.slots.iter();
        slots.position(|stack| stack.as_ref().map(|stack| stack.network_id) == wanted)
    });
    let Some(found) = found.and_then(|found| u8::try_from(found).ok()) else {
        return false;
    };
    let Some((kind, ids)) = open(server, id) else {
        return false;
    };
    let place = StackAction::Place {
        count,
        source: server.inventory_slot(id, found),
        destination: inside(kind, slot, ids[slot]),
    };
    server.move_items(id, vec![place])
}

#[test]
fn a_furnace_nobody_is_near_waits_and_then_goes_on() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 64));
    assert!(put(&mut server, id, FUEL, "coal", 64));
    server.close_window(id);
    server.console("tp Ana 3000 80 3000");
    let far = u32::try_from(UNLOAD_INTERVAL_TICKS)?;
    for _ in 0..12 {
        server.ticks(far);
        server.save();
    }
    assert_eq!(server.level().furnace(PLACE), None);
    server.console("tp Ana 0 64 0");
    server.ticks(10);
    let [iron, coal, made] = counts(&server, ["raw_iron", "coal", "iron_ingot"])?;
    assert_eq!(iron + made, 64);
    assert_eq!(coal, 63);
    assert!(made <= 3, "{made}");
    server.ticks(far + 210);
    let [iron, _, later] = counts(&server, ["raw_iron", "coal", "iron_ingot"])?;
    assert_eq!(iron + later, 64);
    assert!(later > made);
    Ok(())
}

#[test]
fn walking_away_does_not_open_the_result_slot() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(server.hold(id, "diamond", 1));
    let held = server
        .player(id)
        .map(|session| session.inventory().held_slot());
    assert!(open(&mut server, id).is_some());
    server.console("tp Ana 12 64 0");
    let place = StackAction::Place {
        count: 1,
        source: server.inventory_slot(id, held.unwrap_or_default()),
        destination: SlotRef {
            container: CONTAINER_LEVEL_ENTITY,
            dynamic_id: None,
            slot: 2,
            stack_id: 0,
        },
    };
    assert!(!server.move_items(id, vec![place]));
    assert_eq!(furnace(&server)?.result, None);
    assert_eq!(owned(&server, id, "diamond"), 1);
    Ok(())
}

#[test]
fn replacing_an_open_furnace_copies_nothing() -> TestResult {
    for block in ["furnace", "smoker", "chest"] {
        let (mut server, id) = at_the("furnace")?;
        assert!(put(&mut server, id, INGREDIENT, "raw_iron", 5));
        let (kind, ids) = open(&mut server, id).ok_or("the furnace did not open")?;
        let [x, y, z] = PLACE;
        server.console(&format!("fill {x} {y} {z} {x} {y} {z} {block}"));
        let take = StackAction::Take {
            count: 5,
            source: inside(kind, INGREDIENT, ids[INGREDIENT]),
            destination: server.cursor_slot(id),
        };
        server.move_items(id, vec![take]);
        server.ticks(5);
        let inside = server.level().furnace(PLACE).and_then(|now| now.ingredient);
        let inside = held(&server, inside.as_ref(), "raw_iron");
        let outside = owned(&server, id, "raw_iron") + dropped(&server, "raw_iron");
        assert!(inside + outside <= 5, "{block}: {inside} and {outside}");
    }
    Ok(())
}

#[test]
fn an_idle_furnace_is_not_written_again() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(put(&mut server, id, INGREDIENT, "dirt", 5));
    server.ticks(5);
    server.save();
    server.save();
    open(&mut server, id).ok_or("the furnace did not open")?;
    server.ticks(500);
    let unsaved = server.level().world().unsaved_columns();
    assert!(unsaved.is_empty());
    Ok(())
}

struct Copier;

impl Module for Copier {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &ChatLine) {
        let copy = level.open_copy("main");
        if let (Ok(copy), Some(mut player)) = (copy, level.player(id)) {
            assert!(player.send_to(&copy));
        }
    }
}

#[test]
fn a_copy_of_a_world_has_its_own_furnace() -> TestResult {
    let modules = modules().with(|| Copier);
    let mut server = TestServer::new(GameMode::Survival)?;
    server
        .prepare(&modules)
        .map_err(|error| error.to_string())?;
    server.add_template("main", GameMode::Survival, modules)?;
    server.start();
    let id = server.join("Ana");
    put_block(&mut server, "furnace");
    assert!(put(&mut server, id, INGREDIENT, "raw_iron", 2));
    assert!(put(&mut server, id, FUEL, "coal", 1));
    server.ticks(100);
    server.say(id, "copy");
    server.ticks(5);
    assert_eq!(server.whereabouts(id), Some("main#1"));
    let names = ["raw_iron", "iron_ingot"];
    let held_in = |server: &TestServer, name: &str| {
        let level = match name {
            "main" => Some(server.level()),
            _ => server.world(name),
        };
        let furnace = level.and_then(|level| level.furnace(PLACE));
        furnace.map(|furnace| {
            let stacks = [furnace.ingredient, furnace.result];
            [0, 1].map(|slot| held(server, stacks[slot].as_ref(), names[slot]))
        })
    };
    server.ticks(120);
    assert_eq!(held_in(&server, "main#1"), Some([1, 1]));
    assert!(take(&mut server, id, RESULT, 1));
    assert_eq!(held_in(&server, "main#1"), Some([1, 0]));
    let left = held_in(&server, "main").ok_or("the first furnace is gone")?;
    assert_eq!(left.iter().sum::<u16>(), 2);
    Ok(())
}

#[test]
fn without_a_module_a_furnace_stays_closed() -> TestResult {
    let mut server = TestServer::new(GameMode::Survival)?;
    server.start();
    let id = server.join("Ana");
    put_block(&mut server, "furnace");
    assert_eq!(open(&mut server, id), None);
    Ok(())
}

struct Checks;

impl Module for Checks {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let stations = [Station::Furnace, Station::BlastFurnace, Station::Smoker];
        let recipes = level.recipes();
        let smelted = recipes
            .iter()
            .filter(|(_, recipe)| stations.contains(&recipe.station));
        assert_eq!(smelted.count(), 234);
        let empty = Furnace {
            station: Station::Furnace,
            ingredient: None,
            fuel: None,
            result: level.item("dirt", 1),
            burn_left: 0,
            burn_total: 0,
            cooked: 0,
            is_cooking: false,
        };
        assert!(!level.set_furnace(PLACE, empty.clone()));
        let block = level.block("furnace").unwrap_or_default();
        assert_eq!(level.set_block(PLACE, block), Ok(()));
        let huge = level
            .item("dirt", 1)
            .map(|item| ItemStack { count: 65, ..item });
        for wrong in [
            Furnace {
                station: Station::Smoker,
                ..empty.clone()
            },
            Furnace {
                fuel: huge,
                ..empty.clone()
            },
            Furnace {
                burn_left: u16::MAX,
                ..empty.clone()
            },
        ] {
            assert!(!level.set_furnace(PLACE, wrong));
        }
        assert_eq!(level.furnace(PLACE).and_then(|now| now.result), None);
        assert!(level.set_furnace(PLACE, empty.clone()));
        assert_eq!(level.furnace(PLACE), Some(empty));
    }
}

#[test]
fn every_smelting_recipe_is_known_and_wrong_contents_are_refused() -> TestResult {
    let modules = modules().with(|| Checks);
    let mut server = TestServer::new(GameMode::Survival)?;
    server
        .prepare(&modules)
        .map_err(|error| error.to_string())?;
    server.join("Ana");
    modules.install_in(server.level_mut())?;
    server.start();
    server.ticks(2);
    assert!(server.level().furnace(PLACE).is_some());
    Ok(())
}

fn points(server: &TestServer, id: PlayerId) -> f32 {
    let experience = server.player(id).map(|session| session.experience());
    let experience = experience.unwrap_or_default();
    assert!(experience.level < 2);
    f32::from(experience.level) * 7.0 + experience.progress * f32::from(7 + 2 * experience.level)
}

#[test]
fn what_is_taken_from_the_result_teaches_once() -> TestResult {
    let (mut server, id) = at_the("furnace")?;
    assert!(put(&mut server, id, INGREDIENT, "raw_gold", 3));
    assert!(put(&mut server, id, FUEL, "coal", 2));
    server.ticks(650);
    assert_eq!(points(&server, id), 0.0);
    assert!(!take(&mut server, id, INGREDIENT, 1));
    assert!(take(&mut server, id, FUEL, 1));
    assert_eq!(points(&server, id), 0.0);
    server.close_window(id);
    server.ticks(2);
    let (kind, ids) = open(&mut server, id).ok_or("the furnace did not open")?;
    let taken = StackAction::Take {
        count: 1,
        source: inside(kind, RESULT, ids[RESULT]),
        destination: server.cursor_slot(id),
    };
    let too_many = StackAction::Take {
        count: 9,
        source: inside(kind, RESULT, ids[RESULT]),
        destination: server.cursor_slot(id),
    };
    assert!(!server.move_items(id, vec![taken, too_many]));
    server.tick();
    assert_eq!(points(&server, id), 0.0);
    assert!(take(&mut server, id, RESULT, 1));
    server.tick();
    assert!((points(&server, id) - 1.0).abs() < 0.01);
    assert!(take(&mut server, id, RESULT, 2));
    server.tick();
    assert!((points(&server, id) - 3.0).abs() < 0.01);
    assert!(!take(&mut server, id, RESULT, 1));
    server.ticks(300);
    assert!((points(&server, id) - 3.0).abs() < 0.01);
    Ok(())
}
