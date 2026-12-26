use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock, PoisonError};

use xo_gameplay::with_features;
use xo_player::{
    Control, Feature, MAX_PENDING_FORMS, Menu, Module, Modules, PlayerId, Setup, SetupError,
};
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
    build(&root.join("examples").join(name), name)
}

fn build(folder: &Path, name: &str) -> Vec<u8> {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugins");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--release", "--locked"])
        .args(["--target", "wasm32-wasip1"])
        .arg("--manifest-path")
        .arg(folder.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .status();
    assert!(
        built.is_ok_and(|status| status.success()),
        "the plugin did not compile, try `rustup target add wasm32-wasip1`"
    );
    std::fs::read(target.join(format!("wasm32-wasip1/release/{name}.wasm"))).unwrap()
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

fn dig(server: &mut TestServer, id: u64, position: [i32; 3], ticks: u32) {
    server.break_block(id, position);
    for _ in 0..ticks {
        server.input(id, |_| {});
        server.tick();
    }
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

fn hearing() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("hearing");
        let plugin_crate = root
            .join("crates/plugin")
            .to_string_lossy()
            .replace('\\', "/");
        let manifest = format!(
            "[package]\nname = \"hearing\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n\
            [lib]\ncrate-type = [\"cdylib\"]\n\n\
            [dependencies]\nxo = {{ package = \"xo-plugin\", path = \"{plugin_crate}\" }}\n\n\
            [profile.release]\nopt-level = \"s\"\nlto = true\nstrip = true\npanic = \"abort\"\n\n\
            [workspace]\n"
        );
        let source = r#"use xo::*;

#[event]
fn break_block(block: Block) -> Answer {
    if block.is("slime") {
        return allow().without_drops();
    }
    allow()
}

#[event]
fn click_block(player: Player, block: Block) -> Answer {
    player.message(format!("clicked:{}", block.name()));
    if block.is("chest") {
        return deny("no chest");
    }
    allow()
}

#[event]
fn drop_item(player: Player, item: String) -> Answer {
    player.message(format!("drop:{item}"));
    if item == "diamond" {
        return deny("keep diamonds");
    }
    allow()
}

#[event]
fn hurt(player: Player, attacker: Option<Player>, amount: f32) -> Answer {
    match attacker {
        Some(other) => {
            player.message(format!("hurt:{}:{}", other.name(), amount > 0.0));
            if other.name() == "Guard" {
                return deny("peace");
            }
        }
        None => {
            player.message(format!("hurt:env:{}", amount > 0.0));
            if amount > 15.0 {
                return deny("soft landing");
            }
        }
    }
    allow()
}

#[event]
fn moved(player: Player, position: Position) {
    let x = position.x.floor() as i32;
    let z = position.z.floor() as i32;
    player.message(format!("moved:{x},{z}"));
}

#[event]
fn death(player: Player, killer: Option<Player>) {
    match killer {
        Some(killer) => broadcast(format!("death:{}:{}", player.name(), killer.name())),
        None => broadcast(format!("death:{}:none", player.name())),
    }
}

#[event]
fn respawn(player: Player) {
    player.message("respawned");
}
"#;
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        let lock = std::fs::read_to_string(root.join("examples/welcome/Cargo.lock")).unwrap();
        let lock = lock.replace("\"welcome\"", "\"hearing\"");
        std::fs::write(dir.join("Cargo.lock"), lock).unwrap();
        std::fs::write(dir.join("src/lib.rs"), source).unwrap();
        build(&dir, "hearing")
    })
}

