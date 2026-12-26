use xo_gameplay::beds;
use xo_nbt::NbtTag;
use xo_player::{
    Combat, Control, Decision, Module, Modules, PlayerId, PlayerView, TICKS_BETWEEN_USES, Terrain,
    UNLOAD_INTERVAL_TICKS, Zone, ZoneRules, Zones,
};
use xo_protocol::{
    ANIMATE_WAKE_UP, ActorMetadata, BlockAction, GameMode, GamePacket, INPUT_START_SNEAKING,
    ItemStack, METADATA_BED_POSITION, METADATA_PLAYER_FLAGS, MetadataValue,
    PLAYER_ACTION_STOP_SLEEPING, PlayerAction,
};
use xo_testing::{GROUND, SPAWN, TestServer, catalog};

const FOOT: [i32; 3] = [2, GROUND + 1, 1];
const HEAD: [i32; 3] = [2, GROUND + 1, 2];
const RED: u32 = 14;
const NIGHT: i64 = 14_000;
const SKIPPING: u32 = 100;

struct Gift;

impl Module for Gift {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_daylight_cycle(true);
        level.set_combat(Combat::default());
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if let Some(mut player) = level.player(id) {
            player.set_item(0, Some(red_bed()));
        }
    }
}

fn red_bed() -> ItemStack {
    let bed = catalog().unwrap().creative.items.iter().find(|entry| {
        let mut items = catalog().unwrap().items.iter();
        entry.item.metadata == RED
            && items.any(|item| {
                item.name == "minecraft:bed" && i32::from(item.runtime_id) == entry.item.network_id
            })
    });
    bed.unwrap().item.clone()
}

fn server() -> TestServer {
    let modules = Modules::default().with(|| Gift).with(beds::module);
    let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
    server.start();
    server
}

fn with_bed() -> (TestServer, PlayerId) {
    let mut server = server();
    let ana = server.join("Ana");
    server.tick();
    server.select(ana, 0);
    server.click_block(ana, [2, GROUND, 1]);
    server.ticks(u32::from(TICKS_BETWEEN_USES) + 1);
    server.packets(ana);
    (server, ana)
}

fn at_night() -> (TestServer, PlayerId) {
    let (mut server, ana) = with_bed();
    server.console(&format!("time set {NIGHT}"));
    server.packets(ana);
    (server, ana)
}

fn click_bed(server: &mut TestServer, id: PlayerId, position: [i32; 3]) {
    server.click_block(id, position);
    server.ticks(u32::from(TICKS_BETWEEN_USES) + 1);
}

fn bed_of(server: &TestServer, id: PlayerId) -> Option<[i32; 3]> {
    server.player(id).unwrap().bed()
}

fn place_of(server: &TestServer, id: PlayerId) -> [f32; 3] {
    server.player(id).unwrap().position()
}

fn colour_at(server: &TestServer, position: [i32; 3]) -> Option<i8> {
    let data = server.level().world().block_data(position)?;
    data.get("color").and_then(NbtTag::as_i8)
}

fn sleeping_data(packets: &[GamePacket], id: PlayerId) -> Vec<&ActorMetadata> {
    let data = packets.iter().filter_map(|packet| match packet {
        GamePacket::SetActorData(data) if data.runtime_id == id => Some(&data.metadata),
        GamePacket::AddPlayer(player) if player.runtime_id == id => Some(&player.metadata),
        _ => None,
    });
    data.filter(|data| data.0.contains_key(&METADATA_BED_POSITION))
        .collect()
}

fn wakes(packets: &[GamePacket], id: PlayerId) -> bool {
    packets.iter().any(|packet| {
        matches!(packet, GamePacket::Animate(animate)
            if animate.runtime_id == id && animate.action == ANIMATE_WAKE_UP)
    })
}

