use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock, PoisonError};

use xo_gameplay::with_features;
use xo_player::{Feature, Module, Modules, Setup, SetupError};
use xo_plugins::{Plugin, PluginError, Plugins};
use xo_protocol::{
    BLOCK_ACTION_PREDICT_DESTROY, BlockAction, Enchantment, GameMode, GamePacket, SetTitle,
};
use xo_testing::{SPAWN, TestServer};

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

fn dig(server: &mut TestServer, id: u64, position: [i32; 3], ticks: usize) {
    server.break_block(id, position);
    server.ticks(ticks);
    server.input(id, |input| {
        input.block_actions.push(BlockAction {
            action: BLOCK_ACTION_PREDICT_DESTROY,
            position,
            face: 1,
        });
    });
    server.tick();
}

#[test]
fn the_example_shows_screens_gives_items_fills_and_restores_state() {
    let mut server = server(GameMode::Adventure, [plugin("welcome", welcome())]);
    let ana = server.join("Ana");
    let join_packets = server.packets(ana);
    assert!(
        join_packets
            .iter()
            .any(|packet| *packet == GamePacket::SetTitle(SetTitle::Title("Welcome!".to_owned())))
    );

    assert!(server.hold(ana, "dirt", 10));
    server.packets(ana);
    assert_eq!(server.run(ana, "/snow-round"), ["Ready"]);

    let packets = server.packets(ana);
    let titles: Vec<&SetTitle> = packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::SetTitle(title) => Some(title),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        [
            &SetTitle::Times {
                fade_in: 0,
                stay: 20,
                fade_out: 5,
            },
            &SetTitle::Title("Go!".to_owned()),
            &SetTitle::Subtitle("Last one wins".to_owned()),
            &SetTitle::ActionBar("Snow breaker ready".to_owned()),
        ]
    );
    assert!(packets.iter().any(|packet| {
        matches!(packet, GamePacket::PlaySound(sound) if sound.name == "random.click")
    }));

    let session = server.player(ana).unwrap();
    let sidebar = session.sidebar().unwrap();
    assert_eq!(sidebar.title(), "Spleef");
    assert_eq!(sidebar.lines(), ["Players: 1", "Floor: snow"]);
    assert_eq!(session.game_mode(), GameMode::Survival);
    assert_eq!(session.position(), [4.0, 64.0, 4.0]);
    assert_eq!(server.block_at([3, 63, 3]), Some("minecraft:snow"));
    assert_eq!(server.block_at([5, 63, 5]), Some("minecraft:snow"));

    let inventory = session.inventory();
    assert_eq!(inventory.held_slot(), 0);
    let shovel = inventory.held().unwrap();
    assert_eq!(
        server.level().item_name(shovel),
        Some("minecraft:diamond_shovel")
    );
    assert_eq!(shovel.count, 1);
    assert_eq!(shovel.custom_name(), Some("Snow breaker"));
    assert!(shovel.is_unbreakable());
    assert_eq!(shovel.enchantment_level(Enchantment::Efficiency), 5);
    let apple = inventory.slot(1).unwrap();
    assert_eq!(server.level().item_name(apple), Some("minecraft:apple"));
    assert_eq!(apple.count, 1);
    let bread = inventory.slot(2).unwrap();
    assert_eq!(server.level().item_name(bread), Some("minecraft:bread"));
    assert_eq!(bread.count, 2);

    server.select(ana, 1);
    server.tick();
    server.messages(ana);
    dig(&mut server, ana, [4, 63, 4], 25);
    assert!(
        server
            .messages(ana)
            .iter()
            .any(|text| text == "Use the shovel")
    );
    assert_eq!(server.block_at([4, 63, 4]), Some("minecraft:snow"));

    server.select(ana, 0);
    server.tick();
    dig(&mut server, ana, [4, 63, 4], 5);
    assert_eq!(server.block_at([4, 63, 4]), Some("minecraft:air"));

    assert_eq!(
        server.run(ana, "/leave-round"),
        ["Some(Survival):diamond_shovel"]
    );
    let restored = server.player(ana).unwrap();
    assert!(restored.sidebar().is_none());
    assert_eq!(restored.game_mode(), GameMode::Adventure);
    assert_eq!(restored.position(), SPAWN);
    let dirt = restored.inventory().held().unwrap();
    assert_eq!(server.level().item_name(dirt), Some("minecraft:dirt"));
    assert_eq!(dirt.count, 10);
}

