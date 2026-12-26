use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use xo_player::{Modules, PlayerId};
use xo_plugins::{Plugin, Plugins};
use xo_protocol::GameMode;
use xo_testing::TestServer;

const FLOOR: [i32; 3] = [40, 120, 40];
const FALLEN: [f32; 3] = [40.0, 114.0, 40.0];

fn plugin() -> Plugin {
    static PLUGIN: OnceLock<Plugin> = OnceLock::new();
    let load = || {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("spleef");
        let built = Command::new(env!("CARGO"))
            .args(["build", "--release", "--locked"])
            .args(["--target", "wasm32-wasip1"])
            .arg("--manifest-path")
            .arg(root.join("examples/spleef-plugin/Cargo.toml"))
            .arg("--target-dir")
            .arg(&target)
            .status();
        assert!(built.is_ok_and(|status| status.success()));
        let code = std::fs::read(target.join("wasm32-wasip1/release/spleef.wasm")).unwrap();
        Plugin::load("spleef", &code).unwrap()
    };
    PLUGIN.get_or_init(load).clone()
}

fn both() -> [Modules; 2] {
    let plugins: Plugins = [plugin()].into_iter().collect();
    [
        Modules::default().with(spleef::module),
        plugins.add_to(Modules::default()),
    ]
}

fn server(modules: &Modules) -> TestServer {
    let mut server = match TestServer::with_modules(GameMode::Survival, modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    server.ticks(3);
    assert_eq!(server.block_at(FLOOR), Some("minecraft:snow"));
    server
}

fn held(server: &TestServer, id: PlayerId) -> Option<u16> {
    let session = server.player(id)?;
    session.inventory().held().map(|held| held.count)
}

fn play(server: &mut TestServer, id: PlayerId) {
    assert!(server.run(id, "/spleef").is_empty());
    assert!(server.press_button(id, "Play"));
}

fn sidebar(server: &TestServer, id: PlayerId) -> Vec<String> {
    let session = server.player(id);
    let sidebar = session.and_then(|session| session.sidebar());
    sidebar.map_or(Vec::new(), |sidebar| sidebar.lines().to_vec())
}

fn fall(server: &mut TestServer, id: PlayerId) {
    server.walk_to(id, FALLEN);
    server.ticks(2);
}

#[test]
fn a_match_ends_with_a_winner_and_gives_everything_back() {
    for modules in both() {
        let mut server = server(&modules);
        let ana = server.join("Ana");
        let luis = server.join("Luis");
        assert!(server.hold(ana, "dirt", 40));
        play(&mut server, ana);
        play(&mut server, luis);
        assert_eq!(sidebar(&server, ana), ["Players: 2"]);
        assert_eq!(server.run(ana, "/spleef"), ["Wait for the next match"]);
        assert_eq!(held(&server, ana), None);
        server.break_block(ana, FLOOR);
        assert_eq!(server.block_at(FLOOR), Some("minecraft:snow"));

        server.ticks(20 * 6);
        assert_eq!(held(&server, ana), Some(1));
        server.break_block(ana, FLOOR);
        for _ in 0..20 {
            server.input(ana, |_| {});
            server.tick();
        }
        assert_eq!(server.block_at(FLOOR), Some("minecraft:air"));
        assert_eq!(server.level().dropped_items().iter().count(), 0);

        server.messages(ana);
        fall(&mut server, luis);
        assert_eq!(
            server.messages(ana),
            ["Luis is out", "Ana wins! Wins today: 1"]
        );
        assert!(sidebar(&server, ana).is_empty());
        assert_eq!(held(&server, ana), Some(40));
        let position = server.player(ana).map(|player| player.position());
        assert_eq!(position, Some([0.5, 64.0, 0.5]));
        assert_eq!(server.block_at(FLOOR), Some("minecraft:snow"));
    }
}

#[test]
fn leaving_during_a_match_saves_the_state_from_before() {
    for modules in both() {
        let mut server = server(&modules);
        let ana = server.join("Ana");
        assert!(server.hold(ana, "dirt", 40));
        play(&mut server, ana);
        server.ticks(20 * 6);
        assert_eq!(held(&server, ana), Some(1));
        server.leave(ana);
        server.level_mut().request_save();
        let Some(unsaved) = server.level_mut().take_unsaved() else {
            unreachable!("Ana has changes");
        };
        let record = &unsaved.players[0].record;
        assert_eq!(record.position, [0.5, 64.0, 0.5]);
        let held = record.items.slots[0].as_ref().map(|stack| stack.count);
        assert_eq!(held, Some(40));
    }
}

#[test]
fn one_player_can_practise() {
    for modules in both() {
        let mut server = server(&modules);
        let ana = server.join("Ana");
        play(&mut server, ana);
        server.ticks(20 * 6);
        fall(&mut server, ana);
        play(&mut server, ana);
        fall(&mut server, ana);
        server.messages(ana);
        server.ticks(100);
        assert!(server.messages(ana).is_empty());
    }
}

#[test]
fn other_worlds_have_no_spleef() {
    for modules in both() {
        let mut server = server(&modules);
        let opened =
            server.add_world_with("sky", GameMode::Survival, |level| modules.install_in(level));
        assert!(opened.is_ok());
        server.start();
        let ana = server.join("Ana");
        server.console("world tp sky Ana");
        server.ticks(5);
        assert_eq!(server.whereabouts(ana), Some("sky"));
        let refusal = "Spleef is played in the main world";
        assert_eq!(server.run(ana, "/spleef"), [refusal]);
    }
}