#[test]
fn a_bed_is_placed_whole_with_its_colour() {
    let (server, ana) = with_bed();
    for half in [FOOT, HEAD] {
        assert_eq!(server.block_at(half), Some("minecraft:bed"));
        assert_eq!(colour_at(&server, half), Some(14));
    }
    let bed = server.level().bed(FOOT).unwrap();
    assert_eq!((bed.head, bed.foot), (HEAD, FOOT));
    assert_eq!(server.level().bed(HEAD), Some(bed));
    assert!(!bed.is_blocked);
    let held = server.player(ana).unwrap().inventory().slot(0).cloned();
    assert_eq!(held.filter(|held| held.count > 0), None);
}

#[test]
fn a_bed_needs_room_and_floor_for_both_halves() {
    for (block, position) in [("stone", HEAD), ("air", [2, GROUND, 2])] {
        let mut server = server();
        let ana = server.join("Ana");
        server.tick();
        let [x, y, z] = position;
        server.console(&format!("fill {x} {y} {z} {x} {y} {z} {block}"));
        server.select(ana, 0);
        server.click_block(ana, [2, GROUND, 1]);
        assert_eq!(server.block_at(FOOT), Some("minecraft:air"));
        assert!(server.player(ana).unwrap().inventory().slot(0).is_some());
    }
}

#[test]
fn a_protected_half_refuses_the_whole_bed() {
    let zones = || Zones::default().with(Zone::between(HEAD, HEAD), ZoneRules::protected());
    let modules = Modules::default().with(|| Gift).with(zones);
    let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
    server.start();
    let ana = server.join("Ana");
    server.tick();
    server.select(ana, 0);
    server.click_block(ana, [2, GROUND, 1]);
    assert_eq!(server.block_at(FOOT), Some("minecraft:air"));
    assert_eq!(server.block_at(HEAD), Some("minecraft:air"));
}

#[test]
fn both_halves_break_and_drop_one_bed_of_the_same_colour() {
    for half in [FOOT, HEAD] {
        let (mut server, ana) = with_bed();
        server.console("effect Ana haste 100 255");
        server.break_block(ana, half);
        for _ in 0..40 {
            server.input(ana, |_| {});
            server.tick();
        }
        server.input(ana, |input| {
            input.block_actions.push(BlockAction {
                action: 26,
                position: half,
                face: 1,
            });
        });
        assert_eq!(server.block_at(FOOT), Some("minecraft:air"));
        assert_eq!(server.block_at(HEAD), Some("minecraft:air"));
        let on_floor = server.level().dropped_items().iter();
        let on_floor = on_floor.map(|(_, item)| item.stack().clone());
        let held = server.player(ana).unwrap().inventory().items().slots;
        let beds: Vec<ItemStack> = on_floor
            .chain(held.into_iter().flatten())
            .filter(|stack| stack.network_id == red_bed().network_id)
            .collect();
        assert_eq!(beds.len(), 1);
        assert_eq!((beds[0].count, beds[0].metadata), (1, RED));
    }
}

#[test]
fn sleeping_waits_for_the_night_or_a_storm() {
    let (mut server, ana) = with_bed();
    click_bed(&mut server, ana, FOOT);
    assert_eq!(bed_of(&server, ana), None);
    assert_eq!(
        server.messages(ana),
        ["%tile.bed.respawnSet|", "%tile.bed.noSleep|"].map(|line| line.trim_end_matches('|'))
    );
    server.console("weather thunder");
    click_bed(&mut server, ana, FOOT);
    assert_eq!(bed_of(&server, ana), Some(HEAD));
    server.console("weather clear");
    server.tick();
    assert_eq!(bed_of(&server, ana), None);
}