#[test]
fn break_block_can_allow_without_drops() {
    let mut server = server(GameMode::Survival, [plugin("hearing", hearing())]);
    let ana = server.join("Ana");
    server.console("fill 3 64 0 3 64 0 slime");
    server.console("fill 4 64 0 4 64 0 tnt");
    server.tick();
    assert_eq!(server.block_at([3, 64, 0]), Some("minecraft:slime"));
    assert_eq!(server.block_at([4, 64, 0]), Some("minecraft:tnt"));

    server.break_block(ana, [3, 64, 0]);
    server.tick();
    assert_eq!(server.block_at([3, 64, 0]), Some("minecraft:air"));
    assert_eq!(server.level().dropped_items().iter().count(), 0);

    server.break_block(ana, [4, 64, 0]);
    server.tick();
    assert_eq!(server.block_at([4, 64, 0]), Some("minecraft:air"));
    assert_eq!(server.level().dropped_items().iter().count(), 1);
}

#[test]
fn click_block_and_drop_item_can_allow_or_refuse() {
    let mut server = server(GameMode::Survival, [plugin("hearing", hearing())]);
    let ana = server.join("Ana");
    server.console("fill 2 64 0 2 64 0 chest");
    server.console("fill 2 64 1 2 64 1 barrel");
    server.tick();

    server.messages(ana);
    server.click_block(ana, [2, 64, 0]);
    server.tick();
    assert_eq!(server.player(ana).unwrap().open_container(), None);
    let messages = server.messages(ana);
    assert!(messages.contains(&"no chest".to_owned()));
    assert!(messages.contains(&"clicked:chest".to_owned()));

    server.click_block(ana, [2, 64, 1]);
    server.tick();
    assert_eq!(
        server.player(ana).unwrap().open_container(),
        Some([2, 64, 1])
    );
    assert!(server.messages(ana).contains(&"clicked:barrel".to_owned()));
    server.close_window(ana);
    server.tick();

    server.ticks(20);
    assert!(server.hold(ana, "diamond", 1));
    server.messages(ana);
    server.drop_held(ana);
    server.tick();
    assert!(server.player(ana).unwrap().inventory().held().is_some());
    assert_eq!(server.level().dropped_items().iter().count(), 0);
    let messages = server.messages(ana);
    assert!(messages.contains(&"keep diamonds".to_owned()));
    assert!(messages.contains(&"drop:diamond".to_owned()));

    assert!(server.hold(ana, "apple", 1));
    server.messages(ana);
    server.drop_held(ana);
    server.tick();
    assert!(server.player(ana).unwrap().inventory().held().is_none());
    assert_eq!(server.level().dropped_items().iter().count(), 1);
    assert!(server.messages(ana).contains(&"drop:apple".to_owned()));
}

#[test]
fn hurt_death_and_respawn_are_heard_and_hurt_can_refuse() {
    let mut server = server(GameMode::Survival, [plugin("hearing", hearing())]);
    let ana = server.join("Ana");
    let guard = server.join("Guard");
    let ben = server.join("Ben");
    server.tick();

    server.messages(ana);
    server.messages(guard);
    server.attack(guard, ana);
    server.tick();
    assert_eq!(server.player(ana).unwrap().health(), 20.0);
    assert!(server.messages(guard).contains(&"peace".to_owned()));
    assert!(server.messages(ana).contains(&"hurt:Guard:true".to_owned()));

    server.fall(ana, 25.0);
    server.tick();
    assert_eq!(server.player(ana).unwrap().health(), 20.0);
    let messages = server.messages(ana);
    assert!(messages.contains(&"soft landing".to_owned()));
    assert!(messages.contains(&"hurt:env:true".to_owned()));

    server.fall(ana, 18.0);
    server.ticks(15);
    assert!(server.player(ana).unwrap().health() < 10.0);
    assert!(server.hold(ben, "diamond_sword", 1));
    server.messages(ana);
    server.messages(ben);
    server.attack(ben, ana);
    server.tick();
    assert!(!server.player(ana).unwrap().is_alive());
    assert!(server.messages(ben).contains(&"death:Ana:Ben".to_owned()));
    assert!(server.messages(ana).contains(&"hurt:Ben:true".to_owned()));

    server.messages(ana);
    server.respawn(ana);
    server.tick();
    assert!(server.player(ana).unwrap().is_alive());
    assert!(server.messages(ana).contains(&"respawned".to_owned()));

    server.messages(ana);
    server.console("kill Ben");
    server.tick();
    assert!(server.messages(ana).contains(&"death:Ben:none".to_owned()));
}

