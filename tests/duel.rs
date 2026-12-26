use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use xo_player::{Modules, PlayerId};
use xo_plugins::{Plugin, Plugins};
use xo_protocol::{GameMode, GamePacket, ScoreChange};
use xo_testing::{SPAWN, TestServer};

const MIDDLE: [f32; 3] = [92.0, 121.0, 92.0];

fn plugin() -> Plugin {
    static PLUGIN: OnceLock<Plugin> = OnceLock::new();
    let load = || {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("duel");
        let built = Command::new(env!("CARGO"))
            .args(["build", "--release", "--locked"])
            .args(["--target", "wasm32-wasip1"])
            .arg("--manifest-path")
            .arg(root.join("examples/duel-plugin/Cargo.toml"))
            .arg("--target-dir")
            .arg(&target)
            .status();
        assert!(built.is_ok_and(|status| status.success()));
        let code = std::fs::read(target.join("wasm32-wasip1/release/duel.wasm")).unwrap();
        Plugin::load("duel", &code).unwrap()
    };
    PLUGIN.get_or_init(load).clone()
}

fn both() -> [Modules; 2] {
    let plugins: Plugins = [plugin()].into_iter().collect();
    [
        Modules::default().with(duel::module),
        plugins.add_to(Modules::default()),
    ]
}

fn server(modules: &Modules) -> (TestServer, PlayerId, PlayerId) {
    let mut server = match TestServer::with_modules(GameMode::Survival, modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    server.ticks(3);
    assert_eq!(server.block_at([80, 121, 90]), Some("minecraft:glass"));
    assert_eq!(server.block_at([90, 121, 90]), Some("minecraft:air"));
    assert_eq!(
        server.block_at([90, 120, 90]),
        Some("minecraft:smooth_stone")
    );
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(3);
    server.messages(ana);
    (server, ana, luis)
}

fn meet(server: &mut TestServer, ana: PlayerId, luis: PlayerId) {
    assert_eq!(server.run(ana, "/duel"), ["Waiting for a rival"]);
    assert!(server.run(luis, "/duel").is_empty());
    for id in [ana, luis] {
        let place = server
            .player(id)
            .map_or(SPAWN, |session| session.position());
        server.walk_to(id, place);
        for step in 1..=8_u8 {
            let part = f32::from(step) / 8.0;
            let between = |axis: usize| place[axis] + (MIDDLE[axis] - place[axis]) * part;
            server.walk_to(id, [between(0), between(1), between(2)]);
        }
    }
    server.ticks(3);
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(-1.0, |session| session.health())
}

#[test]
fn a_duel_has_a_winner_and_gives_everything_back() {
    for modules in both() {
        let (mut server, ana, luis) = server(&modules);
        assert!(server.hold(luis, "dirt", 40));
        server.attack(ana, luis);
        assert_eq!(health(&server, luis), 20.0);
        meet(&mut server, ana, luis);
        server.attack(ana, luis);
        assert_eq!(health(&server, luis), 20.0);
        server.ticks(20 * 4);
        let eva = server.join("Eva");
        assert_eq!(server.run(eva, "/duel"), ["Wait for the end of this duel"]);
        server.messages(ana);
        let mut hits = 0;
        while server.messages(ana).last().map(String::as_str) != Some("Ana wins the duel") {
            server.attack(ana, luis);
            server.ticks(10);
            hits += 1;
            assert!(hits < 40);
        }
        assert!(hits > 5);
        let luis_now = server.player(luis);
        let held = luis_now.and_then(|session| session.inventory().held());
        assert_eq!(held.map(|held| held.count), Some(40));
        assert_eq!(luis_now.map(|session| session.position()), Some(SPAWN));
        assert_eq!(health(&server, luis), 20.0);
        assert_eq!(server.level().dropped_items().iter().count(), 0);
        assert_eq!(server.run(eva, "/duel"), ["Waiting for a rival"]);
    }
}

#[test]
fn leaving_loses_the_duel_and_the_queue_can_be_left() {
    for modules in both() {
        let (mut server, ana, luis) = server(&modules);
        server.run(ana, "/duel");
        assert_eq!(server.run(ana, "/duel"), ["You left the queue"]);
        meet(&mut server, ana, luis);
        server.messages(ana);
        server.leave(luis);
        server.tick();
        assert!(
            server
                .messages(ana)
                .contains(&"Ana wins the duel".to_owned())
        );
        let place = server.player(ana).map(|session| session.position());
        assert_eq!(place, Some(SPAWN));
    }
}

#[test]
fn other_worlds_have_no_duels() {
    for modules in both() {
        let (mut server, ana, _) = server(&modules);
        let opened =
            server.add_world_with("sky", GameMode::Survival, |level| modules.install_in(level));
        assert!(opened.is_ok());
        server.start();
        server.console("world tp sky Ana");
        server.ticks(5);
        assert_eq!(server.whereabouts(ana), Some("sky"));
        let refusal = "Duels are played in the main world";
        assert_eq!(server.run(ana, "/duel"), [refusal]);
        let sky = server.world("sky").map(|level| level.world());
        assert!(sky.is_some_and(|sky| {
            let block = sky.block([80, 121, 90]);
            block.is_none_or(|block| block == sky.air())
        }));
    }
}

fn has_score(server: &mut TestServer, id: PlayerId, expected: i32) -> bool {
    let target = i64::try_from(id).unwrap_or(i64::MAX);
    server.packets(id).into_iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetScore(changes)
                if changes.iter().any(|change| matches!(
                    change,
                    ScoreChange::SetPlayer {
                        unique_id,
                        objective: "xo_list",
                        score,
                        ..
                    } if *unique_id == target && *score == expected
                ))
        )
    })
}

#[test]
fn plugin_saves_wins_and_shows_score_on_join() {
    let plugins: Plugins = [plugin()].into_iter().collect();
    let modules = plugins.add_to(Modules::default());
    let (mut server, ana, luis) = server(&modules);
    meet(&mut server, ana, luis);
    server.leave(luis);
    server.packets(ana);
    server.tick();
    assert!(has_score(&mut server, ana, 1));
    let Some(profile) = server.level().profile(ana).cloned() else {
        unreachable!("Ana is inside");
    };
    server.leave(ana);
    server.tick();
    let ana = server.join_as(profile);
    server.ticks(5);
    assert!(has_score(&mut server, ana, 1));
}