#[test]
fn everyone_sees_who_sleeps_and_who_wakes() {
    let (mut server, ana) = at_night();
    let leo = server.join("Leo");
    server.ticks(5);
    server.packets(leo);
    server.packets(ana);
    click_bed(&mut server, ana, FOOT);
    assert_eq!(bed_of(&server, ana), Some(HEAD));
    assert_eq!(server.level().bed(FOOT).unwrap().sleeper, Some(ana));
    for viewer in [ana, leo] {
        let packets = server.packets(viewer);
        let data = sleeping_data(&packets, ana);
        let shown = data.last().unwrap();
        let position = MetadataValue::BlockPosition(HEAD);
        assert_eq!(shown.0.get(&METADATA_BED_POSITION), Some(&position));
        let flags = MetadataValue::Byte(2);
        assert_eq!(shown.0.get(&METADATA_PLAYER_FLAGS), Some(&flags));
    }
    let mia = server.join("Mia");
    server.ticks(5);
    assert!(!sleeping_data(&server.packets(mia), ana).is_empty());

    server.send(
        ana,
        GamePacket::PlayerAction(PlayerAction {
            runtime_id: ana,
            action: PLAYER_ACTION_STOP_SLEEPING,
        }),
    );
    server.tick();
    assert_eq!(bed_of(&server, ana), None);
    for viewer in [ana, leo, mia] {
        assert!(wakes(&server.packets(viewer), ana));
    }
    let [x, y, z] = place_of(&server, ana);
    assert_eq!(y, SPAWN[1]);
    let cell = [x, y, z].map(|axis| axis.floor() as i32);
    assert_eq!(server.block_at(cell), Some("minecraft:air"));
}

#[test]
fn a_low_ceiling_does_not_hurt_who_sleeps_under_it() {
    let modules = Modules::default().with(|| Gift).with(beds::module);
    let modules = modules.with(xo_gameplay::hazards::module);
    let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
    server.start();
    let ana = server.join("Ana");
    let _awake = server.join("Leo");
    server.tick();
    server.select(ana, 0);
    server.click_block(ana, [2, GROUND, 1]);
    server.ticks(u32::from(TICKS_BETWEEN_USES) + 1);
    server.console(&format!("time set {NIGHT}"));
    let [x, y, z] = HEAD;
    server.console(&format!("fill {x} {0} {z} {x} {0} {z} stone", y + 2));
    click_bed(&mut server, ana, FOOT);
    server.ticks(30);
    assert_eq!(server.player(ana).unwrap().health(), 20.0);
    assert_eq!(bed_of(&server, ana), Some(HEAD));
}

#[test]
fn a_taken_blocked_or_far_bed_is_refused() {
    let (mut server, ana) = at_night();
    let leo = server.join("Leo");
    server.ticks(5);
    click_bed(&mut server, ana, FOOT);
    server.messages(leo);
    click_bed(&mut server, leo, HEAD);
    assert_eq!(bed_of(&server, leo), None);
    let lines = server.messages(leo);
    assert_eq!(lines.last().unwrap(), "%tile.bed.occupied");
    server.leave(ana);
    server.tick();
    assert_eq!(server.level().bed(FOOT).unwrap().sleeper, None);

    server.messages(leo);
    let [x, y, z] = HEAD;
    server.console(&format!("fill {x} {0} {z} {x} {0} {z} stone", y + 1));
    click_bed(&mut server, leo, FOOT);
    assert_eq!(server.messages(leo).last().unwrap(), "%tile.bed.obstructed");
    server.console(&format!("fill {x} {0} {z} {x} {0} {z} air", y + 1));

    server.walk_to(leo, [2.5, SPAWN[1], -2.5]);
    click_bed(&mut server, leo, FOOT);
    assert_eq!(server.messages(leo).last().unwrap(), "%tile.bed.tooFar");
    assert_eq!(bed_of(&server, leo), None);

    server.console("tp Leo 40 64 40");
    server.input(leo, |_| {});
    server.messages(leo);
    click_bed(&mut server, leo, FOOT);
    assert!(server.messages(leo).is_empty());
    assert_eq!(bed_of(&server, leo), None);
}

struct Closed;

impl Module for Closed {
    type Player = ();

    fn may_use(&mut self, _: &mut PlayerView<'_, ()>, _: &Terrain<'_>, _: [i32; 3]) -> Decision {
        Decision::Refuse(String::new())
    }
}

