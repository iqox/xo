use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock, PoisonError};

use xo_gameplay::with_features;
use xo_player::{Feature, Module, Modules, Setup, SetupError};
use xo_plugins::{Plugin, PluginError, Plugins};
use xo_protocol::GameMode;
use xo_testing::TestServer;

const FLOOR: [i32; 3] = [3, 63, 3];

fn welcome() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| example("welcome"))
}

fn example(name: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugins");
    let built = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "--locked",
            "--target",
            "wasm32-wasip1",
        ])
        .arg("--manifest-path")
        .arg(root.join("examples").join(name).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .status();
    assert!(
        built.is_ok_and(|status| status.success()),
        "the plugin did not compile, try `rustup target add wasm32-wasip1`"
    );
    let file = target.join(format!("wasm32-wasip1/release/{name}.wasm"));
    match std::fs::read(&file) {
        Ok(code) => code,
        Err(err) => unreachable!("{}: {err}", file.display()),
    }
}

fn plugin(name: &str, code: &[u8]) -> Plugin {
    match Plugin::load(name, code) {
        Ok(plugin) => plugin,
        Err(err) => unreachable!("{err}"),
    }
}

fn handmade(body: &str) -> Vec<u8> {
    let text = format!(
        r#"(module
            (import "wasi_snapshot_preview1" "fd_write"
                (func $write (param i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func $send (param $at i32) (param $length i32)
                (i32.store (i32.const 0) (local.get $at))
                (i32.store (i32.const 4) (local.get $length))
                (drop (call $write (i32.const 4) (i32.const 0) (i32.const 1) (i32.const 8))))
            {body})"#
    );
    match wat::parse_str(text) {
        Ok(code) => code,
        Err(err) => unreachable!("{err}"),
    }
}

fn complete(modules: Modules, is_wanted: impl Fn(Feature) -> bool) -> Modules {
    let mut setup = modules.prepare().unwrap();
    with_features(modules, &mut setup, is_wanted).unwrap()
}

fn server(mode: GameMode, plugins: impl IntoIterator<Item = Plugin>) -> TestServer {
    let plugins: Plugins = plugins.into_iter().collect();
    let modules = plugins.add_to(Modules::default());
    match TestServer::with_modules(mode, &complete(modules, |_| true)) {
        Ok(mut server) => {
            server.start();
            server
        }
        Err(err) => unreachable!("{err}"),
    }
}

#[test]
fn the_example_greets_and_guards_the_floor() {
    let mut server = server(GameMode::Creative, [plugin("welcome", welcome())]);
    let ana = server.join("Ana");
    let greeting = "Welcome, Ana!".to_owned();
    assert!(server.messages(ana).contains(&greeting));

    server.break_block(ana, FLOOR);
    server.tick();
    let messages = server.messages(ana);
    assert!(messages.iter().any(|text| text == "You cannot break that"));
    assert!(messages.iter().any(|text| text == "The floor stays"));
}

#[test]
fn a_command_reads_its_arguments_and_waits() {
    let mut server = server(GameMode::Survival, [plugin("welcome", welcome())]);
    let ana = server.join("Ana");
    server.fall(ana, 12.0);
    let hurt = server.player(ana).map_or(0.0, |player| player.health());
    assert!(hurt < 20.0);

    let answers = server.run(ana, "/heal 1");
    assert_eq!(answers, ["Healed"]);
    let healed = server.player(ana).map_or(0.0, |player| player.health());
    assert!((healed - hurt - 1.0).abs() < 0.01);

    server.messages(ana);
    server.ticks(55);
    let question = "Feeling better?".to_owned();
    assert!(!server.messages(ana).contains(&question));
    server.ticks(10);
    assert!(server.messages(ana).contains(&question));
}

#[test]
fn a_wrong_argument_never_reaches_the_plugin() {
    let mut server = server(GameMode::Creative, [plugin("welcome", welcome())]);
    let ana = server.join("Ana");
    for line in ["/heal 256", "/heal -1", "/heal lots"] {
        let answers = server.run(ana, line);
        assert!(!answers.contains(&"Healed".to_owned()), "{line}");
        assert!(!answers.is_empty(), "{line}");
    }
}

#[test]
fn an_endless_plugin_is_turned_off_and_the_world_goes_on() {
    let endless = handmade(r#"(func (export "xo1:event:chat") (loop $again (br $again)))"#);
    let mut server = server(GameMode::Creative, [plugin("endless", &endless)]);
    let ana = server.join("Ana");
    for _ in 0..3 {
        server.messages(ana);
        server.say(ana, "hello");
        assert!(!server.messages(ana).contains(&"<Ana> hello".to_owned()));
        server.ticks(40);
    }
    server.say(ana, "hello");
    assert!(server.messages(ana).contains(&"<Ana> hello".to_owned()));
}

#[test]
fn a_plugin_that_never_stops_asking_is_turned_off() {
    let asking = handmade(
        r#"(data (i32.const 64) "\01\00")
        (func (export "xo1:event:join")
            (loop $again (call $send (i32.const 64) (i32.const 2)) (br $again)))"#,
    );
    let mut server = server(GameMode::Creative, [plugin("asking", &asking)]);
    for name in ["Ana", "Ben", "Cleo", "Dan"] {
        let id = server.join(name);
        server.tick();
        assert!(server.player(id).is_some());
    }
}

#[test]
fn nonsense_from_a_plugin_does_not_stop_the_world() {
    let bodies = [
        r#"(data (i32.const 64) "\ff\ff\ff") (func (export "xo1:event:join") (call $send (i32.const 64) (i32.const 3)))"#,
        r#"(func (export "xo1:event:join") (call $send (i32.const -8) (i32.const 64)))"#,
        r#"(func (export "xo1:event:join") (call $send (i32.const 64) (i32.const -1)))"#,
        r#"(func (export "xo1:event:join") unreachable)"#,
        r#"(func (export "xo1:event:join") (drop (memory.grow (i32.const 65000))) (i32.store (i32.const 200000000) (i32.const 1)))"#,
        r#"(func (export "xo1:event:join") (drop (call $write (i32.const 4) (i32.const 0) (i32.const -1) (i32.const 8))))"#,
    ];
    for body in bodies {
        let mut server = server(GameMode::Creative, [plugin("nonsense", &handmade(body))]);
        let ana = server.join("Ana");
        server.ticks(3);
        assert!(server.player(ana).is_some(), "{body}");
    }
}

#[test]
fn a_refusal_from_one_plugin_is_enough() {
    let refuses = handmade(
        r#"(data (i32.const 64) "\02\01\02no")
        (func (export "xo1:event:chat") (call $send (i32.const 64) (i32.const 5)))"#,
    );
    let mut server = server(
        GameMode::Creative,
        [plugin("welcome", welcome()), plugin("refuses", &refuses)],
    );
    let ana = server.join("Ana");
    server.messages(ana);
    server.say(ana, "hello");
    assert_eq!(server.messages(ana), ["no"]);
}

#[test]
fn files_that_are_not_plugins_are_refused() {
    assert!(matches!(
        Plugin::load("noise", b"not a plugin"),
        Err(PluginError::Sandbox(_))
    ));
    assert!(matches!(
        Plugin::load("empty", &handmade("")),
        Err(PluginError::Empty)
    ));
    let newer = handmade(r#"(func (export "xo2:event:join"))"#);
    assert!(matches!(
        Plugin::load("newer", &newer),
        Err(PluginError::OtherVersion(_))
    ));
    let unknown = handmade(r#"(func (export "xo1:event:dance"))"#);
    assert!(matches!(
        Plugin::load("unknown", &unknown),
        Err(PluginError::OtherVersion(_))
    ));
    let endless = handmade(
        r#"(func (export "_initialize") (loop $again (br $again))) (func (export "xo1:event:join"))"#,
    );
    assert!(Plugin::load("endless", &endless).is_err());
}

static FOLDER: Mutex<Vec<Plugin>> = Mutex::new(Vec::new());

fn change_folder(plugins: Vec<Plugin>) {
    *FOLDER.lock().unwrap_or_else(PoisonError::into_inner) = plugins;
}

struct Folder;

impl Module for Folder {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options_from(|| {
            let plugins = FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(plugins.iter().cloned().collect::<Plugins>())
        })
    }
}

#[test]
fn a_reload_changes_only_the_plugins_that_changed() {
    let refusing = |word: &str| {
        handmade(&format!(
            r#"(data (i32.const 64) "\02\01\02{word}")
            (func (export "xo1:event:chat") (call $send (i32.const 64) (i32.const 5)))"#
        ))
    };
    change_folder(vec![plugin("words", &refusing("no"))]);
    let modules = Plugins::default().add_to(Modules::default().with(|| Folder));
    let mut server = match TestServer::with_modules(GameMode::Survival, &modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    let ana = server.join("Ana");
    server.messages(ana);
    server.say(ana, "hello");
    assert_eq!(server.messages(ana), ["no"]);
    assert_ne!(server.run(ana, "/heal"), ["Healed"]);

    change_folder(vec![plugin("welcome", welcome())]);
    assert!(server.reload_options().is_ok());
    server.messages(ana);
    server.say(ana, "hello");
    assert_eq!(server.messages(ana), ["<Ana> hello"]);
    assert_eq!(server.run(ana, "/heal"), ["Healed"]);

    change_folder(vec![
        plugin("welcome", welcome()),
        plugin("words", &refusing("ay")),
    ]);
    assert!(server.reload_options().is_ok());
    server.ticks(65);
    let messages = server.messages(ana);
    assert!(messages.contains(&"Feeling better?".to_owned()));
    server.say(ana, "hello");
    assert_eq!(server.messages(ana), ["ay"]);

    change_folder(Vec::new());
    assert!(server.reload_options().is_ok());
    assert_ne!(server.run(ana, "/heal"), ["Healed"]);
}

#[test]
fn a_plugin_remembers_between_events_commands_and_timers() {
    let mut server = server(GameMode::Creative, [plugin("welcome", welcome())]);
    let ana = server.join("Ana");
    assert_eq!(server.run(ana, "/visits"), ["1 visits"]);
    let ben = server.join("Ben");
    assert_eq!(server.run(ben, "/visits"), ["2 visits"]);
}

#[test]
fn a_timer_changes_what_the_plugin_remembers() {
    let countdown = plugin("countdown", &example("countdown"));
    let mut server = server(GameMode::Creative, [countdown]);
    let ana = server.join("Ana");
    server.messages(ana);
    for _ in 0..2 {
        assert!(server.run(ana, "/countdown 2").is_empty());
        assert_eq!(server.run(ana, "/countdown 9"), ["It is already counting"]);
        server.ticks(100);
        assert_eq!(server.messages(ana), ["2", "1", "Go!"]);
    }
}
