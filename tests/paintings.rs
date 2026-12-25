use bytes::BytesMut;
use xo_gameplay::paintings;
use xo_player::{
    BlockBreak, BlockPlacement, ChatLine, Control, Decision, FIRST_PAINTING_ID,
    MAX_DROPPED_ITEMS_PER_CHUNK, MAX_PAINTINGS_PER_CHUNK, MOTIVES, Module, Modules, Motive,
    PlayerId, PlayerView, TICKS_BETWEEN_USES, Terrain, UNLOAD_INTERVAL_TICKS,
};
use xo_protocol::{AddPainting, GameMode, GamePacket};
use xo_testing::{GROUND, TestServer};

const LOW: i32 = GROUND + 1;
const SOUTH: u8 = 3;
const NORTH: u8 = 2;
const CLICKED: [i32; 3] = [2, LOW + 1, 4];
const IN_FRONT: [i32; 3] = [2, LOW + 1, 3];

struct Orders;

impl Module for Orders {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, _: PlayerId, line: &ChatLine) {
        match line.message.as_str() {
            "crowd" => {
                let sword = level.item("diamond_sword", 1).unwrap();
                for _ in 0..MAX_DROPPED_ITEMS_PER_CHUNK {
                    level.drop_item([12, LOW, 12], sword.clone());
                }
            }
            "gallery" => {
                let places = (0..16).flat_map(|x| (0..5).map(move |y| [x, LOW + y, 9]));
                let hung = places.filter_map(|place| level.hang(place, NORTH, named("Kebab")));
                assert_eq!(hung.count(), MAX_PAINTINGS_PER_CHUNK);
            }
            name => {
                level.hang(IN_FRONT, NORTH, named(name));
            }
        }
    }
}

fn named(name: &str) -> Motive {
    let mut motives = MOTIVES.into_iter();
    motives.find(|motive| motive.name == name).unwrap()
}

fn server_with(mode: GameMode, modules: &Modules) -> (TestServer, PlayerId) {
    let mut server = TestServer::with_modules(mode, modules).unwrap();
    server.start();
    let ana = server.join("Ana");
    server.tick();
    (server, ana)
}

fn gallery(mode: GameMode) -> (TestServer, PlayerId) {
    let modules = Modules::default().with(|| Orders).with(paintings::module);
    server_with(mode, &modules)
}

fn wall(server: &mut TestServer, [x, y]: [i32; 2], [to_x, to_y]: [i32; 2], block: &str) {
    server.console(&format!("fill {x} {y} 4 {to_x} {to_y} 4 {block}"));
}

fn wait(server: &mut TestServer) {
    server.ticks(u32::from(TICKS_BETWEEN_USES) + 1);
}

fn hang(server: &mut TestServer, id: PlayerId) {
    assert!(server.hold(id, "painting", 1));
    server.click_face(id, CLICKED, NORTH);
    wait(server);
}

fn only(server: &TestServer) -> Option<(u64, Motive, Vec<[i32; 3]>)> {
    let mut hung = server.level().paintings();
    let (id, painting) = hung.next()?;
    assert!(hung.next().is_none());
    Some((id, painting.motive, painting.cells().collect()))
}

fn on_floor(server: &TestServer) -> u16 {
    let items = server.level().dropped_items().iter();
    let wanted = items
        .filter(|(_, item)| server.level().item_name(item.stack()) == Some("minecraft:painting"));
    wanted.map(|(_, item)| item.stack().count).sum()
}

fn held(server: &TestServer, id: PlayerId) -> u16 {
    let held = server.player(id).unwrap().inventory().held();
    held.map_or(0, |held| held.count)
}

fn shown(packets: Vec<GamePacket>) -> Vec<AddPainting> {
    let shown = packets.into_iter().filter_map(|packet| match packet {
        GamePacket::AddPainting(painting) => Some(painting),
        _ => None,
    });
    shown.collect()
}

fn is_removed(packets: &[GamePacket], id: u64) -> bool {
    let id = i64::try_from(id).unwrap();
    packets
        .iter()
        .any(|packet| matches!(packet, GamePacket::RemoveActor(gone) if gone.unique_id == id))
}

#[test]
fn encodes_a_painting_like_gophertunnel() {
    let packet = GamePacket::AddPainting(AddPainting {
        runtime_id: 5,
        position: [1.0, 2.0, -1.0],
        direction: 2,
        motive: "Sea".to_owned(),
    });
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    let expected = [
        22, 10, 5, 0, 0, 0x80, 0x3f, 0, 0, 0, 0x40, 0, 0, 0x80, 0xbf, 4, 3, b'S', b'e', b'a',
    ];
    assert_eq!(out.to_vec(), expected);
}