#[test]
fn unknown_names_do_nothing_and_do_not_break_the_world() {
    let unknown = handmade(
        r#"(data (i32.const 64) "\00\04\01\07unicorn\01\00\00\00")
        (data (i32.const 128) "\00\0f\01\00\01\0ediamond_shovel\01\00\00\01\05bogus\01")
        (data (i32.const 192) "\00\05\06\7e\06\07unicorn")
        (data (i32.const 256) "\00\12\06\7e\06\08\7e\08\07unicorn")
        (data (i32.const 320) "\00\0b\01\0bnot..asound")
        (data (i32.const 384) "\00\0b\01\09bad sound")
        (func (export "xo1:event:join")
            (call $send (i32.const 64) (i32.const 15))
            (call $send (i32.const 64) (i32.const 15))
            (call $send (i32.const 128) (i32.const 31))
            (call $send (i32.const 128) (i32.const 31))
            (call $send (i32.const 192) (i32.const 13))
            (call $send (i32.const 192) (i32.const 13))
            (call $send (i32.const 256) (i32.const 16))
            (call $send (i32.const 256) (i32.const 16))
            (call $send (i32.const 320) (i32.const 15))
            (call $send (i32.const 320) (i32.const 15))
            (call $send (i32.const 384) (i32.const 13))
            (call $send (i32.const 384) (i32.const 13)))"#,
    );
    let mut server = server(GameMode::Survival, [plugin("unknown", &unknown)]);
    let ana = server.join("Ana");
    server.tick();
    assert_eq!(server.block_at(FLOOR), Some("minecraft:stone"));
    assert!(
        !server
            .packets(ana)
            .iter()
            .any(|packet| matches!(packet, GamePacket::PlaySound(_)))
    );
    let session = server.player(ana).unwrap();
    let shovel = session.inventory().slot(0).unwrap();
    assert_eq!(
        server.level().item_name(shovel),
        Some("minecraft:diamond_shovel")
    );
    assert!(shovel.enchantments().is_empty());
    assert!(session.inventory().slot(1).is_none());
}

#[test]
fn out_of_range_and_invalid_orders_from_a_plugin_are_ignored() {
    let invalid = handmade(
        r#"(data (i32.const 64) "\00\12\00\7e\00\d0\0f\7e\d0\0f\04snow")
        (data (i32.const 128) "\00\04\01\05apple\88\27\00\00\00")
        (data (i32.const 192) "\00\04\01\05apple\00\00\00\00")
        (data (i32.const 256) "\00\0f\01\24\01\05apple\01\00\00\00")
        (data (i32.const 320) "\00\10\01\09")
        (data (i32.const 384) "\00\03\01\00\00\c0\7f\00\00\80\42\00\00\00\00")
        (data (i32.const 448) "\00\09\01\07TooMany\10\01a\01a\01a\01a\01a\01a\01a\01a\01a\01a\01a\01a\01a\01a\01a\01a")
        (func (export "xo1:event:join")
            (call $send (i32.const 64) (i32.const 15))
            (call $send (i32.const 128) (i32.const 14))
            (call $send (i32.const 192) (i32.const 13))
            (call $send (i32.const 256) (i32.const 15))
            (call $send (i32.const 320) (i32.const 4))
            (call $send (i32.const 384) (i32.const 15))
            (call $send (i32.const 448) (i32.const 44)))"#,
    );
    let mut server = server(GameMode::Survival, [plugin("invalid", &invalid)]);
    let ana = server.join("Ana");
    server.tick();
    assert_eq!(server.block_at(FLOOR), Some("minecraft:stone"));
    let session = server.player(ana).unwrap();
    assert_eq!(session.position(), SPAWN);
    assert_eq!(session.inventory().held_slot(), 0);
    assert!(session.inventory().slot(0).is_none());
    assert!(session.sidebar().is_none());
}

#[test]
fn judges_defer_new_orders_and_departed_players_do_nothing() {
    let deferred = handmade(
        r#"(data (i32.const 64) "\00\0c\01\02")
        (data (i32.const 128) "\00\0f\01\00\00")
        (data (i32.const 192) "\00\0c\63\03")
        (data (i32.const 256) "\00\0b\63\0crandom.click")
        (func (export "xo1:event:chat")
            (call $send (i32.const 64) (i32.const 4))
            (call $send (i32.const 128) (i32.const 5))
            (call $send (i32.const 192) (i32.const 4))
            (call $send (i32.const 256) (i32.const 16)))"#,
    );
    let mut server = server(GameMode::Creative, [plugin("deferred", &deferred)]);
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 5));
    server.say(ana, "hi");
    assert_eq!(server.player(ana).unwrap().game_mode(), GameMode::Creative);
    assert!(server.player(ana).unwrap().inventory().slot(0).is_some());
    server.tick();
    let session = server.player(ana).unwrap();
    assert_eq!(session.game_mode(), GameMode::Adventure);
    assert!(session.inventory().slot(0).is_none());
}

#[test]
fn a_plugin_fills_a_limited_number_of_blocks_in_one_tick() {
    let greedy = handmade(
        r#"(data (i32.const 64) "\00\12\00\7e\00\3e\7e\3e\04snow")
        (data (i32.const 128) "\00\12\00\80\01\00\00\80\01\00\04snow")
        (func (export "xo1:event:chat")
            (local $times i32)
            (loop $again
                (call $send (i32.const 64) (i32.const 13))
                (local.set $times (i32.add (local.get $times) (i32.const 1)))
                (br_if $again (i32.lt_u (local.get $times) (i32.const 300))))
            (call $send (i32.const 128) (i32.const 15)))"#,
    );
    let mut server = server(GameMode::Creative, [plugin("greedy", &greedy)]);
    let ana = server.join("Ana");
    server.say(ana, "now");
    server.tick();
    assert_eq!(server.block_at([0, 63, 0]), Some("minecraft:snow"));
    assert_eq!(server.block_at([0, 64, 0]), Some("minecraft:air"));
}