#[test]
fn moved_only_fires_on_new_block_and_costs_no_call_when_not_exported() {
    let mut world = server(GameMode::Creative, [plugin("hearing", hearing())]);
    let ana = world.join("Ana");
    world.tick();
    world.messages(ana);

    world.walk_to(ana, [0.8, 64.0, 0.8]);
    world.tick();
    assert!(world.messages(ana).is_empty());

    world.walk_to(ana, [1.2, 64.0, 0.5]);
    world.tick();
    assert_eq!(world.messages(ana), ["moved:1,0"]);

    world.walk_to(ana, [1.8, 64.0, 0.8]);
    world.tick();
    assert!(world.messages(ana).is_empty());

    world.walk_to(ana, [1.5, 64.0, 1.3]);
    world.tick();
    assert_eq!(world.messages(ana), ["moved:1,1"]);

    let no_moved = handmade(
        r#"(data (i32.const 64) "\02\01\02ok")
        (func (export "xo1:event:chat") (call $send (i32.const 64) (i32.const 5)))"#,
    );
    let mut world = server(GameMode::Creative, [plugin("no_moved", &no_moved)]);
    let ana = world.join("Ana");
    world.tick();
    for step in 1..=5 {
        world.walk_to(ana, [step as f32 + 0.5, 64.0, 0.5]);
        world.tick();
    }
    world.messages(ana);
    world.say(ana, "hi");
    assert_eq!(world.messages(ana), ["ok"]);

    let traps_on_move = handmade(
        r#"(data (i32.const 64) "\02\01\02ok")
        (func (export "xo1:event:chat") (call $send (i32.const 64) (i32.const 5)))
        (func (export "xo1:event:moved") unreachable)"#,
    );
    let mut world = server(GameMode::Creative, [plugin("traps", &traps_on_move)]);
    let ana = world.join("Ana");
    world.tick();
    for offset in [0.6, 0.7, 0.8, 0.9] {
        world.walk_to(ana, [offset, 64.0, 0.5]);
        world.tick();
    }
    world.messages(ana);
    world.say(ana, "still here");
    assert_eq!(world.messages(ana), ["ok"]);
}

#[test]
fn without_drops_acts_like_allow_in_other_events() {
    let silent_allow = handmade(
        r#"(data (i32.const 64) "\02\05")
        (func (export "xo1:event:chat") (call $send (i32.const 64) (i32.const 2)))
        (func (export "xo1:event:click_block") (call $send (i32.const 64) (i32.const 2)))"#,
    );
    let mut server = server(GameMode::Creative, [plugin("silent", &silent_allow)]);
    let ana = server.join("Ana");
    server.console("fill 2 64 0 2 64 0 chest");
    server.tick();
    server.messages(ana);
    server.say(ana, "hello");
    assert_eq!(server.messages(ana), ["<Ana> hello"]);

    server.click_block(ana, [2, 64, 0]);
    server.tick();
    assert_eq!(
        server.player(ana).unwrap().open_container(),
        Some([2, 64, 0])
    );
}

