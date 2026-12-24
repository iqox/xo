use xo_player::{
    Combat, Control, Level, MAX_PUPPETS, Module, PlayerId, PlayerProfile, Puppet, PuppetError,
    Steering, Zone,
};
use xo_protocol::{GameMode, GamePacket, PlayerList, Skin, Text};
use xo_testing::{SPAWN, TestServer};

type Act = fn(&mut Control<'_, Driver>, PlayerId, u64);

struct Driver {
    puppet: Puppet,
    act: Act,
    id: PlayerId,
    age: u64,
    swings: u32,
}

impl Module for Driver {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default().instant_respawn(true));
        self.id = level.add_puppet(self.puppet.clone()).unwrap_or_default();
    }

    fn swung(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if id == self.id {
            self.swings += 1;
            level.broadcast(format!("swing {}", self.swings));
        }
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        self.age += 1;
        (self.act)(level, self.id, self.age);
    }
}

fn puppet() -> Puppet {
    Puppet::new("Bot", Skin::default()).at(SPAWN)
}

fn server(puppet: Puppet, act: Act) -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let driver = Driver {
        puppet,
        act,
        id: 0,
        age: 0,
        swings: 0,
    };
    assert_eq!(server.level_mut().install(driver), Ok(()));
    server.start();
    let id = xo_player::FIRST_PUPPET_ID;
    assert!(server.player(id).is_some());
    (server, id)
}

fn works(server: &mut TestServer) {
    assert!(!server.level_mut().take_stop(), "the module failed");
}

fn place(server: &TestServer, id: PlayerId) -> [f32; 3] {
    server
        .player(id)
        .map_or([0.0; 3], |player| player.position())
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(-1.0, |player| player.health())
}

fn ahead() -> Steering {
    Steering {
        forward: 1.0,
        ..Steering::default()
    }
}