#[test]
fn a_painting_is_as_large_as_its_wall() {
    for (from, to, size) in [
        ([2, LOW + 1], [2, LOW + 1], [1, 1]),
        ([2, LOW + 1], [2, LOW + 2], [1, 2]),
        ([1, LOW], [4, LOW + 3], [4, 4]),
        ([1, LOW + 1], [3, LOW + 3], [3, 3]),
    ] {
        for _ in 0..4 {
            let (mut server, ana) = gallery(GameMode::Survival);
            wall(&mut server, from, to, "stone");
            hang(&mut server, ana);
            let (_, motive, cells) = only(&server).unwrap();
            assert!([motive.width, motive.height] <= size, "{motive:?}");
            assert!(cells.contains(&IN_FRONT));
            for [x, y, z] in cells {
                assert_eq!(z, 3);
                assert_eq!(server.block_at([x, y, 4]), Some("minecraft:stone"));
            }
            assert_eq!(held(&server, ana), 0);
        }
    }
}

#[test]
fn a_painting_needs_a_side_of_a_wall_with_room() {
    let (mut server, ana) = gallery(GameMode::Survival);
    hang(&mut server, ana);
    server.click_face(ana, [2, GROUND, 2], 1);
    server.click_face(ana, CLICKED, 0);
    server.click_face(ana, CLICKED, u8::MAX);
    server.ticks(3);
    assert_eq!(only(&server), None);
    wall(&mut server, [2, LOW + 1], [2, LOW + 1], "stone");
    hang(&mut server, ana);
    assert!(only(&server).is_some());
    let left = held(&server, ana);
    server.click_face(ana, CLICKED, NORTH);
    wait(&mut server);
    assert!(only(&server).is_some());
    assert_eq!(held(&server, ana), left);
}

#[test]
fn everyone_sees_the_painting_in_the_same_place() {
    let (mut server, ana) = gallery(GameMode::Survival);
    let leo = server.join("Leo");
    server.ticks(5);
    wall(&mut server, [0, LOW], [4, LOW + 3], "stone");
    server.packets(ana);
    server.packets(leo);
    server.say(ana, "Skeleton");
    server.ticks(2);
    let mia = server.join("Mia");
    server.ticks(20);
    for viewer in [ana, leo, mia] {
        let paintings = shown(server.packets(viewer));
        assert_eq!(paintings.len(), 1);
        let painting = &paintings[0];
        assert_eq!(painting.motive, "Skeleton");
        assert_eq!(painting.direction, 2);
        assert_eq!(painting.position, [2.0, 65.5, 3.968_75]);
    }
}

#[test]
fn a_blow_takes_one_painting_and_drops_it_once() {
    let (mut server, ana) = gallery(GameMode::Survival);
    let leo = server.join("Leo");
    server.ticks(5);
    wall(&mut server, [2, LOW + 1], [2, LOW + 1], "stone");
    hang(&mut server, ana);
    server.ticks(20);
    let (id, ..) = only(&server).unwrap();
    server.packets(leo);
    server.attack(ana, id);
    server.attack(leo, id);
    server.tick();
    assert_eq!(only(&server), None);
    assert_eq!(on_floor(&server), 1);
    server.ticks(2);
    assert!(is_removed(&server.packets(leo), id));
    server.attack(ana, id);
    server.attack(ana, FIRST_PAINTING_ID + 900);
    server.tick();
    assert_eq!(on_floor(&server), 1);
}

#[test]
fn far_players_visitors_and_creative_players() {
    let (mut server, ana) = gallery(GameMode::Creative);
    wall(&mut server, [2, LOW + 1], [2, LOW + 1], "stone");
    assert!(server.hold(ana, "painting", 1));
    server.console("tp Ana 30 64 30");
    server.input(ana, |_| {});
    server.click_face(ana, CLICKED, NORTH);
    wait(&mut server);
    assert_eq!(only(&server), None);
    server.console("tp Ana 0 64 0");
    server.input(ana, |_| {});
    server.click_face(ana, CLICKED, NORTH);
    wait(&mut server);
    assert_eq!(held(&server, ana), 1);
    let (id, ..) = only(&server).unwrap();
    server.console("tp Ana 30 64 30");
    server.input(ana, |_| {});
    server.ticks(20);
    server.attack(ana, id);
    server.tick();
    assert!(only(&server).is_some());
    server.console("tp Ana 0 64 0");
    server.input(ana, |_| {});
    for (mode, stays) in [
        ("adventure", true),
        ("spectator", true),
        ("creative", false),
    ] {
        server.console(&format!("gamemode {mode} Ana"));
        server.ticks(20);
        server.attack(ana, id);
        server.tick();
        assert_eq!(only(&server).is_some(), stays, "{mode}");
    }
    assert_eq!(on_floor(&server), 0);
}

struct Museum {
    is_open: bool,
}

impl Module for Museum {
    type Player = ();

    fn may_place(
        &mut self,
        _: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        placed: &BlockPlacement,
    ) -> Decision {
        if self.is_open || placed.position[0] < 3 {
            Decision::Allow
        } else {
            Decision::Refuse(String::new())
        }
    }

    fn may_break(
        &mut self,
        _: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        _: &mut BlockBreak,
    ) -> Decision {
        Decision::Refuse(String::new())
    }
}