#[test]
fn a_failed_plugin_only_blocks_the_call_where_it_failed() {
    let failing = handmade(
        r#"(func (export "xo1:event:click_block") unreachable)
        (func (export "xo1:event:drop_item") unreachable)
        (func (export "xo1:event:hurt") unreachable)
        (func (export "xo1:event:break_block") unreachable)"#,
    );
    let mut server = server(GameMode::Survival, [plugin("failing", &failing)]);
    let ana = server.join("Ana");
    let ben = server.join("Ben");
    server.console("fill 2 64 0 2 64 0 chest");
    server.console("fill 3 64 0 3 64 0 tnt");
    assert!(server.hold(ana, "apple", 1));
    server.tick();

    server.click_block(ana, [2, 64, 0]);
    server.tick();
    assert_eq!(server.player(ana).unwrap().open_container(), None);

    server.drop_held(ana);
    server.tick();
    assert!(server.player(ana).unwrap().inventory().held().is_some());

    server.attack(ben, ana);
    server.ticks(3);
    assert_eq!(server.player(ana).unwrap().health(), 20.0);

    server.drop_held(ana);
    server.tick();
    assert!(server.player(ana).unwrap().inventory().held().is_none());

    server.attack(ben, ana);
    server.tick();
    assert!(server.player(ana).unwrap().health() < 20.0);

    server.break_block(ana, [3, 64, 0]);
    server.tick();
    assert_eq!(server.block_at([3, 64, 0]), Some("minecraft:air"));

    server.click_block(ana, [2, 64, 0]);
    server.tick();
    assert_eq!(
        server.player(ana).unwrap().open_container(),
        Some([2, 64, 0])
    );
}

fn arena() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("arena");
        let plugin_crate = root
            .join("crates/plugin")
            .to_string_lossy()
            .replace('\\', "/");
        let manifest = format!(
            "[package]\nname = \"arena\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n\
            [lib]\ncrate-type = [\"cdylib\"]\n\n\
            [dependencies]\nxo = {{ package = \"xo-plugin\", path = \"{plugin_crate}\" }}\n\n\
            [profile.release]\nopt-level = \"s\"\nlto = true\nstrip = true\npanic = \"abort\"\n\n\
            [workspace]\n"
        );
        let source = r#"use std::cell::Cell;
use xo::*;

thread_local! {
    static DROPPED: Cell<u32> = const { Cell::new(0) };
}

struct Watch;

impl Drop for Watch {
    fn drop(&mut self) {
        DROPPED.with(|count| count.set(count.get() + 1));
    }
}

#[derive(Default)]
struct Arena {
    entered: u32,
}

#[event]
fn start() {
    if is_main_world() {
        fill([32, 120, 32], [47, 120, 47], "snow");
        set_block([50, 120, 50], "gold_block");
    }
}

#[event]
fn chat(player: Player) -> Answer {
    player.message(format!("judge_main:{}", is_main_world()));
    allow()
}

fn plain_enter(player: Player) {
    player.message("plain");
}

fn state_enter(player: Player, arena: &mut Arena) {
    arena.entered += 1;
    player.message(format!("entered:{}", arena.entered));
}

#[command("Opens the menu")]
fn menu(player: Player, arena: &mut Arena) {
    let watch = Watch;
    let menu = Menu::new("Spleef")
        .text(format!("Players waiting: {}", arena.entered))
        .button("Plain", plain_enter)
        .button_with_image("Play", "textures/items/diamond_shovel", state_enter)
        .button("Closure", move |who| {
            let _keep = &watch;
            who.message("closure");
        })
        .button("Not now", |_| {});
    player.show_menu(menu);
}

#[command("Opens another menu")]
fn replace_menu(player: Player) {
    let menu = Menu::new("Second").button("Fresh", |who| who.message("fresh"));
    player.show_menu(menu);
}

#[command("Opens an over-limit menu")]
fn bad_menu(player: Player, kind: String) {
    let menu = match kind.as_str() {
        "buttons" => {
            let mut menu = Menu::new("Many");
            for i in 0..65 {
                menu = menu.button(format!("b{i}"), |_| {});
            }
            menu
        }
        "title" => Menu::new("a".repeat(257)).button("Ok", |_| {}),
        "text" => Menu::new("Ok").text("a".repeat(4097)).button("Ok", |_| {}),
        "button" => Menu::new("Ok").button("a".repeat(257), |_| {}),
        "image" => Menu::new("Ok").button_with_image("Ok", "a".repeat(257), |_| {}),
        _ => Menu::new("Ok"),
    };
    player.show_menu(menu);
}

