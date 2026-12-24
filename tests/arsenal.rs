use xo_player::{Effect, PlaySession, PlayerId};
use xo_protocol::{GameMode, GamePacket, InventoryTransaction};
use xo_testing::{SPAWN, TestServer};

const SNOWBALL: u8 = 0;
const PEARL: u8 = 1;
const BOW: u8 = 2;
const FIREBALL: u8 = 3;
const APPLE: u8 = 4;
const ARROWS: usize = 5;

fn range() -> (TestServer, PlayerId, PlayerId) {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert_eq!(server.level_mut().install(arsenal::module()), Ok(()));
    let (ana, leo) = (server.join("Ana"), server.join("Leo"));
    server.ticks(100);
    let [x, y, z] = SPAWN;
    for step in 1..=20_u8 {
        server.walk_to(leo, [x, y, z + 0.25 * f32::from(step)]);
        server.tick();
    }
    assert!(server.run(ana, "/arsenal").is_empty());
    server.packets(leo);
    (server, ana, leo)
}

fn count(server: &TestServer, id: PlayerId, slot: usize) -> u16 {
    let inventory = server.player(id).map(PlaySession::inventory);
    let item = inventory.and_then(|inventory| inventory.slot(slot));
    item.map_or(0, |item| item.count)
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(0.0, PlaySession::health)
}

fn is_pushed(server: &mut TestServer, id: PlayerId) -> bool {
    let packets = server.packets(id);
    let mut packets = packets.iter();
    packets.any(|packet| {
        matches!(packet, GamePacket::SetActorMotion(motion)
            if motion.runtime_id == id && motion.velocity[2] > 0.0)
    })
}

fn throw(server: &mut TestServer, id: PlayerId, slot: u8) {
    server.select(id, slot);
    server.tick();
    server.click_air(id);
    server.ticks(20);
}

#[test]
fn a_snowball_pushes_without_hurting() {
    let (mut server, ana, leo) = range();
    let before = health(&server, leo);
    throw(&mut server, ana, SNOWBALL);
    assert_eq!(count(&server, ana, usize::from(SNOWBALL)), 15);
    assert!(is_pushed(&mut server, leo));
    assert!((health(&server, leo) - before).abs() < f32::EPSILON);
}

#[test]
fn a_pearl_takes_its_thrower_away_and_has_to_cool_down() {
    let (mut server, ana, _) = range();
    server.input(ana, |input| input.yaw = 180.0);
    throw(&mut server, ana, PEARL);
    server.ticks(20);
    let place = server.player(ana).map(PlaySession::position);
    assert!(
        place.is_some_and(|[_, _, z]| z < SPAWN[2] - 8.0),
        "{place:?}"
    );
    assert_eq!(count(&server, ana, usize::from(PEARL)), 15);
    throw(&mut server, ana, PEARL);
    assert_eq!(count(&server, ana, usize::from(PEARL)), 15);
    throw(&mut server, ana, PEARL);
    assert_eq!(count(&server, ana, usize::from(PEARL)), 14);
}

#[test]
fn a_drawn_bow_spends_an_arrow_and_hurts() {
    let (mut server, ana, leo) = range();
    let before = health(&server, leo);
    throw(&mut server, ana, BOW);
    server.send(
        ana,
        GamePacket::InventoryTransaction(InventoryTransaction::ReleaseItem),
    );
    server.ticks(10);
    assert_eq!(count(&server, ana, ARROWS), 63);
    assert!(health(&server, leo) <= before - 5.0);
}

#[test]
fn a_fireball_bursts_and_pushes_the_players_around() {
    let (mut server, ana, leo) = range();
    let before = health(&server, leo);
    throw(&mut server, ana, FIREBALL);
    assert!(health(&server, leo) < before);
    assert!(is_pushed(&mut server, leo));
    assert_eq!(server.block_at([0, 63, 5]), Some("minecraft:stone"));
}

#[test]
fn a_golden_apple_heals() {
    let (mut server, ana, _) = range();
    throw(&mut server, ana, APPLE);
    server.ticks(12);
    server.click_air(ana);
    server.tick();
    assert_eq!(count(&server, ana, usize::from(APPLE)), 7);
    let level = server.player(ana);
    let level = level.map(|player| player.effect_level(Effect::Regeneration));
    assert_eq!(level, Some(2));
}