#[test]
fn a_protected_bed_cannot_be_used() {
    let modules = Modules::default()
        .with(|| Gift)
        .with(|| Closed)
        .with(beds::module);
    let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
    server.start();
    let ana = server.join("Ana");
    server.tick();
    server.select(ana, 0);
    server.click_block(ana, [2, GROUND, 1]);
    server.ticks(10);
    server.console(&format!("time set {NIGHT}"));
    assert_eq!(server.block_at(HEAD), Some("minecraft:bed"));
    click_bed(&mut server, ana, FOOT);
    assert_eq!(bed_of(&server, ana), None);
}

#[test]
fn a_sleeper_cannot_walk_away_and_wakes_when_the_bed_breaks() {
    let (mut server, ana) = at_night();
    click_bed(&mut server, ana, FOOT);
    let lying = place_of(&server, ana);
    server.walk_to(ana, [6.0, 64.0, 6.0]);
    server.press(ana, INPUT_START_SNEAKING);
    assert_eq!(place_of(&server, ana), lying);
    let [x, y, z] = HEAD;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} air"));
    server.tick();
    assert_eq!(bed_of(&server, ana), None);
}

struct Frozen;

impl Module for Frozen {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_daylight_cycle(false);
    }
}

#[test]
fn a_stopped_hour_stays_and_sleepers_wake() {
    let modules = Modules::default()
        .with(|| Gift)
        .with(|| Frozen)
        .with(beds::module);
    let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
    server.start();
    let ana = server.join("Ana");
    server.tick();
    server.select(ana, 0);
    server.click_block(ana, [2, GROUND, 1]);
    server.ticks(10);
    server.console(&format!("time set {NIGHT}"));
    click_bed(&mut server, ana, FOOT);
    assert_eq!(bed_of(&server, ana), Some(HEAD));
    server.ticks(SKIPPING + 1);
    assert_eq!(bed_of(&server, ana), None);
    assert_eq!(server.level().time(), NIGHT);
}

#[test]
fn a_sleeper_neither_hits_nor_changes_blocks() {
    let (mut server, ana) = at_night();
    let leo = server.join("Leo");
    server.ticks(30);
    click_bed(&mut server, ana, FOOT);
    let floor = [3, GROUND, 2];
    let before = server.block_at(floor).map(str::to_owned);
    for mode in ["creative", "survival"] {
        server.console(&format!("gamemode {mode} Ana"));
        assert_eq!(bed_of(&server, ana), Some(HEAD));
        let health = server.player(leo).unwrap().health();
        server.attack(ana, leo);
        server.break_block(ana, floor);
        server.tick();
        assert_eq!(server.player(leo).unwrap().health(), health);
        assert_eq!(server.block_at(floor).map(str::to_owned), before);
    }
    server.send(
        ana,
        GamePacket::PlayerAction(PlayerAction {
            runtime_id: ana,
            action: PLAYER_ACTION_STOP_SLEEPING,
        }),
    );
    assert_eq!(bed_of(&server, ana), None);
    server.console("gamemode creative Ana");
    server.break_block(ana, floor);
    server.attack(ana, leo);
    server.tick();
    assert_ne!(server.block_at(floor).map(str::to_owned), before);
    assert!(server.player(leo).unwrap().health() < 20.0);
}

#[test]
fn a_blow_wakes_a_sleeper() {
    let (mut server, ana) = at_night();
    click_bed(&mut server, ana, FOOT);
    let leo = server.join("Leo");
    server.ticks(30);
    server.attack(leo, ana);
    server.tick();
    assert_eq!(bed_of(&server, ana), None);
}

#[test]
fn the_night_passes_when_everyone_sleeps() {
    let (mut server, ana) = at_night();
    server.console("weather rain");
    let leo = server.join("Leo");
    server.ticks(5);
    click_bed(&mut server, ana, FOOT);
    server.ticks(SKIPPING * 2);
    assert_eq!(bed_of(&server, ana), Some(HEAD));
    assert!(server.level().time() < 24_000);

    server.console("gamemode spectator Leo");
    server.ticks(SKIPPING + 2);
    assert_eq!(bed_of(&server, ana), None);
    let time = server.level().time();
    assert!((24_000..24_100).contains(&time), "{time}");
    assert_eq!(server.level().weather(), xo_player::Weather::Clear);
    assert!(server.player(leo).is_some());
}