#[command("Reports plugin state")]
fn status(arena: &mut Arena) -> String {
    let dropped = DROPPED.with(Cell::get);
    format!(
        "entered:{} dropped:{dropped} main:{}",
        arena.entered,
        is_main_world()
    )
}

#[command("Tries invalid block edits")]
fn bad_edits() {
    set_block([0, 400, 0], "snow");
    set_block([0, -100, 0], "snow");
    fill([0, 120, 0], [16400, 120, 0], "snow");
}
"#;
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        let lock = std::fs::read_to_string(root.join("examples/welcome/Cargo.lock")).unwrap();
        let lock = lock.replace("\"welcome\"", "\"arena\"");
        std::fs::write(dir.join("Cargo.lock"), lock).unwrap();
        std::fs::write(dir.join("src/lib.rs"), source).unwrap();
        build(&dir, "arena")
    })
}

static MENU_FOLDER: Mutex<Vec<Plugin>> = Mutex::new(Vec::new());

fn change_menu_folder(plugins: Vec<Plugin>) {
    *MENU_FOLDER.lock().unwrap_or_else(PoisonError::into_inner) = plugins;
}

struct MenuFolder;

impl Module for MenuFolder {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options_from(|| {
            let plugins = MENU_FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(plugins.iter().cloned().collect::<Plugins>())
        })
    }
}

#[test]
fn menus_run_each_button_change_state_replace_close_and_drop_on_leave() {
    let mut server = server(GameMode::Survival, [plugin("arena", arena())]);
    let ana = server.join("Ana");
    let ben = server.join("Ben");
    server.tick();

    assert!(server.run(ana, "/menu").is_empty());
    let form = server.form(ana).unwrap();
    assert_eq!(form["title"], "Spleef");
    assert_eq!(form["content"], "Players waiting: 0");
    assert_eq!(form["elements"][1]["image"]["type"], "path");
    assert_eq!(
        form["elements"][1]["image"]["data"],
        "textures/items/diamond_shovel"
    );

    server.messages(ana);
    assert!(server.press_button(ana, "Plain"));
    assert_eq!(server.messages(ana), ["plain"]);
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:0 dropped:1 main:true"]
    );

    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.press_button(ana, "Play"));
    assert_eq!(server.messages(ana), ["entered:1"]);
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:1 dropped:2 main:true"]
    );

    assert!(server.run(ana, "/menu").is_empty());
    assert_eq!(server.form(ana).unwrap()["content"], "Players waiting: 1");
    assert!(server.press_button(ana, "Closure"));
    assert_eq!(server.messages(ana), ["closure"]);
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:1 dropped:3 main:true"]
    );

    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.press_button(ana, "Not now"));
    assert!(server.messages(ana).is_empty());
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:1 dropped:4 main:true"]
    );

    assert!(server.run(ana, "/menu").is_empty());
    server.close_form(ana);
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:1 dropped:5 main:true"]
    );

    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.run(ana, "/replace-menu").is_empty());
    assert_eq!(server.form(ana).unwrap()["title"], "Second");
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:1 dropped:6 main:true"]
    );
    assert!(!server.press_button(ana, "Play"));
    assert!(server.press_button(ana, "Fresh"));
    assert_eq!(server.messages(ana), ["fresh"]);

    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.form(ana).is_some());
    server.leave(ana);
    server.tick();
    assert_eq!(
        server.run(ben, "/status"),
        ["entered:1 dropped:7 main:true"]
    );

    for kind in ["buttons", "title", "text", "button", "image"] {
        assert!(server.run(ben, &format!("/bad-menu {kind}")).is_empty());
        assert_eq!(server.form(ben), None, "{kind}");
    }
    assert!(server.run(ben, "/bad-edits").is_empty());
    server.ticks(3);
    assert_eq!(
        server.run(ben, "/status"),
        ["entered:1 dropped:7 main:true"]
    );
}