#[test]
fn protection_covers_every_part_of_a_painting() {
    for is_open in [true, false] {
        let modules = Modules::default()
            .with(move || Museum { is_open })
            .with(paintings::module);
        let (mut server, ana) = server_with(GameMode::Survival, &modules);
        wall(&mut server, [1, LOW], [4, LOW + 3], "stone");
        server.walk_to(ana, [2.5, 64.0, 0.5]);
        hang(&mut server, ana);
        assert_eq!(only(&server).is_some(), is_open);
        assert_eq!(held(&server, ana), u16::from(!is_open));
        if let Some((id, ..)) = only(&server) {
            server.ticks(20);
            server.attack(ana, id);
            server.tick();
            assert!(only(&server).is_some());
        }
    }
}

#[test]
fn a_painting_falls_with_its_wall_or_when_something_takes_its_place() {
    for change in [
        "fill 4 67 4 4 67 4 air",
        "fill 1 64 3 1 64 3 stone",
        "fill 0 64 4 5 67 4 air",
    ] {
        let (mut server, ana) = gallery(GameMode::Survival);
        wall(&mut server, [0, LOW], [5, LOW + 3], "stone");
        server.say(ana, "Pointer");
        server.ticks(2);
        let (_, _, cells) = only(&server).unwrap();
        assert_eq!(cells.len(), 16);
        assert!(cells.contains(&[1, LOW, 3]) || cells.contains(&[4, LOW, 3]));
        server.console("fill 5 64 4 5 64 4 dirt");
        server.ticks(2);
        assert!(only(&server).is_some());
        server.console(change);
        server.ticks(2);
        let is_hit = change != "fill 4 67 4 4 67 4 air" || cells.contains(&[4, 67, 3]);
        assert_eq!(only(&server).is_none(), is_hit, "{change} {cells:?}");
        assert_eq!(on_floor(&server), u16::from(is_hit));
    }
}

#[test]
fn a_chunk_holds_a_limited_number_of_paintings() {
    let (mut server, ana) = gallery(GameMode::Survival);
    server.console("fill 0 64 10 15 68 10 stone");
    server.say(ana, "gallery");
    server.ticks(2);
    assert_eq!(server.level().paintings().count(), MAX_PAINTINGS_PER_CHUNK);
}

#[test]
fn a_crowded_chunk_keeps_the_painting_on_the_wall() {
    let (mut server, ana) = gallery(GameMode::Survival);
    wall(&mut server, [2, LOW + 1], [2, LOW + 1], "stone");
    hang(&mut server, ana);
    server.say(ana, "crowd");
    server.ticks(20);
    let (id, ..) = only(&server).unwrap();
    server.attack(ana, id);
    server.tick();
    assert!(only(&server).is_some());
}

#[test]
fn a_painting_comes_back_from_the_disk_once() {
    let (mut server, ana) = gallery(GameMode::Survival);
    wall(&mut server, [0, LOW], [5, LOW + 3], "stone");
    server.say(ana, "DonkeyKong");
    server.ticks(2);
    let (_, motive, cells) = only(&server).unwrap();
    for _ in 0..2 {
        server.console("tp Ana 3000 64 3000");
        for _ in 0..UNLOAD_INTERVAL_TICKS * 3 {
            server.input(ana, |_| {});
            server.tick();
            server.save();
        }
        assert_eq!(only(&server), None);
        server.packets(ana);
        server.console("tp Ana 0 64 0");
        for _ in 0..20 {
            server.input(ana, |_| {});
            server.tick();
        }
        let (_, same, places) = only(&server).unwrap();
        assert_eq!((same, &places), (motive, &cells));
        assert_eq!(shown(server.packets(ana)).len(), 1);
    }
    let (id, ..) = only(&server).unwrap();
    server.ticks(20);
    server.attack(ana, id);
    server.tick();
    server.console("tp Ana 3000 64 3000");
    for _ in 0..UNLOAD_INTERVAL_TICKS * 3 {
        server.input(ana, |_| {});
        server.tick();
        server.save();
    }
    server.console("tp Ana 0 64 0");
    server.ticks(20);
    assert_eq!(server.block_at([2, LOW, 4]), Some("minecraft:stone"));
    assert_eq!(only(&server), None);
}

#[test]
fn every_side_covers_the_wall_that_was_clicked() {
    let (mut server, _) = gallery(GameMode::Survival);
    server.console("fill 0 70 0 12 82 12 stone");
    for face in 2..=5 {
        let place = match face {
            NORTH => [6, 76, -1],
            SOUTH => [6, 76, 13],
            4 => [-1, 76, 6],
            _ => [13, 76, 6],
        };
        for motive in MOTIVES {
            let painting = server.level().painting_at(place, face, motive).unwrap();
            let cells: Vec<[i32; 3]> = painting.cells().collect();
            assert!(cells.contains(&place));
            let area = usize::from(motive.width) * usize::from(motive.height);
            assert_eq!(cells.len(), area);
        }
    }
    let edge = [i32::MAX, i32::MIN, i32::MAX];
    for face in [0, 1, 2, 3, 4, 5, 6, u8::MAX] {
        for motive in MOTIVES {
            assert_eq!(server.level().painting_at(edge, face, motive), None);
        }
    }
}