fn die_and_return(server: &mut TestServer, id: PlayerId) {
    server.console("kill Ana");
    server.tick();
    server.messages(id);
    server.respawn(id);
}

#[test]
fn a_player_returns_beside_the_bed_or_to_the_spawn_without_it() {
    let (mut server, ana) = with_bed();
    click_bed(&mut server, ana, FOOT);
    server.console("tp Ana 10 64 10");
    server.input(ana, |_| {});
    die_and_return(&mut server, ana);
    let [x, y, z] = place_of(&server, ana);
    let near = (x - 2.5).abs() <= 1.0 && (z - 2.0).abs() <= 1.5;
    assert!(near && y == SPAWN[1], "{:?}", [x, y, z]);
    assert!(server.messages(ana).is_empty());

    let [x, y, z] = FOOT;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} air"));
    die_and_return(&mut server, ana);
    assert_eq!(place_of(&server, ana), SPAWN);
    assert_eq!(server.messages(ana), ["%tile.bed.notValid"]);
    die_and_return(&mut server, ana);
    assert_eq!(place_of(&server, ana), SPAWN);
    assert!(server.messages(ana).is_empty());
}

#[test]
fn a_bed_broken_while_nobody_was_near_is_noticed_after_returning() {
    for is_broken in [false, true] {
        let (mut server, ana) = with_bed();
        click_bed(&mut server, ana, FOOT);
        if is_broken {
            let [x, y, z] = HEAD;
            server.console(&format!("fill {x} {y} {z} {x} {y} {z} air"));
        }
        server.console("tp Ana 3000 64 3000");
        for _ in 0..UNLOAD_INTERVAL_TICKS * 3 {
            server.input(ana, |_| {});
            server.tick();
            server.save();
        }
        assert_eq!(server.block_at(FOOT), None);
        die_and_return(&mut server, ana);
        server.ticks(20);
        let [x, _, z] = place_of(&server, ana);
        let is_home = (x - 2.5).abs() <= 1.0 && (z - 2.0).abs() <= 1.5;
        assert_eq!(is_home, !is_broken, "{x} {z}");
        let lines = server.messages(ana);
        assert_eq!(lines.contains(&"%tile.bed.notValid".to_owned()), is_broken);
    }
}

#[test]
fn a_walled_bed_is_no_place_to_return_to() {
    let (mut server, ana) = with_bed();
    click_bed(&mut server, ana, FOOT);
    server.console("tp Ana 10 64 10");
    server.input(ana, |_| {});
    server.console("fill 1 65 0 3 66 3 stone");
    server.console("fill 1 63 0 3 64 0 stone");
    server.console("fill 1 63 3 3 64 3 stone");
    server.console("fill 1 63 1 1 64 2 stone");
    server.console("fill 3 63 1 3 64 2 stone");
    server.console("fill 1 60 0 3 62 3 stone");
    assert!(server.level().bed(FOOT).unwrap().is_blocked);
    die_and_return(&mut server, ana);
    assert_eq!(place_of(&server, ana), SPAWN);
    assert_eq!(server.messages(ana), ["%tile.bed.notValid"]);
}

#[test]
fn the_bed_and_the_home_survive_a_restart() {
    let (mut server, ana) = with_bed();
    click_bed(&mut server, ana, FOOT);
    let account = server.level().profile(ana).unwrap().account();
    server.leave(ana);
    server.save();
    let record = server.stored(&account).unwrap().clone();
    assert_eq!(record.home.as_ref().unwrap().bed, Some(HEAD));
    let bytes = record.to_disk(catalog().unwrap()).unwrap();
    let read = xo_player::PlayerRecord::from_disk(&bytes, catalog().unwrap());
    assert_eq!(read.unwrap().home, record.home);
}