#[test]
fn a_replaced_plugin_ignores_answers_to_its_previous_menu() {
    change_menu_folder(vec![plugin("arena", arena())]);
    let modules = Plugins::default().add_to(Modules::default().with(|| MenuFolder));
    let mut server = match TestServer::with_modules(GameMode::Survival, &modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    let ana = server.join("Ana");
    server.tick();

    assert!(server.run(ana, "/menu").is_empty());
    assert_eq!(server.form(ana).unwrap()["title"], "Spleef");

    let mut replaced = arena().to_vec();
    replaced.extend_from_slice(&[0, 3, 2, b'v', b'2']);
    change_menu_folder(vec![plugin("arena", &replaced)]);
    assert!(server.reload_options().is_ok());
    server.tick();

    server.messages(ana);
    assert!(server.press_button(ana, "Play"));
    assert!(server.messages(ana).is_empty());
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:0 dropped:0 main:true"]
    );

    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.press_button(ana, "Play"));
    assert_eq!(server.messages(ana), ["entered:1"]);
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:1 dropped:1 main:true"]
    );
}

#[test]
fn a_refused_menu_delivers_the_closed_answer_to_the_plugin() {
    struct Blocker;

    impl Module for Blocker {
        type Player = ();

        fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
            for _ in 0..MAX_PENDING_FORMS {
                level.show_menu(id, Menu::new("Busy").button("Ok", |_, _, _| {}));
            }
        }
    }

    let plugins: Plugins = [plugin("arena", arena())].into_iter().collect();
    let modules = plugins.add_to(Modules::default().with(|| Blocker));
    let mut server = match TestServer::with_modules(GameMode::Survival, &modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    let ana = server.join("Ana");
    server.tick();

    assert_eq!(server.form(ana).unwrap()["title"], "Busy");
    assert!(server.run(ana, "/menu").is_empty());
    assert_eq!(server.form(ana).unwrap()["title"], "Busy");
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:0 dropped:1 main:true"]
    );
}

#[test]
fn start_fills_unloaded_boxes_and_is_main_world_distinguishes_worlds() {
    let plugins: Plugins = [plugin("arena", arena())].into_iter().collect();
    let main_modules = plugins.clone().add_to(Modules::default());
    let mut server =
        match TestServer::with_modules(GameMode::Survival, &complete(main_modules, |_| true)) {
            Ok(server) => server,
            Err(err) => unreachable!("{err}"),
        };
    let sky_modules = plugins.add_to(Modules::default());
    assert!(
        server
            .add_world_with("sky", GameMode::Survival, |level| {
                sky_modules.install_in(level)
            })
            .is_ok()
    );
    server.start();
    server.ticks(3);

    assert_eq!(server.block_at([32, 120, 32]), Some("minecraft:snow"));
    assert_eq!(server.block_at([40, 120, 40]), Some("minecraft:snow"));
    assert_eq!(server.block_at([47, 120, 47]), Some("minecraft:snow"));
    assert_eq!(server.block_at([50, 120, 50]), Some("minecraft:gold_block"));
    assert_ne!(
        server
            .world("sky")
            .unwrap()
            .terrain()
            .name_at([40, 120, 40]),
        Some("minecraft:snow")
    );

    let ana = server.join("Ana");
    server.tick();
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:0 dropped:0 main:true"]
    );
    server.messages(ana);
    server.say(ana, "hello");
    server.tick();
    assert!(server.messages(ana).contains(&"judge_main:true".to_owned()));

    server.console("world tp sky Ana");
    server.ticks(5);
    assert_eq!(server.whereabouts(ana), Some("sky"));
    assert_eq!(
        server.run(ana, "/status"),
        ["entered:0 dropped:0 main:false"]
    );
    server.messages(ana);
    server.say(ana, "hello");
    server.tick();
    assert!(
        server
            .messages(ana)
            .contains(&"judge_main:false".to_owned())
    );
}
