use xo_player::{
    Combat, Control, LevelEvent, MAX_MOVE_DISTANCE, MAX_SAVED_MOVE_BLOCKS, MOVE_BLOCKS_PER_TICK,
    Module, PlaySession, PlayerId, join_packets,
};
use xo_protocol::{Disconnect, GameMode, GamePacket, INPUT_START_GLIDING, MOVE_MODE_RESET};
use xo_testing::{SPAWN, TestServer};

struct Fight;

impl Module for Fight {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        let elytra = level.item("elytra", 1);
        if let Some(mut player) = level.player(id)
            && player
                .profile()
                .is_some_and(|profile| profile.name == "Pilot")
        {
            player.set_armour(1, elytra);
        }
    }
}

fn server() -> TestServer {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    server.level_mut().install(Fight).unwrap();
    server.start();
    server
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(0.0, PlaySession::health)
}

fn resets(server: &mut TestServer, id: PlayerId) -> usize {
    let packets = server.packets(id);
    let is_reset = |packet: &&GamePacket| matches!(packet, GamePacket::MovePlayer(moved) if moved.mode == MOVE_MODE_RESET);
    packets.iter().filter(is_reset).count()
}

#[test]
fn only_an_elytra_glides() {
    for (name, keeps_health) in [("Walker", false), ("Pilot", true)] {
        let mut server = server();
        let id = server.join(name);
        server.ticks(100);
        let before = health(&server, id);
        server.press(id, INPUT_START_GLIDING);
        assert_eq!(
            server.player(id).map(|player| player.pose().gliding),
            Some(keeps_health)
        );
        server.fall(id, 15.0);
        server.tick();
        assert_eq!(health(&server, id) == before, keeps_health, "{name}");
    }
}

#[test]
fn a_flood_of_long_steps_is_sent_back() {
    let mut server = server();
    let id = server.join("Ana");
    server.ticks(100);
    server.packets(id);
    let [x, y, z] = SPAWN;
    let step = MAX_MOVE_DISTANCE - 1.0;
    let mut walked = 0.0;
    while resets(&mut server, id) == 0 {
        walked += step;
        assert!(walked < 2.0 * MAX_SAVED_MOVE_BLOCKS);
        server.walk_to(id, [x + walked, y, z]);
    }
    let reached = server.player(id).map_or(0.0, |player| player.position()[0]);
    assert!(reached <= x + MAX_SAVED_MOVE_BLOCKS);
}

#[test]
fn the_fastest_honest_player_is_never_sent_back() {
    const FASTEST_FALL: f32 = 3.92;
    const { assert!(MOVE_BLOCKS_PER_TICK > FASTEST_FALL) };
    let mut server = server();
    let id = server.join("Ana");
    server.ticks(100);
    server.packets(id);
    let [x, y, z] = SPAWN;
    for step in 1..=400_u16 {
        server.walk_to(id, [x + FASTEST_FALL * f32::from(step), y, z]);
        server.tick();
        assert_eq!(resets(&mut server, id), 0, "step {step}");
    }
}

#[test]
fn packets_of_one_player_travel_together_and_in_order() {
    let packets = |times: &[i32]| {
        LevelEvent::Packets(times.iter().copied().map(GamePacket::SetTime).collect())
    };
    let kick = || LevelEvent::Kick(Disconnect::new(0, "bye"));
    let events = vec![
        (1, packets(&[1])),
        (2, packets(&[7])),
        (1, packets(&[2, 3])),
        (1, LevelEvent::Spawned),
        (1, packets(&[4])),
        (2, packets(&[8])),
        (1, packets(&[5])),
        (1, kick()),
    ];
    let joined = join_packets(events);
    let expected = [
        (1, packets(&[1, 2, 3])),
        (2, packets(&[7, 8])),
        (1, LevelEvent::Spawned),
        (1, packets(&[4, 5])),
        (1, kick()),
    ];
    assert_eq!(joined, expected);
}