fn rest(_: &mut Control<'_, Driver>, _: PlayerId, _: u64) {}

const IDLE: u64 = 5;

fn dance(level: &mut Control<'_, Driver>, id: PlayerId, age: u64) {
    let tick = age.saturating_sub(IDLE);
    let mut steering = Steering {
        yaw: 30.0,
        ..Steering::default()
    };
    match tick {
        0 => {}
        1..=25 => {
            steering.forward = 1.0;
            steering.sprint = true;
            steering.jump = tick == 10;
        }
        26..=50 => {
            steering.forward = 1.0;
            steering.sideways = 1.0;
            steering.sprint = true;
        }
        51..=65 => {
            steering.forward = -1.0;
            steering.yaw = -100.0;
        }
        _ => steering.yaw = -100.0,
    }
    assert!(level.steer(id, steering));
    if matches!(tick, 30 | 40)
        && let Some(mut player) = level.player(id)
    {
        player.push([0.3, 0.4, -0.1]);
    }
}

#[test]
fn it_moves_as_a_player_of_the_game_does() {
    let expected = [
        (5, [-0.0410, 0.0000, 1.4370]),
        (10, [-0.8347, 0.4200, 2.8118]),
        (11, [-0.9785, 0.7532, 3.0609]),
        (15, [-1.5518, 1.2522, 4.0538]),
        (20, [-2.2653, 0.1213, 5.2896]),
        (25, [-3.0753, 0.0000, 6.6926]),
        (30, [-2.9600, 0.0000, 8.0542]),
        (32, [-2.4374, 0.7136, 8.1189]),
        (35, [-1.9287, 1.1531, 8.3581]),
        (40, [-1.2279, 0.3123, 9.0659]),
        (45, [0.1149, 1.4654, 8.9826]),
        (50, [1.0934, 0.6245, 9.4552]),
        (55, [1.0960, 0.0000, 9.9498]),
        (60, [0.1060, 0.0000, 10.1650]),
        (65, [-0.9533, 0.0000, 10.3538]),
        (70, [-1.1964, 0.0000, 10.3967]),
        (80, [-1.2088, 0.0000, 10.3989]),
    ];
    let (mut server, id) = server(puppet(), dance);
    server.ticks(5);
    let mut tick = 0;
    for (next, [x, y, z]) in expected {
        while tick < next {
            server.tick();
            tick += 1;
        }
        let found = place(&server, id);
        let wanted = [x, y + SPAWN[1], z];
        let is_near = found
            .iter()
            .zip(wanted)
            .all(|(one, other)| (one - other).abs() < 0.002);
        assert!(is_near, "tick {tick}: {found:?} instead of {wanted:?}");
    }
    works(&mut server);
}

fn hunt(level: &mut Control<'_, Driver>, id: PlayerId, _: u64) {
    level.steer(id, Steering::default());
    level.click(id);
}

fn meet(server: &mut TestServer, z: f32) -> PlayerId {
    let ana = server.join("Ana");
    server.walk_to(ana, [0.5, SPAWN[1], z]);
    server.ticks(12);
    ana
}

#[test]
fn it_hits_only_what_it_looks_at_within_reach() {
    let (mut near, id) = server(puppet(), hunt);
    let ana = meet(&mut near, 3.0);
    assert!(health(&near, ana) < 20.0);
    assert_eq!(health(&near, id), 20.0);
    for z in [4.2, -2.0] {
        let (mut far, _) = server(puppet(), hunt);
        let ana = meet(&mut far, z);
        assert_eq!(health(&far, ana), 20.0);
        far.packets(ana);
        far.tick();
        assert!(format!("{:?}", far.packets(ana)).contains("Animate("));
    }
}

fn hunt_behind_a_wall(level: &mut Control<'_, Driver>, id: PlayerId, age: u64) {
    if age == IDLE
        && let Some(stone) = level.block("stone")
    {
        let wall = Zone::between([0, 64, 1], [0, 66, 1]);
        assert_eq!(level.fill(wall, stone), Ok(()));
    }
    hunt(level, id, age);
}

#[test]
fn it_does_not_hit_through_walls() {
    let (mut open, _) = server(puppet(), hunt);
    let ana = meet(&mut open, 2.8);
    assert!(health(&open, ana) < 20.0);
    let (mut walled, _) = server(puppet(), hunt_behind_a_wall);
    walled.ticks(5);
    assert_eq!(walled.block_at([0, 65, 1]), Some("minecraft:stone"));
    let ana = meet(&mut walled, 2.8);
    assert_eq!(health(&walled, ana), 20.0);
    works(&mut walled);
}

#[test]
fn it_flies_away_when_hit_and_answers_after_its_delay() {
    for delay in [0, 3] {
        let (mut server, id) = server(puppet().delay(delay), rest);
        let ana = meet(&mut server, 2.5);
        server.attack(ana, id);
        assert!(health(&server, id) < 20.0);
        for _ in 0..delay {
            server.tick();
            assert_eq!(place(&server, id), SPAWN);
        }
        server.tick();
        let [_, y, z] = place(&server, id);
        assert!(y > SPAWN[1] + 0.3 && z < 0.2);
        let ping = server.level().ping(id).map(|ping| ping.as_millis());
        assert_eq!(ping, Some(u128::from(delay) * 50));
    }
}

fn click_always(level: &mut Control<'_, Driver>, id: PlayerId, _: u64) {
    level.click(id);
}

#[test]
fn it_hits_what_it_saw_before_its_delay() {
    for delay in [0, 1, 3] {
        let (mut server, _) = server(puppet().delay(delay), click_always);
        let ana = meet(&mut server, 6.0);
        server.ticks(10);
        assert_eq!(health(&server, ana), 20.0);
        let mut place = |distance| {
            server.walk_to(ana, [SPAWN[0], SPAWN[1], SPAWN[2] + distance]);
            server.tick();
            health(&server, ana) < 20.0
        };
        let first = [place(3.1), place(3.5), place(3.5), place(3.5), place(3.5)];
        let hit = first.iter().position(|is_hurt| *is_hurt);
        assert_eq!(hit.map(|ticks| ticks as u64), Some(delay + 1));
        works(&mut server);
    }
}

fn climb(level: &mut Control<'_, Driver>, id: PlayerId, age: u64) {
    if age < IDLE {
        return;
    }
    if age == IDLE {
        for (name, from, to) in [
            ("smooth_stone_slab", [0, 64, 3], [0, 64, 4]),
            ("stone", [0, 64, 5], [0, 64, 5]),
            ("stone", [0, 64, 6], [0, 66, 6]),
        ] {
            let block = level.block(name).unwrap_or_default();
            assert_eq!(level.fill(Zone::between(from, to), block), Ok(()));
        }
    }
    level.steer(id, ahead());
}

#[test]
fn it_climbs_slabs_and_stops_at_walls() {
    let (mut server, id) = server(puppet(), climb);
    server.ticks(60);
    let [x, y, z] = place(&server, id);
    assert_eq!((x, y), (0.5, SPAWN[1] + 1.0));
    assert!((z - 5.7).abs() < 0.001, "{z}");
    works(&mut server);
}

fn stare_at_nothing(level: &mut Control<'_, Driver>, id: PlayerId, _: u64) {
    let steering = Steering {
        forward: f32::NAN,
        sideways: f32::INFINITY,
        pitch: 4_000.0,
        yaw: f32::NEG_INFINITY,
        ..Steering::default()
    };
    level.steer(id, steering);
}

#[test]
fn impossible_keys_do_nothing() {
    let (mut server, id) = server(puppet(), stare_at_nothing);
    server.ticks(10);
    assert_eq!(place(&server, id), SPAWN);
    let turned = server.player(id).map(|player| player.rotation());
    assert_eq!(turned, Some([90.0, 0.0, 0.0]));
}

#[test]
fn it_is_not_a_player_of_the_server() {
    let (mut server, id) = server(puppet(), rest);
    assert!(server.level().is_empty());
    let ana = server.join("Ana");
    server.ticks(3);
    assert_eq!(server.level().len(), 1);
    assert_eq!(server.messages(ana).len(), 1);
    let listed = server.run(ana, "/list");
    assert!(!format!("{listed:?}").contains("Bot"));
    assert!(server.packets(id).is_empty());
    server.level_mut().request_save();
    let saved = server.level_mut().take_unsaved();
    assert_eq!(saved.map(|saved| saved.players.len()), Some(1));
    server.leave(ana);
    assert!(server.level().is_empty());
}

fn die_at_twenty(level: &mut Control<'_, Driver>, id: PlayerId, age: u64) {
    if age == 20
        && let Some(mut player) = level.player(id)
    {
        player.kill();
    }
}

#[test]
fn its_death_is_told_with_the_name_above_its_head() {
    let (mut server, id) = server(puppet().name_tag("Champion"), die_at_twenty);
    let ana = server.join("Ana");
    server.packets(ana);
    server.ticks(25);
    let told = |packet: &GamePacket| {
        matches!(packet, GamePacket::Text(Text::Translation { key, parameters })
            if key.starts_with("death.") && parameters == &["Champion"])
    };
    assert!(server.packets(ana).iter().any(told));
    assert_eq!(health(&server, id), 20.0);
}

fn leave_at_twenty(level: &mut Control<'_, Driver>, id: PlayerId, age: u64) {
    if age == 20 {
        assert!(level.remove_puppet(id));
        assert!(!level.remove_puppet(id));
        assert!(!level.steer(id, ahead()));
        assert!(!level.click(id));
    }
    for player in level.players() {
        assert!(Level::is_puppet(player) || !level.remove_puppet(player));
    }
}

#[test]
fn others_see_it_come_and_go() {
    let (mut server, id) = server(puppet().name_tag("Champion"), leave_at_twenty);
    let ana = server.join("Ana");
    server.ticks(5);
    let seen = server.packets(ana);
    let is_listed = |packet: &GamePacket| {
        matches!(packet, GamePacket::PlayerList(PlayerList::Add(added))
            if added.iter().any(|entry| entry.name == "Bot"))
    };
    assert!(seen.iter().any(is_listed));
    let appears = |packet: &GamePacket| {
        matches!(packet, GamePacket::AddPlayer(added) if added.runtime_id == id
            && added.name == "Bot"
            && format!("{:?}", added.metadata).contains("Champion"))
    };
    assert!(seen.iter().any(appears));
    server.ticks(20);
    assert!(server.player(id).is_none());
    let seen = server.packets(ana);
    let goes = |packet: &GamePacket| matches!(packet, GamePacket::RemoveActor(_));
    assert!(seen.iter().any(goes));
    assert!(server.messages(ana).is_empty());
    works(&mut server);
}

#[test]
fn it_returns_after_it_dies() {
    let (mut server, id) = server(puppet(), rest);
    let ana = meet(&mut server, 2.5);
    assert!(server.hold(ana, "diamond_sword", 1));
    for _ in 0..3 {
        server.attack(ana, id);
        server.ticks(10);
        let [x, y, z] = place(&server, id);
        server.walk_to(ana, [x, y, z + 2.0]);
    }
    assert_eq!(health(&server, id), 20.0);
    assert_eq!(place(&server, id), SPAWN);
}

fn crowd(level: &mut Control<'_, Driver>, _: PlayerId, age: u64) {
    if age != 1 {
        return;
    }
    let nameless = Puppet::new("", Skin::default());
    assert_eq!(level.add_puppet(nameless), Err(PuppetError::NoName));
    for place in [[f32::NAN, 64.0, 0.0], [0.0, 1.0e9, 0.0]] {
        let added = level.add_puppet(puppet().at(place));
        assert_eq!(added, Err(PuppetError::Misplaced));
    }
    for _ in 1..MAX_PUPPETS {
        assert!(level.add_puppet(puppet()).is_ok());
    }
    assert_eq!(level.add_puppet(puppet()), Err(PuppetError::TooMany));
}

#[test]
fn there_is_a_limit_and_no_puppet_takes_the_place_of_a_player() {
    let (mut server, id) = server(puppet(), crowd);
    server.ticks(3);
    let uuid = server.level().profile(id).map(|profile| profile.uuid);
    let ana = server.join_as(PlayerProfile {
        name: "Bot".to_owned(),
        uuid: uuid.unwrap_or_default(),
        xuid: "7".to_owned(),
        play_fab_id: String::new(),
        skin: std::sync::Arc::new(Skin::default()),
    });
    server.ticks(2);
    assert!(server.player(ana).is_some());
    assert!(server.player(id).is_some());
    works(&mut server);
}

fn drop_at_its_feet(level: &mut Control<'_, Driver>, _: PlayerId, age: u64) {
    if age == 5
        && let Some(dirt) = level.item("dirt", 4)
    {
        assert!(level.drop_item(SPAWN.map(|axis| axis.floor() as i32), dirt));
    }
}

#[test]
fn it_leaves_the_items_on_the_ground_for_the_players() {
    let (mut server, id) = server(puppet(), drop_at_its_feet);
    let ana = server.join("Ana");
    server.walk_to(ana, SPAWN);
    server.ticks(60);
    works(&mut server);
    let carried = |id| {
        let player = server.player(id);
        let items = player.map(|player| player.inventory().items().slots);
        items.map_or(0, |slots| slots.into_iter().flatten().count())
    };
    assert_eq!([carried(id), carried(ana)], [0, 1]);
}

fn click_twice(level: &mut Control<'_, Driver>, id: PlayerId, age: u64) {
    if age == 30 || age == 45 {
        assert!(level.click(id));
    }
}

#[test]
fn a_module_hears_each_swing_of_its_puppet() {
    let (mut server, _) = server(puppet(), click_twice);
    let ana = server.join("Ana");
    server.messages(ana);
    server.ticks(80);
    works(&mut server);
    let heard = server.messages(ana);
    assert_eq!(heard, ["swing 1", "swing 2"]);
}
