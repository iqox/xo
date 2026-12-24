use xo_player::{Breaking, ChatLine, Control, Module, PlayerId, Zone, ZoneRules, Zones};
use xo_protocol::{GameMode, GamePacket};
use xo_testing::{GROUND, TestServer};

const FLOOR: [i32; 3] = [2, GROUND, 2];
const ABOVE: [i32; 3] = [2, GROUND + 1, 2];
const OUTSIDE: [i32; 3] = [-3, GROUND, -3];
const ARENA: ([i32; 3], [i32; 3]) = ([6, 80, 6], [0, 40, 0]);

struct Refill;

impl Module for Refill {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, _: PlayerId, line: &ChatLine) {
        let name = line.message.strip_prefix("tower of ");
        let Some(block) = level.block(name.unwrap_or(&line.message)) else {
            return;
        };
        let height = name.map_or(1, |_| 30);
        let zone = Zone::between([0, GROUND + 1, 0], [4, GROUND + height, 4]);
        assert_eq!(level.fill(zone, block), Ok(()));
    }
}

fn arena(rules: ZoneRules) -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(GameMode::Creative) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let zones = Zones::default().with(Zone::between(ARENA.0, ARENA.1), rules);
    assert_eq!(server.level_mut().install(zones), Ok(()));
    assert_eq!(server.level_mut().install(Refill), Ok(()));
    let ana = server.join("Ana");
    server.packets(ana);
    (server, ana)
}

fn only_placed() -> ZoneRules {
    ZoneRules {
        breaking: Breaking::OnlyPlaced,
        refusal: "The map is protected".to_owned(),
        ..ZoneRules::default()
    }
}

#[test]
fn a_zone_knows_its_limits() {
    let zone = Zone::between([5, 10, -20], [-5, 12, 3]);
    assert_eq!((zone.min(), zone.max()), ([-5, 10, -20], [5, 12, 3]));
    assert!(zone.contains([5, 12, 3]) && !zone.contains([6, 12, 3]));
    assert!(zone.contains_point([5.9, 12.9, -20.0]));
    assert!(!zone.contains_point([-5.1, 11.0, 0.0]));
    assert!(!zone.contains_point([f32::NAN, 90.0, 0.0]));
    assert_eq!(zone.blocks().count() as u64, zone.volume());
    assert_eq!(zone.columns().count() as u64, zone.column_count());
    assert!(zone.blocks().all(|block| zone.contains(block)));
    let whole = Zone::between([i32::MIN; 3], [i32::MAX; 3]);
    assert_eq!(whole.volume(), u64::MAX);
}

#[test]
fn only_what_players_placed_can_be_broken() {
    let (mut server, ana) = arena(only_placed());
    server.break_block(ana, FLOOR);
    assert_eq!(server.block_at(FLOOR), Some("minecraft:stone"));
    assert_eq!(server.messages(ana), ["The map is protected"]);
    server.break_block(ana, OUTSIDE);
    assert_eq!(server.block_at(OUTSIDE), Some("minecraft:air"));

    assert!(server.hold(ana, "wooden_door", 1));
    server.click_block(ana, FLOOR);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:wooden_door"));
    server.break_block(ana, [2, GROUND + 2, 2]);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:air"));
}

#[test]
fn a_block_put_back_by_a_module_belongs_to_the_map() {
    let (mut server, ana) = arena(only_placed());
    assert!(server.hold(ana, "dirt", 1));
    server.click_block(ana, FLOOR);
    server.say(ana, "dirt");
    server.break_block(ana, ABOVE);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:dirt"));
}

#[test]
fn a_slab_of_the_map_cannot_be_completed_and_then_broken() {
    let (mut server, ana) = arena(only_placed());
    server.say(ana, "oak_slab");
    assert_eq!(server.block_at(ABOVE), Some("minecraft:oak_slab"));
    assert!(server.hold(ana, "oak_slab", 2));
    server.click_block(ana, ABOVE);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:oak_slab"));
}

#[test]
fn the_last_zone_wins_and_operators_are_free() {
    let protected = ZoneRules::protected();
    let (mut server, ana) = arena(protected);
    let island = Zone::between(FLOOR, FLOOR);
    let zones = Zones::default()
        .with(Zone::between(ARENA.0, ARENA.1), ZoneRules::protected())
        .with(island, ZoneRules::default());
    server.break_block(ana, FLOOR);
    assert_eq!(server.block_at(FLOOR), Some("minecraft:stone"));

    let mut other = match TestServer::new(GameMode::Creative) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(other.level_mut().install(zones), Ok(()));
    let luis = other.join("Luis");
    other.break_block(luis, FLOOR);
    other.break_block(luis, [3, GROUND, 2]);
    assert_eq!(other.block_at(FLOOR), Some("minecraft:air"));
    assert_eq!(other.block_at([3, GROUND, 2]), Some("minecraft:stone"));
}

#[test]
fn a_protected_zone_keeps_items_and_chests() {
    let (mut server, ana) = arena(ZoneRules::protected());
    server.say(ana, "chest");
    assert!(server.hold(ana, "stone", 2));
    server.drop_held(ana);
    server.click_block(ana, ABOVE);
    assert_eq!(server.level().dropped_items().iter().count(), 0);
    let open = server
        .player(ana)
        .and_then(|player| player.open_container());
    assert_eq!(open, None);
}

#[test]
fn a_large_fill_sends_whole_chunks() {
    let (mut server, ana) = arena(ZoneRules::default());
    server.say(ana, "stone");
    server.tick();
    let count = |packets: &[GamePacket]| {
        let updates = packets
            .iter()
            .filter(|p| matches!(p, GamePacket::UpdateBlock(_)));
        let chunks = packets
            .iter()
            .filter(|p| matches!(p, GamePacket::LevelChunk(_)));
        (updates.count(), chunks.count())
    };
    assert_eq!(count(&server.packets(ana)), (25, 0));
    server.say(ana, "tower of gold_block");
    server.tick();
    assert_eq!(count(&server.packets(ana)), (0, 1));
}

#[test]
fn what_stands_on_a_block_outside_the_zone_protects_it() {
    let mut server = match TestServer::new(GameMode::Creative) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let zones = Zones::default().with(Zone::between(ABOVE, ABOVE), ZoneRules::protected());
    assert_eq!(server.level_mut().install(zones), Ok(()));
    assert_eq!(server.level_mut().install(Refill), Ok(()));
    let ana = server.join("Ana");
    server.say(ana, "torch");
    server.break_block(ana, FLOOR);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:torch"));
    assert_eq!(server.block_at(FLOOR), Some("minecraft:stone"));
    server.say(ana, "stone");
    server.break_block(ana, FLOOR);
    assert_eq!(server.block_at(FLOOR), Some("minecraft:air"));
}

#[test]
fn a_block_put_back_exactly_as_it_was_belongs_to_the_map() {
    let (mut server, ana) = arena(only_placed());
    for x in 0..5 {
        for z in 0..5 {
            assert!(server.hold(ana, "dirt", 1));
            server.click_block(ana, [x, GROUND, z]);
            server.ticks(4);
        }
    }
    server.say(ana, "dirt");
    server.break_block(ana, ABOVE);
    assert_eq!(server.block_at(ABOVE), Some("minecraft:dirt"));
}
