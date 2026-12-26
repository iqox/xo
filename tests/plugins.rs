use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use xo_gameplay::with_features;
use xo_player::{
    Control, Effect, FIRST_PROJECTILE_ID, FIRST_PUPPET_ID, Feature, MAX_PENDING_FORMS, MAX_PUPPETS,
    Menu, Module, Modules, PlayerId, Setup, SetupError,
};
use xo_plugins::{Plugin, PluginError, Plugins};
use xo_protocol::{
    ACTOR_EVENT_HURT, ANIMATE_CRITICAL_HIT, ANIMATE_SWING_ARM, BELOW_NAME_SLOT,
    BLOCK_ACTION_PREDICT_DESTROY, BlockAction, Enchantment, GameMode, GamePacket, PLAYER_LIST_SLOT,
    ScoreChange, SetTitle, Skin,
};
use xo_testing::{GROUND, SPAWN, TestServer};

const FLOOR: [i32; 3] = [3, 63, 3];

fn welcome() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| example("welcome"))
}

fn example(name: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    build(&root.join("examples").join(name), name)
}

fn written(name: &str, source: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let welcome = root.join("examples/welcome");
    let kit = root.join("crates/plugin");
    let kit = kit.to_string_lossy().replace('\\', "/");
    let manifest = std::fs::read_to_string(welcome.join("Cargo.toml")).unwrap();
    let manifest = manifest
        .replace("../../crates/plugin", &kit)
        .replace("\"welcome\"", &format!("\"{name}\""));
    let lock = std::fs::read_to_string(welcome.join("Cargo.lock")).unwrap();
    let lock = lock.replace("\"welcome\"", &format!("\"{name}\""));
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join("Cargo.toml"), manifest).unwrap();
    std::fs::write(folder.join("Cargo.lock"), lock).unwrap();
    std::fs::write(folder.join("src/lib.rs"), source).unwrap();
    folder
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

const HEARING: &str = r#"use xo::*;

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
    if block.is("emerald_block") {
        return deny("no emerald");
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

fn hearing() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("hearing", HEARING), "hearing"))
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
    server.console("fill 2 64 1 2 64 1 emerald_block");
    assert!(server.hold(ana, "stone", 1));
    server.tick();
    server.messages(ana);
    server.click_block(ana, [2, 64, 1]);
    server.tick();
    assert_eq!(server.block_at([2, 65, 1]), Some("minecraft:air"));
    assert!(server.player(ana).unwrap().inventory().held().is_some());
    let messages = server.messages(ana);
    assert!(messages.contains(&"no emerald".to_owned()));
    assert!(messages.contains(&"clicked:emerald_block".to_owned()));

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

const ARENA: &str = r#"use std::cell::Cell;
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
        .button("Closure", move |who: Player| {
            let _keep = &watch;
            who.message("closure");
        })
        .button("Not now", |_| {});
    player.show_menu(menu);
}

#[command("Opens another menu")]
fn replace_menu(player: Player) {
    let menu = Menu::new("Second").button("Fresh", |who: Player| who.message("fresh"));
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
fn arena_state(arena: &mut Arena) -> String {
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

fn arena() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("arena", ARENA), "arena"))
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

    server.ticks(20);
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
        server.run(ana, "/arena-state"),
        ["entered:0 dropped:1 main:true"]
    );

    server.ticks(20);
    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.press_button(ana, "Play"));
    assert_eq!(server.messages(ana), ["entered:1"]);
    assert_eq!(
        server.run(ana, "/arena-state"),
        ["entered:1 dropped:2 main:true"]
    );

    server.ticks(20);
    assert!(server.run(ana, "/menu").is_empty());
    assert_eq!(server.form(ana).unwrap()["content"], "Players waiting: 1");
    assert!(server.press_button(ana, "Closure"));
    assert_eq!(server.messages(ana), ["closure"]);
    assert_eq!(
        server.run(ana, "/arena-state"),
        ["entered:1 dropped:3 main:true"]
    );

    server.ticks(20);
    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.press_button(ana, "Not now"));
    assert!(server.messages(ana).is_empty());
    assert_eq!(
        server.run(ana, "/arena-state"),
        ["entered:1 dropped:4 main:true"]
    );

    server.ticks(20);
    assert!(server.run(ana, "/menu").is_empty());
    server.close_form(ana);
    assert_eq!(
        server.run(ana, "/arena-state"),
        ["entered:1 dropped:5 main:true"]
    );

    server.ticks(20);
    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.run(ana, "/replace-menu").is_empty());
    assert_eq!(server.form(ana).unwrap()["title"], "Second");
    assert_eq!(
        server.run(ana, "/arena-state"),
        ["entered:1 dropped:6 main:true"]
    );
    assert!(!server.press_button(ana, "Play"));
    assert!(server.press_button(ana, "Fresh"));
    assert_eq!(server.messages(ana), ["fresh"]);

    server.ticks(20);
    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.form(ana).is_some());
    server.leave(ana);
    server.tick();
    assert_eq!(
        server.run(ben, "/arena-state"),
        ["entered:1 dropped:7 main:true"]
    );

    for kind in ["buttons", "title", "text", "button", "image"] {
        assert!(server.run(ben, &format!("/bad-menu {kind}")).is_empty());
        assert_eq!(server.form(ben), None, "{kind}");
    }
    assert!(server.run(ben, "/bad-edits").is_empty());
    server.ticks(3);
    assert_eq!(
        server.run(ben, "/arena-state"),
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
        server.run(ana, "/arena-state"),
        ["entered:0 dropped:0 main:true"]
    );

    assert!(server.run(ana, "/menu").is_empty());
    assert!(server.press_button(ana, "Play"));
    assert_eq!(server.messages(ana), ["entered:1"]);
    assert_eq!(
        server.run(ana, "/arena-state"),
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
        server.run(ana, "/arena-state"),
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
        server.run(ana, "/arena-state"),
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
        server.run(ana, "/arena-state"),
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

const CONFIGURED: &str = r#"use xo::*;

options! {
    "If the winner gets a prize"
    prize: bool = true,
    "Small count"
    small: u8 = 7,
    "Medium count"
    medium: u16 = 500,
    "Seconds before a match begins"
    countdown: u32 = 5,
    "Signed offset"
    offset: i32 = -12,
    "Speed multiplier"
    speed: f32 = 1.5,
    "Message with special characters"
    note: String = "Line 1\nLine \"2\" \\ tab\there",
}

#[derive(Default)]
struct Runs {
    starts: u32,
    calls: u32,
}

#[event]
fn start(runs: &mut Runs) {
    runs.starts += 1;
}

#[command("Shows the current options")]
fn show(runs: &mut Runs) -> String {
    runs.calls += 1;
    let o = options();
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{},{}",
        o.prize, o.small, o.medium, o.countdown, o.offset, o.speed, o.note, runs.starts, runs.calls
    )
}

#[event]
fn chat(message: String) -> Answer {
    if message == "check" {
        return deny(format!("{}:{}", options().countdown, options().prize));
    }
    allow()
}
"#;

fn configured() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("configured", CONFIGURED), "configured"))
}

#[test]
fn plugin_options_use_defaults_written_file_and_changed_values() {
    let base = plugin("configured", configured());
    assert!(base.has_options());
    let expected_default = "true|7|500|5|-12|1.5|Line 1\nLine \"2\" \\ tab\there|1,1";

    let mut world = server(GameMode::Creative, [base.clone()]);
    let ana = world.join("Ana");
    assert_eq!(world.run(ana, "/show"), [expected_default]);
    world.messages(ana);
    world.say(ana, "check");
    assert_eq!(world.messages(ana), ["5:true"]);

    let written = base.default_options().unwrap();
    assert!(written.contains("# Seconds before a match begins\ncountdown = 5\n"));
    assert!(written.contains("# Message with special characters\n"));
    let from_written = base.with_options(&written).unwrap();
    let mut world = server(GameMode::Creative, [from_written]);
    let ana = world.join("Ana");
    assert_eq!(world.run(ana, "/show"), [expected_default]);

    let changed = base
        .with_options(
            "prize = false\n\
            small = 255\n\
            medium = 65535\n\
            countdown = 4294967295\n\
            offset = -2147483648\n\
            speed = -2.25\n\
            note = \"Hi!\\nNext \\\"line\\\" \\\\ ok\"\n",
        )
        .unwrap();
    let mut world = server(GameMode::Creative, [changed]);
    let ana = world.join("Ana");
    assert_eq!(
        world.run(ana, "/show"),
        ["false|255|65535|4294967295|-2147483648|-2.25|Hi!\nNext \"line\" \\ ok|1,1"]
    );
    world.messages(ana);
    world.say(ana, "check");
    assert_eq!(world.messages(ana), ["4294967295:false"]);

    let partial = base.with_options("countdown = 12\nspeed = 2\n").unwrap();
    let mut world = server(GameMode::Creative, [partial]);
    let ana = world.join("Ana");
    assert_eq!(
        world.run(ana, "/show"),
        ["true|7|500|12|-12|2|Line 1\nLine \"2\" \\ tab\there|1,1"]
    );
}

#[test]
fn plugin_options_errors_name_file_option_and_expected() {
    let base = plugin("configured", configured());
    let cases = [
        ("extra = 1", "extra", "countdown"),
        ("prize = \"yes\"", "prize", "true or false"),
        ("small = \"ten\"", "small", "255"),
        ("small = 256", "small", "255"),
        ("small = -1", "small", "255"),
        ("medium = true", "medium", "65535"),
        ("medium = 65536", "medium", "65535"),
        ("medium = -1", "medium", "65535"),
        ("countdown = 1.5", "countdown", "4294967295"),
        ("countdown = -1", "countdown", "4294967295"),
        ("countdown = 4294967296", "countdown", "4294967295"),
        ("offset = \"no\"", "offset", "-2147483648"),
        ("offset = 2147483648", "offset", "2147483647"),
        ("offset = -2147483649", "offset", "-2147483648"),
        ("speed = true", "speed", "decimal"),
        ("speed = nan", "speed", "finite"),
        ("speed = inf", "speed", "finite"),
        ("speed = 1e300", "speed", "finite"),
        ("note = 42", "note", "text"),
    ];
    for (input, option, expected) in cases {
        let err = base.with_options(input).err().unwrap().to_string();
        assert!(
            err.contains("config/configured.toml")
                && err.contains(option)
                && err.contains(expected),
            "{input} -> {err}"
        );
    }
    let long_text = format!("note = \"{}\"", "a".repeat(4_097));
    let err = base.with_options(&long_text).err().unwrap().to_string();
    assert!(
        err.contains("config/configured.toml") && err.contains("note") && err.contains("4096"),
        "{err}"
    );
    let syntax = base.with_options("countdown = ").err().unwrap().to_string();
    assert!(syntax.contains("config/configured.toml"), "{syntax}");
}

static CONFIGURED_FOLDER: Mutex<Vec<Plugin>> = Mutex::new(Vec::new());

fn change_configured_folder(plugins: Vec<Plugin>) {
    *CONFIGURED_FOLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = plugins;
}

struct ConfiguredFolder;

impl Module for ConfiguredFolder {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options_from(|| {
            let plugins = CONFIGURED_FOLDER
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            Ok(plugins.iter().cloned().collect::<Plugins>())
        })
    }
}

#[test]
fn a_reload_changing_one_option_restarts_only_that_plugin() {
    let base = plugin("configured", configured());
    let initial = base.with_options("countdown = 5\n").unwrap();
    change_configured_folder(vec![plugin("welcome", welcome()), initial]);
    let modules = Plugins::default().add_to(Modules::default().with(|| ConfiguredFolder));
    let mut world = match TestServer::with_modules(GameMode::Creative, &modules) {
        Ok(world) => world,
        Err(err) => unreachable!("{err}"),
    };
    world.start();
    let ana = world.join("Ana");
    assert_eq!(world.run(ana, "/visits"), ["1 visits"]);
    assert_eq!(
        world.run(ana, "/show"),
        ["true|7|500|5|-12|1.5|Line 1\nLine \"2\" \\ tab\there|1,1"]
    );

    let updated = base.with_options("countdown = 9\n").unwrap();
    change_configured_folder(vec![plugin("welcome", welcome()), updated]);
    assert!(world.reload_options().is_ok());
    world.tick();
    assert_eq!(world.run(ana, "/visits"), ["1 visits"]);
    assert_eq!(
        world.run(ana, "/show"),
        ["true|7|500|9|-12|1.5|Line 1\nLine \"2\" \\ tab\there|1,1"]
    );

    let same_value = base.with_options("# still nine\ncountdown = 9\n").unwrap();
    change_configured_folder(vec![plugin("welcome", welcome()), same_value]);
    assert!(world.reload_options().is_ok());
    world.tick();
    assert_eq!(world.run(ana, "/visits"), ["1 visits"]);
    assert_eq!(
        world.run(ana, "/show"),
        ["true|7|500|9|-12|1.5|Line 1\nLine \"2\" \\ tab\there|1,2"]
    );
}

#[test]
fn untrusted_plugin_option_descriptions_are_checked() {
    let options_wasm = |bytes: &str, length: usize| {
        handmade(&format!(
            r#"(data (i32.const 64) "{bytes}")
            (func (export "xo1:event:start"))
            (func (export "xo1:options") (call $send (i32.const 64) (i32.const {length})))"#
        ))
    };

    let wrong_verdict = options_wasm(r"\02\00", 2);
    assert!(matches!(
        Plugin::load("wrong", &wrong_verdict),
        Err(PluginError::UnknownMessage)
    ));

    let bad_name = options_wasm(r"\02\06\01\03Bad\02ok\00\01", 12);
    assert!(matches!(
        Plugin::load("bad", &bad_name),
        Err(PluginError::InvalidOptions(_))
    ));

    let empty_name = options_wasm(r"\02\06\01\00\02ok\00\01", 9);
    assert!(matches!(
        Plugin::load("empty_name", &empty_name),
        Err(PluginError::InvalidOptions(_))
    ));

    let long_name_bytes = format!(r"\02\06\01\41{}\02ok\00\01", "a".repeat(65));
    let long_name = options_wasm(&long_name_bytes, 4 + 65 + 5);
    assert!(matches!(
        Plugin::load("long_name", &long_name),
        Err(PluginError::InvalidOptions(_))
    ));

    let duplicate = options_wasm(r"\02\06\02\01a\02ok\00\01\01a\02ok\00\00", 17);
    assert!(matches!(
        Plugin::load("dup", &duplicate),
        Err(PluginError::InvalidOptions(_))
    ));

    let nan_default = options_wasm(r"\02\06\01\01x\02ok\05\00\00\c0\7f", 13);
    assert!(matches!(
        Plugin::load("nan", &nan_default),
        Err(PluginError::InvalidOptions(_))
    ));

    let long_comment_bytes = format!(r"\02\06\01\01x\81\04{}\00\01", "a".repeat(513));
    let long_comment = options_wasm(&long_comment_bytes, 7 + 513 + 2);
    assert!(matches!(
        Plugin::load("long_comment", &long_comment),
        Err(PluginError::InvalidOptions(_))
    ));

    let long_text_bytes = format!(r"\02\06\01\01x\02ok\06\81\20{}", "a".repeat(4_097));
    let long_text = options_wasm(&long_text_bytes, 11 + 4_097);
    assert!(matches!(
        Plugin::load("long_text", &long_text),
        Err(PluginError::InvalidOptions(_))
    ));

    let mut too_many_bytes = String::from(r"\02\06\81\01");
    for index in 0..129 {
        too_many_bytes.push_str(&format!(r"\04a{index:03}\01c\00\01"));
    }
    let too_many = options_wasm(&too_many_bytes, 4 + 129 * 9);
    assert!(matches!(
        Plugin::load("too_many", &too_many),
        Err(PluginError::InvalidOptions(_))
    ));
}

#[test]
fn plugin_options_files_are_created_kept_and_checked_against_modules() {
    let root = std::env::temp_dir().join(format!("xo-plugin-opts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let plugins_dir = root.join("plugins");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::write(plugins_dir.join("configured.wasm"), configured()).unwrap();

    let loaded = xo_server::read_plugins(&plugins_dir, &config_dir, &["combat"]).unwrap();
    assert_eq!(loaded.iter().count(), 1);
    let file = config_dir.join("configured.toml");
    let created = std::fs::read_to_string(&file).unwrap();
    assert!(created.contains("# Seconds before a match begins\ncountdown = 5\n"));

    let edited = "# owned by server\ncountdown = 42\n";
    std::fs::write(&file, edited).unwrap();
    let reloaded = xo_server::read_plugins(&plugins_dir, &config_dir, &["combat"]).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
    let mut world = server(GameMode::Creative, reloaded.iter().cloned());
    let ana = world.join("Ana");
    assert_eq!(
        world.run(ana, "/show"),
        ["true|7|500|42|-12|1.5|Line 1\nLine \"2\" \\ tab\there|1,1"]
    );

    let collision = xo_server::read_plugins(&plugins_dir, &config_dir, &["configured"])
        .err()
        .unwrap()
        .to_string();
    assert!(collision.contains("configured"), "{collision}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unsupported_option_kind_fails_to_compile_with_clear_message() {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugins");
    let source = r#"use xo::*;

options! {
    "Not allowed"
    huge: u64 = 5,
}
"#;
    let folder = written("bad_option_kind", source);

    let output = Command::new(env!("CARGO"))
        .args(["check", "--locked", "--target", "wasm32-wasip1"])
        .arg("--manifest-path")
        .arg(folder.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("bool, u8, u16, u32, i32, f32, String"),
        "{stderr}"
    );
}

#[test]
fn a_plugin_cannot_take_memory_or_logs_without_a_limit() {
    let table = handmade(
        r#"(table 1000000 funcref)
        (func (export "xo1:event:start"))"#,
    );
    assert!(Plugin::load("table", &table).is_err());

    let noisy = handmade(
        r#"(data (i32.const 16) "\40\00\00\00\02\00\00\00")
        (data (i32.const 64) "hi")
        (func (export "xo1:event:start"))
        (func (export "_initialize")
            (loop $again
                (drop (call $write (i32.const 1) (i32.const 16) (i32.const 1) (i32.const 8)))
                (br $again)))"#,
    );
    let error = Plugin::load("noisy", &noisy).err().unwrap().to_string();
    assert!(error.contains("too much in one tick"), "{error}");

    let long = "a".repeat(257);
    let wordy = handmade(&format!(
        r#"(func (export "xo1:event:start"))
        (func (export "xo1:command:{long}") (call $send (i32.const 64) (i32.const 5)))
        (data (i32.const 64) "\02\04\00\00\00")"#
    ));
    assert!(matches!(
        Plugin::load("wordy", &wordy),
        Err(PluginError::InvalidCommand(_))
    ));
}

#[test]
fn a_plugin_that_never_reads_its_answers_is_stopped() {
    let text = "a".repeat(4_000);
    let hoarder = |times: u32| {
        let code = handmade(&format!(
            r#"(data (i32.const 64) "\02\06\01\01x\02ok\06\a0\1f{text}")
            (data (i32.const 8192) "\01\09")
            (func (export "xo1:options") (call $send (i32.const 64) (i32.const 4011)))
            (func (export "xo1:event:chat") (local $left i32)
                (local.set $left (i32.const {times}))
                (loop $again
                    (call $send (i32.const 8192) (i32.const 2))
                    (local.set $left (i32.sub (local.get $left) (i32.const 1)))
                    (br_if $again (local.get $left))))"#
        ));
        let plugin = plugin("hoarder", &code);
        let defaults = plugin.default_options().unwrap();
        plugin.with_options(&defaults).unwrap()
    };
    let says = |times| {
        let mut server = server(GameMode::Creative, [hoarder(times)]);
        let ana = server.join("Ana");
        server.say(ana, "hello");
        server.messages(ana).join(" ")
    };
    assert!(says(20).contains("hello"));
    assert!(says(100).contains("stopped working"));
}

const PATIENT: &str = r#"use xo::*;

#[derive(Default)]
struct Memory {
    is_started: bool,
    woken: u32,
}

#[event]
fn start(memory: &mut Memory) {
    memory.is_started = true;
}

#[command("Tells if it started")]
fn ready(memory: &mut Memory) -> String {
    format!("{} {}", memory.is_started, memory.woken)
}

#[command("Makes and cancels many timers")]
fn many() {
    for _ in 0..2000 {
        after(minutes(5), || {}).cancel();
    }
    after(2, |memory: &mut Memory| memory.woken += 1);
}
"#;

fn patient() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("patient", PATIENT), "patient"))
}

#[test]
fn cancelled_timers_leave_their_place() {
    let mut server = server(GameMode::Creative, [plugin("patient", patient())]);
    let ana = server.join("Ana");
    assert!(server.run(ana, "/many").is_empty());
    server.ticks(20);
    assert_eq!(server.run(ana, "/ready"), ["true 1"]);
}

static PATIENT_FOLDER: Mutex<Vec<Plugin>> = Mutex::new(Vec::new());

struct PatientFolder;

impl Module for PatientFolder {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options_from(|| {
            let plugins = PATIENT_FOLDER
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            Ok(plugins.iter().cloned().collect::<Plugins>())
        })
    }
}

#[test]
fn a_reloaded_plugin_starts_before_anything_else() {
    let modules = Plugins::default().add_to(Modules::default().with(|| PatientFolder));
    let mut server = match TestServer::with_modules(GameMode::Creative, &modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    let ana = server.join("Ana");
    *PATIENT_FOLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = vec![plugin("patient", patient())];
    assert!(server.reload_options().is_ok());
    assert_eq!(server.run(ana, "/ready"), ["true 0"]);
}

const SAVED_A: &str = r#"use xo::*;

static COINS: Saved<i64> = ranked("coins");
static LIVES: Saved<i64> = saved("lives");
static TITLE: Saved<String> = saved("title");
static VIP: Saved<bool> = saved("vip");
static BAD_UPPER: Saved<i64> = saved("Bad");
static BAD_EMPTY: Saved<i64> = saved("");
static BAD_CROSS: Saved<i64> = saved("b:coins");
static BAD_LONG: Saved<i64> =
    saved("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");

#[derive(Default)]
struct Seen {
    calls: u32,
    failed_ran: u32,
    answers: u32,
}

#[command("Adds coins")]
fn add_coins(player: Player, amount: i32) {
    COINS
        .add(player, i64::from(amount))
        .then_with(move |total, seen: &mut Seen| {
            seen.calls += 1;
            player.message(format!("coins:{total}:{}", seen.calls));
        });
}

#[command("Adds coins without reading")]
fn quiet_add(player: Player, amount: i32) {
    COINS.add(player, i64::from(amount));
}

#[command("Pays coins")]
fn buy(player: Player, price: u32) {
    COINS.take(player, price).then(move |is_paid| {
        player.message(format!("paid:{is_paid}"));
    });
}

#[command("Reads saved values")]
fn check_saved(player: Player) {
    COINS.get(player).then(move |coins| {
        player.message(format!("coins_get:{coins}"));
    });
    TITLE.get(player).then(move |title| {
        player.message(format!("title_get:{title}"));
    });
    VIP.get(player).then(move |vip| {
        player.message(format!("vip_get:{vip}"));
    });
    LIVES.get(player).then(move |lives| {
        player.message(format!("lives_get:{lives}"));
    });
}

#[command("Sets title and vip")]
fn set_meta(player: Player, title: String) {
    let is_vip = title == "King";
    TITLE.set(player, title).then(move |()| {
        player.message("title_set");
    });
    VIP.set(player, is_vip).then(move |()| {
        player.message("vip_set");
    });
}

#[command("Removes coins")]
fn clear_coins(player: Player) {
    COINS.remove(player).then(move |()| {
        player.message("removed");
    });
}

#[command("Lists top coins")]
fn top_coins(player: Player, count: u8) {
    COINS.top(count).then(move |best| {
        let text = best
            .into_iter()
            .map(|place| format!("{}={}", place.name, place.value))
            .collect::<Vec<_>>()
            .join(",");
        player.message(format!("top:{text}"));
    });
}

#[command("Adds server visits")]
fn server_add(player: Player, amount: i32) {
    COINS
        .add(SERVER, i64::from(amount))
        .then(move |total| {
            player.message(format!("server:{total}"));
        });
}

#[command("Reads server visits")]
fn server_get(player: Player) {
    COINS.get(SERVER).then(move |total| {
        player.message(format!("server_get:{total}"));
    });
}

#[command("Tries invalid requests")]
fn bad_saved(player: Player, seen: &mut Seen) {
    let _ = seen;
    BAD_UPPER.add(player, 1).then_with(|_, seen: &mut Seen| {
        seen.failed_ran += 1;
    });
    BAD_EMPTY.get(player).then_with(|_, seen: &mut Seen| {
        seen.failed_ran += 1;
    });
    BAD_CROSS.get(player).then_with(|_, seen: &mut Seen| {
        seen.failed_ran += 1;
    });
    BAD_LONG.set(player, 1).then_with(|_, seen: &mut Seen| {
        seen.failed_ran += 1;
    });
    LIVES.top(5).then_with(|_, seen: &mut Seen| {
        seen.failed_ran += 1;
    });
    TITLE
        .set(player, "x".repeat(4_097))
        .then_with(|_, seen: &mut Seen| {
            seen.failed_ran += 1;
        });
}

#[command("Sends 129 requests at once")]
fn flood_saved(player: Player) {
    for _ in 0..129 {
        COINS.add(player, 1).then_with(|_, seen: &mut Seen| {
            seen.answers += 1;
        });
    }
}

#[command("Reports counters")]
fn saved_stats(seen: &mut Seen) -> String {
    format!(
        "calls:{} failed_ran:{} answers:{}",
        seen.calls, seen.failed_ran, seen.answers
    )
}

#[command("Adds and crashes")]
fn add_and_crash(player: Player) {
    COINS.add(player, 10).then_with(|_, seen: &mut Seen| {
        seen.calls += 1;
    });
    core::arch::wasm32::unreachable();
}

#[event]
fn leave(player: Player) {
    COINS.add(player, 1).then_with(|_, seen: &mut Seen| {
        seen.answers += 1;
    });
}

#[event]
fn chat(player: Player, message: String) -> Answer {
    if message == "judge_add" {
        COINS.add(player, 3).then(move |total| {
            player.message(format!("judge:{total}"));
        });
    }
    allow()
}
"#;

const SAVED_B: &str = r#"use xo::*;

static COINS: Saved<i64> = ranked("coins");
static FROM_A: Saved<i64> = saved("a:coins");

#[command("Adds b coins")]
fn b_add(player: Player, amount: i32) {
    COINS.add(player, i64::from(amount)).then(move |total| {
        player.message(format!("b_coins:{total}"));
    });
}

#[command("Reads b coins")]
fn b_get(player: Player) {
    COINS.get(player).then(move |total| {
        player.message(format!("b_get:{total}"));
    });
}

#[command("Tries reading a coins")]
fn peek_a(player: Player) {
    FROM_A.get(player).then(move |total| {
        player.message(format!("peek:{total}"));
    });
}
"#;

fn saved_a() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("a", SAVED_A), "a"))
}

fn saved_b() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("b", SAVED_B), "b"))
}

#[test]
fn saved_data_adds_takes_gets_sets_removes_ranks_and_isolates_plugins() {
    let mut server = server(
        GameMode::Survival,
        [plugin("a", saved_a()), plugin("b", saved_b())],
    );
    let ana = server.join("Ana");
    let ben = server.join("Ben");
    let cleo = server.join("Cleo");
    server.messages(ana);
    server.messages(ben);
    server.messages(cleo);

    server.ticks(20);
    assert!(server.run(ana, "/check-saved").is_empty());
    assert_eq!(
        server.messages(ana),
        ["coins_get:0", "title_get:", "vip_get:false", "lives_get:0"]
    );

    server.ticks(20);
    assert!(server.run(ana, "/add-coins 15").is_empty());
    assert_eq!(server.messages(ana), ["coins:15:1"]);
    assert!(server.run(ana, "/quiet-add 5").is_empty());
    assert!(server.messages(ana).is_empty());

    server.ticks(20);
    assert!(server.run(ana, "/buy 30").is_empty());
    assert_eq!(server.messages(ana), ["paid:false"]);
    assert!(server.run(ana, "/buy 12").is_empty());
    assert_eq!(server.messages(ana), ["paid:true"]);

    server.ticks(20);
    assert!(server.run(ana, "/set-meta King").is_empty());
    assert_eq!(server.messages(ana), ["title_set", "vip_set"]);
    assert!(server.run(ana, "/check-saved").is_empty());
    assert_eq!(
        server.messages(ana),
        [
            "coins_get:8",
            "title_get:King",
            "vip_get:true",
            "lives_get:0"
        ]
    );

    server.ticks(20);
    assert!(server.run(ana, "/server-add 4").is_empty());
    assert!(server.run(ben, "/server-add 6").is_empty());
    assert!(server.run(ana, "/server-get").is_empty());
    assert_eq!(server.messages(ana), ["server:4", "server_get:10"]);
    assert_eq!(server.messages(ben), ["server:10"]);

    server.ticks(20);
    assert!(server.run(ben, "/add-coins 30").is_empty());
    assert!(server.run(cleo, "/add-coins 20").is_empty());
    assert!(server.run(ana, "/top-coins 2").is_empty());
    assert_eq!(server.messages(ana), ["top:Ben=30,Cleo=20"]);
    server.ticks(20);
    assert!(server.run(ana, "/top-coins 255").is_empty());
    assert_eq!(server.messages(ana), ["top:Ben=30,Cleo=20,Ana=8"]);

    server.ticks(20);
    assert!(server.run(ana, "/clear-coins").is_empty());
    assert_eq!(server.messages(ana), ["removed"]);
    assert!(server.run(ana, "/check-saved").is_empty());
    assert_eq!(
        server.messages(ana),
        [
            "coins_get:0",
            "title_get:King",
            "vip_get:true",
            "lives_get:0"
        ]
    );

    server.ticks(20);
    server.messages(ben);
    assert!(server.run(ben, "/b-get").is_empty());
    assert_eq!(server.messages(ben), ["b_get:0"]);
    assert!(server.run(ben, "/b-add 9").is_empty());
    assert_eq!(server.messages(ben), ["b_coins:9"]);
    assert!(server.run(ben, "/peek-a").is_empty());
    assert!(server.messages(ben).is_empty());

    server.ticks(20);
    assert!(server.run(ana, "/bad-saved").is_empty());
    server.leave(cleo);
    server.ticks(2);
    assert_eq!(
        server.run(ana, "/saved-stats"),
        ["calls:3 failed_ran:0 answers:1"]
    );

    server.messages(ana);
    server.say(ana, "judge_add");
    server.ticks(2);
    assert!(server.messages(ana).contains(&"judge:3".to_owned()));
}

#[test]
fn saved_data_limits_at_128_and_drops_answers_after_restart() {
    let mut server = server(GameMode::Survival, [plugin("a", saved_a())]);
    let ana = server.join("Ana");
    server.messages(ana);

    assert!(server.run(ana, "/flood-saved").is_empty());
    assert_eq!(
        server.run(ana, "/saved-stats"),
        ["calls:0 failed_ran:0 answers:128"]
    );
    assert!(server.run(ana, "/add-coins 1").is_empty());
    assert_eq!(server.messages(ana), ["coins:129:1"]);

    assert_eq!(server.run(ana, "/add-and-crash").len(), 1);
    server.tick();
    assert_eq!(
        server.run(ana, "/saved-stats"),
        ["calls:0 failed_ran:0 answers:0"]
    );
    assert!(server.run(ana, "/check-saved").is_empty());
    assert_eq!(
        server.messages(ana),
        [
            "coins_get:139",
            "title_get:",
            "vip_get:false",
            "lives_get:0"
        ]
    );
}

#[test]
fn two_worlds_add_to_the_same_saved_key() {
    let a_plugin = plugin("a", saved_a());
    let main_modules = Plugins::from_iter([a_plugin.clone()]).add_to(Modules::default());
    let mut server =
        TestServer::with_modules(GameMode::Survival, &complete(main_modules, |_| true)).unwrap();
    let sky_modules = Plugins::from_iter([a_plugin]).add_to(Modules::default());
    assert!(
        server
            .add_world_with("sky", GameMode::Survival, |level| {
                sky_modules.install_in(level)
            })
            .is_ok()
    );
    server.start();
    let ana = server.join("Ana");
    server.messages(ana);

    assert!(server.run(ana, "/server-add 5").is_empty());
    assert_eq!(server.messages(ana), ["server:5"]);

    server.console("world tp sky Ana");
    server.ticks(5);
    assert_eq!(server.whereabouts(ana), Some("sky"));
    server.messages(ana);

    assert!(server.run(ana, "/server-add 7").is_empty());
    assert_eq!(server.messages(ana), ["server:12"]);
}

#[test]
fn saved_data_survives_a_new_server() {
    let path = std::env::temp_dir().join(format!("xo-plugin-saved-{}.redb", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let a_plugin = plugin("a", saved_a());
    {
        let mut server = server(GameMode::Survival, [a_plugin.clone()]);
        server.keep_data_in(xo_storage::DataFile::open(&path).unwrap());
        let ana = server.join("Ana");
        server.messages(ana);
        assert!(server.run(ana, "/add-coins 42").is_empty());
        assert!(server.run(ana, "/set-meta King").is_empty());
        assert!(server.run(ana, "/server-add 7").is_empty());
        assert_eq!(
            server.messages(ana),
            ["coins:42:1", "title_set", "vip_set", "server:7"]
        );
    }
    let mut server = server(GameMode::Survival, [a_plugin]);
    server.keep_data_in(xo_storage::DataFile::open(&path).unwrap());
    let ana = server.join("Ana");
    server.messages(ana);
    assert!(server.run(ana, "/check-saved").is_empty());
    assert!(server.run(ana, "/server-get").is_empty());
    assert_eq!(
        server.messages(ana),
        [
            "coins_get:42",
            "title_get:King",
            "vip_get:true",
            "lives_get:0",
            "server_get:7",
        ]
    );
    drop(server);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn saved_data_is_written_when_nobody_waits_for_it() {
    let quiet = handmade(
        r#"(data (i32.const 64) "\00\15\01\01\04hits\00\01\0a")
        (global $is_done (mut i32) (i32.const 0))
        (func (export "xo1:event:join")
            (if (i32.eqz (global.get $is_done))
                (then (call $send (i32.const 64) (i32.const 12))))
            (global.set $is_done (i32.const 1)))"#,
    );
    let mut server = server(GameMode::Survival, [plugin("quiet", &quiet)]);
    server.join("Ana");
    server.tick();
    let stored = server
        .ledger()
        .read(&[(xo_player::Owner::Server, "quiet:hits".into())])
        .unwrap();
    assert_eq!(
        stored[0].clone().unwrap().unwrap().value,
        xo_player::DataValue::Number(5)
    );
}

const DUELIST: &str = r#"use xo::*;

#[command("Equips armour, effects and food")]
fn kit_up(player: Player) {
    player.set_armour(Armour::Head, "iron_helmet");
    player.set_armour(
        Armour::Chest,
        Item::new("iron_chestplate").enchant("protection", 2),
    );
    player.set_armour(Armour::Legs, "iron_leggings");
    player.set_armour(Armour::Feet, "iron_boots");
    player.add_effect(Effect::Regeneration, 2, seconds(5));
    player.add_effect(Effect::Speed, 1, seconds(10));
    player.set_food(19);
}

#[command("Clears effects and helmet")]
fn clear_fx(player: Player) {
    player.clear_effects();
    player.set_armour(Armour::Head, None);
}

#[command("Counts and takes arrows")]
fn spend_arrows(player: Player, amount: u32) -> String {
    let before = player.count_item("arrow");
    let taken = player.take_item("arrow", amount);
    let after = player.count_item("arrow");
    format!("{before}:{taken}:{after}")
}

#[command("Starts an ender pearl cooldown")]
fn cooldown_item(player: Player, ticks: u32) -> String {
    let before = player.is_cooling_down("ender_pearl");
    player.cool_down("ender_pearl", ticks);
    let after = player.is_cooling_down("ender_pearl");
    format!("{before}:{after}")
}

#[command("Hurts and pushes a player")]
fn strike_player(player: Player, amount: f32) {
    player.hurt(amount);
    player.push([0.5, 0.4, 0.0]);
}

#[command("Throws projectiles")]
fn shoot(player: Player, kind: String) {
    match kind.as_str() {
        "arrow" => player.throw(Projectile::arrow(), 2.0),
        "snowball" => player.throw(Projectile::new("snowball").gravity(0.03).drag(0.01), 1.5),
        "flood" => {
            for _ in 0..70 {
                player.throw(Projectile::snowball(), 1.5);
            }
        }
        _ => {}
    }
}

#[command("Reads look direction")]
fn look(player: Player) -> String {
    match player.look_direction() {
        Some([x, y, z]) => format!("{x:.2},{y:.2},{z:.2}"),
        None => "none".to_owned(),
    }
}

#[command("Configures combat rules and scoreboards")]
fn setup_arena() {
    set_combat(
        Combat::new()
            .delay(4)
            .push(0.5, 0.3)
            .reach(4.5)
            .fall_damage(false)
            .falls(5.0, 2.0)
            .instant_respawn(true)
            .keep_items(true),
    );
    show_health_below_names("HP");
    show_scores_in_list("Duels won");
}

#[command("Triggers an explosion")]
fn blast(x: f32, y: f32, z: f32, power: f32) {
    explode([x, y, z], power);
}

#[command("Triggers many explosions")]
fn blast_flood() {
    for step in 0..12 {
        explode([0.5 + step as f32 * 4.0, 64.0, 10.0], 1.5);
    }
}

#[command("Sets player score")]
fn award(player: Player, score: i32) {
    player.set_score(score);
}

#[command("Tries bad values through the kit")]
fn bad_combat(player: Player) -> String {
    player.set_armour(Armour::Head, "unicorn");
    player.set_food(255);
    player.hurt(-5.0);
    player.hurt(f32::NAN);
    player.hurt(f32::INFINITY);
    player.push([f32::INFINITY, 0.0, 0.0]);
    player.push([500.0, 0.0, 0.0]);
    player.throw(Projectile::new("bad name"), 1.5);
    player.throw(Projectile::arrow().gravity(f32::NAN), 1.5);
    player.throw(Projectile::arrow(), 50.0);
    player.throw(Projectile::arrow(), -1.0);
    explode([0.5, 64.0, 0.5], -1.0);
    explode([0.5, 64.0, 0.5], f32::NAN);
    explode([0.5, 64.0, 0.5], 100.0);
    set_combat(Combat::new().reach(f32::NAN));
    set_combat(Combat::new().falls(-1.0, 1.0));
    set_combat(Combat::new().push(f32::INFINITY, 0.4));
    let count = player.count_item("unicorn");
    let taken = player.take_item("unicorn", 1);
    player.cool_down("unicorn", 10);
    let cool = player.is_cooling_down("unicorn");
    format!("{count}:{taken}:{cool}")
}

#[event]
fn chat(player: Player, message: String) -> Answer {
    if message == "judge_check" {
        let taken = player.take_item("arrow", 1);
        let count = player.count_item("arrow");
        let cool = player.is_cooling_down("ender_pearl");
        let dir = player.look_direction().is_some();
        return deny(format!("{taken}:{count}:{cool}:{dir}"));
    }
    allow()
}

#[event]
fn hurt(player: Player) -> Answer {
    if player.held_item().is_some_and(|item| item.is("shield")) {
        return deny("shielded");
    }
    allow()
}
"#;

fn duelist() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("duelist", DUELIST), "duelist"))
}

#[test]
fn plugin_armour_effects_food_inventory_and_cooldowns_work() {
    let mut server = server(GameMode::Survival, [plugin("duelist", duelist())]);
    let ana = server.join("Ana");
    assert!(server.hold(ana, "arrow", 5));
    server.tick();

    assert!(server.run(ana, "/kit-up").is_empty());
    let session = server.player(ana).unwrap();
    let armour = session.inventory().armour();
    assert_eq!(
        server.level().item_name(&armour[0].stack),
        Some("minecraft:iron_helmet")
    );
    assert_eq!(
        server.level().item_name(&armour[1].stack),
        Some("minecraft:iron_chestplate")
    );
    assert_eq!(
        armour[1].stack.enchantment_level(Enchantment::Protection),
        2
    );
    assert_eq!(
        server.level().item_name(&armour[2].stack),
        Some("minecraft:iron_leggings")
    );
    assert_eq!(
        server.level().item_name(&armour[3].stack),
        Some("minecraft:iron_boots")
    );
    assert_eq!(session.effect_level(Effect::Regeneration), 2);
    assert_eq!(session.effect_level(Effect::Speed), 1);
    assert_eq!(session.food(), 19);

    assert!(server.run(ana, "/clear-fx").is_empty());
    let session = server.player(ana).unwrap();
    assert_eq!(session.effect_level(Effect::Regeneration), 0);
    assert_eq!(session.effect_level(Effect::Speed), 0);
    assert_eq!(session.inventory().armour()[0].stack.count, 0);

    assert_eq!(server.run(ana, "/spend-arrows 2"), ["5:true:3"]);
    assert_eq!(server.run(ana, "/spend-arrows 10"), ["3:false:3"]);

    assert_eq!(server.run(ana, "/cooldown-item 60"), ["false:true"]);
    assert_eq!(server.run(ana, "/cooldown-item 2"), ["true:true"]);
    server.ticks(3);
    assert_eq!(server.run(ana, "/cooldown-item 0"), ["false:false"]);

    assert_eq!(server.run(ana, "/cooldown-item 60"), ["false:true"]);
    server.messages(ana);
    server.say(ana, "judge_check");
    assert_eq!(server.messages(ana), ["false:0:false:true"]);
    assert_eq!(server.run(ana, "/spend-arrows 0"), ["3:true:3"]);
}

#[test]
fn plugin_combat_hurt_push_throw_explode_scores_and_aim_work() {
    let mut server = server(GameMode::Survival, [plugin("duelist", duelist())]);
    let ana = server.join("Ana");
    let leo = server.join("Leo");
    server.walk_to(leo, [0.5, 64.0, 5.0]);
    server.ticks(3);
    server.packets(ana);
    server.packets(leo);

    assert!(server.run(ana, "/strike-player 4.0").is_empty());
    let ana_packets = server.packets(ana);
    assert_eq!(server.player(ana).unwrap().health(), 16.0);
    assert!(ana_packets.iter().any(|packet| {
        matches!(packet, GamePacket::SetActorMotion(motion) if motion.velocity == [0.5, 0.4, 0.0])
    }));
    assert!(ana_packets.iter().any(|packet| {
        matches!(packet, GamePacket::ActorEvent(event) if event.event == ACTOR_EVENT_HURT)
    }));

    assert!(server.hold(ana, "shield", 1));
    assert!(server.run(ana, "/strike-player 4.0").is_empty());
    assert_eq!(server.player(ana).unwrap().health(), 16.0);

    server.input(ana, |input| {
        input.pitch = 0.0;
        input.yaw = 0.0;
    });
    let looked = server.run(ana, "/look");
    let parts: Vec<f32> = looked[0].split(',').map(|s| s.parse().unwrap()).collect();
    assert!(parts[0].abs() < 0.01 && parts[1].abs() < 0.01 && (parts[2] - 1.0).abs() < 0.01);

    server.packets(leo);
    assert!(server.run(ana, "/shoot snowball").is_empty());
    server.tick();
    assert!(server.packets(leo).iter().any(|packet| {
        matches!(
            packet,
            GamePacket::AddActor(actor)
                if actor.kind == "minecraft:snowball" && actor.runtime_id >= FIRST_PROJECTILE_ID
        )
    }));

    assert!(server.run(ana, "/shoot arrow").is_empty());
    server.tick();
    assert!(server.packets(leo).iter().any(|packet| {
        matches!(
            packet,
            GamePacket::AddActor(actor)
                if actor.kind == "minecraft:arrow" && actor.runtime_id >= FIRST_PROJECTILE_ID
        )
    }));

    server.packets(leo);
    assert!(server.run(ana, "/shoot flood").is_empty());
    server.tick();
    let thrown = server
        .packets(leo)
        .iter()
        .filter(|packet| {
            matches!(
                packet,
                GamePacket::AddActor(actor) if actor.runtime_id >= FIRST_PROJECTILE_ID
            )
        })
        .count();
    assert_eq!(thrown, 64);

    assert!(server.run(ana, "/setup-arena").is_empty());
    assert!(server.run(ana, "/award 5").is_empty());
    server.packets(ana);
    server.tick();
    let score_packets = server.packets(ana);
    assert!(score_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetDisplayObjective(obj)
                if obj.slot == BELOW_NAME_SLOT && obj.title == "HP"
        )
    }));
    assert!(score_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetDisplayObjective(obj)
                if obj.slot == PLAYER_LIST_SLOT && obj.title == "Duels won"
        )
    }));
    assert!(score_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetScore(changes)
                if changes.iter().any(|change| matches!(
                    change,
                    ScoreChange::SetPlayer { objective: "xo_list", score: 5, .. }
                ))
        )
    }));

    server.fall(ana, 10.0);
    assert_eq!(server.player(ana).unwrap().health(), 16.0);

    assert!(server.hold(leo, "apple", 2));
    server.console("kill Leo");
    server.tick();
    assert!(server.player(leo).unwrap().is_alive());
    assert_eq!(
        server
            .player(leo)
            .unwrap()
            .inventory()
            .held()
            .map(|s| s.count),
        Some(2)
    );

    server.walk_to(leo, [0.5, 64.0, 5.0]);
    server.ticks(100);
    server.console("fill 0 64 6 0 64 6 white_wool");
    server.tick();
    assert_eq!(server.block_at([0, 64, 6]), Some("minecraft:white_wool"));
    server.packets(leo);
    assert!(server.run(ana, "/blast 2.5 64.5 6.5 2.0").is_empty());
    server.tick();
    assert_eq!(server.block_at([0, 64, 6]), Some("minecraft:air"));
    assert!(server.player(leo).unwrap().health() < 20.0);
    let blast_packets = server.packets(leo);
    assert!(
        blast_packets
            .iter()
            .any(|packet| matches!(packet, GamePacket::SetActorMotion(_)))
    );
    assert!(blast_packets.iter().any(|packet| {
        matches!(packet, GamePacket::PlaySound(sound) if sound.name == "random.explode")
    }));

    server.packets(ana);
    assert!(server.run(ana, "/blast-flood").is_empty());
    let booms = server
        .packets(ana)
        .iter()
        .filter(|packet| {
            matches!(packet, GamePacket::PlaySound(sound) if sound.name == "random.explode")
        })
        .count();
    assert_eq!(booms, 8);
}

#[test]
fn bad_combat_and_arena_values_from_plugins_are_ignored() {
    let mut arena = server(GameMode::Survival, [plugin("duelist", duelist())]);
    let ana = arena.join("Ana");
    arena.tick();
    assert!(arena.run(ana, "/setup-arena").is_empty());
    assert!(arena.run(ana, "/kit-up").is_empty());
    let health_before = arena.player(ana).unwrap().health();
    arena.packets(ana);

    assert_eq!(arena.run(ana, "/bad-combat"), ["0:false:false"]);
    arena.tick();
    arena.fall(ana, 10.0);
    assert_eq!(arena.player(ana).unwrap().food(), 19);
    assert_eq!(arena.player(ana).unwrap().health(), health_before);
    let head = &arena.player(ana).unwrap().inventory().armour()[0].stack;
    assert_eq!(arena.level().item_name(head), Some("minecraft:iron_helmet"));
    assert!(!arena.packets(ana).iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetActorMotion(_) | GamePacket::AddActor(_) | GamePacket::PlaySound(_)
        )
    }));

    let long_label = format!(r"\00\20\81\02{}", "a".repeat(257));
    let handmade_bad = handmade(&format!(
        r#"(data (i32.const 64) "\00\16\01\63\01\0biron_helmet\01\00\00\00")
        (data (i32.const 128) "\00\19\01\ff")
        (data (i32.const 192) "\00\1a\01\00\00\c0\7f\00\00\00\00\00\00\00\00")
        (data (i32.const 256) "\00\1b\01\00\00\80\c0")
        (data (i32.const 320) "\00\1f\00\00\00\3f\00\00\80\42\00\00\00\3f\00\00\c8\42")
        (data (i32.const 384) "\00\22\01\01\0a\01\00\00\c0\7f\cd\cc\cc\3e\01\00\00\40\40\01\00\01\00\00\40\40\00\00\80\3f\01\01\01\01")
        (data (i32.const 448) "\00\17\01\07unicorn\02\64")
        (data (i32.const 512) "{long_label}")
        (func (export "xo1:event:join")
            (call $send (i32.const 64) (i32.const 20))
            (call $send (i32.const 128) (i32.const 4))
            (call $send (i32.const 192) (i32.const 15))
            (call $send (i32.const 256) (i32.const 7))
            (call $send (i32.const 320) (i32.const 18))
            (call $send (i32.const 384) (i32.const 34))
            (call $send (i32.const 448) (i32.const 13))
            (call $send (i32.const 512) (i32.const 261)))"#
    ));
    let mut world = server(GameMode::Survival, [plugin("bad", &handmade_bad)]);
    let ana = world.join("Ana");
    world.tick();
    assert_eq!(world.block_at([0, 63, 0]), Some("minecraft:stone"));
    let session = world.player(ana).unwrap();
    assert_eq!(session.health(), 20.0);
    assert_eq!(session.food(), 20);
    assert!(
        session
            .inventory()
            .armour()
            .iter()
            .all(|p| p.stack.count == 0)
    );
    assert!(!world.packets(ana).iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetActorMotion(_)
                | GamePacket::PlaySound(_)
                | GamePacket::SetDisplayObjective(_)
        )
    }));
    world.fall(ana, 10.0);
    assert_eq!(world.player(ana).unwrap().health(), 14.0);
}

const ARSENAL: &str = r#"use xo::*;

#[event]
fn use_item(player: Player, item: String) {
    if item == "blaze_rod" && player.take_item("blaze_rod", 1) {
        player.throw(Projectile::new("small_fireball"), 1.5);
    }
}

#[event]
fn release_item(player: Player, item: String, ticks: u32) {
    if item == "bow" && player.take_item("arrow", 1) {
        player.throw(Projectile::arrow(), ticks.min(20) as f32 * 0.15);
    }
}

#[event]
fn consume(player: Player, item: String) {
    if item == "golden_apple" {
        player.add_effect(Effect::Regeneration, 2, seconds(5));
    }
}

#[event]
fn click_player(player: Player, other: Player) {
    player.message(format!("you clicked {}", other.name()));
}

#[event]
fn projectile_hit(
    projectile: String,
    thrower: Option<Player>,
    player: Option<Player>,
    block: Option<Block>,
    velocity: [f32; 3],
) {
    let Some(thrower) = thrower else {
        return;
    };
    if let Some(player) = player {
        thrower.message(format!("{projectile} hit {}", player.name()));
        player.push([velocity[0] * 0.2, 0.4, velocity[2] * 0.2]);
    }
    if let Some(block) = block {
        thrower.message(format!("{projectile} hit {}", block.name()));
    }
}
"#;

fn arsenal() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("arsenal", ARSENAL), "arsenal"))
}

#[test]
fn a_plugin_makes_its_own_weapons() {
    let mut server = server(GameMode::Survival, [plugin("arsenal", arsenal())]);
    let ana = server.join("Ana");
    let leo = server.join("Leo");
    server.ticks(100);
    for step in 1..=20_u8 {
        server.walk_to(leo, [0.5, 64.0, 0.5 + 0.25 * f32::from(step)]);
        server.tick();
    }
    server.messages(ana);

    server.click_player(ana, leo);
    server.tick();
    assert_eq!(server.messages(ana), ["you clicked Leo"]);

    assert!(server.hold(ana, "blaze_rod", 2));
    server.tick();
    server.click_air(ana);
    server.ticks(20);
    assert_eq!(server.messages(ana), ["small_fireball hit Leo"]);
    let held = server.player(ana).unwrap().inventory().held();
    assert_eq!(held.map(|stack| stack.count), Some(1));
    assert!(server.packets(leo).iter().any(|packet| {
        matches!(packet, GamePacket::SetActorMotion(motion)
            if motion.runtime_id == leo && motion.velocity[2] > 0.0)
    }));

    server.input(ana, |input| input.pitch = 90.0);
    server.click_air(ana);
    server.ticks(20);
    let ground = server.messages(ana);
    assert_eq!(ground.len(), 1);
    assert!(ground[0].starts_with("small_fireball hit ") && ground[0] != "small_fireball hit Leo");
    server.input(ana, |input| input.pitch = 0.0);

    server.console("give Ana arrow 3");
    assert!(server.hold(ana, "bow", 1));
    server.tick();
    server.click_air(ana);
    server.ticks(20);
    server.send(
        ana,
        GamePacket::InventoryTransaction(xo_protocol::InventoryTransaction::ReleaseItem),
    );
    server.ticks(10);
    assert_eq!(server.messages(ana).last().unwrap(), "arrow hit Leo");

    assert!(server.hold(ana, "golden_apple", 1));
    server.tick();
    server.click_air(ana);
    server.ticks(32);
    server.click_air(ana);
    server.tick();
    let effect = server
        .player(ana)
        .unwrap()
        .effect_level(Effect::Regeneration);
    assert_eq!(effect, 2);
}

const GUARD: &str = r#"use std::collections::BTreeSet;
use xo::*;

#[derive(Default)]
struct Guard {
    protected: Vec<[i32; 3]>,
}

#[event]
fn start(guard: &mut Guard) {
    guard.protected.push([2, 65, 2]);
    guard.protected.push([2, 64, 5]);
}

#[command("Protects a block")]
fn protect(x: i32, y: i32, z: i32, guard: &mut Guard) {
    guard.protected.push([x, y, z]);
}

#[command("Checks block_at positions")]
fn check_block(x: i32, y: i32, z: i32) -> String {
    match block_at([x, y, z]) {
        Some(block) => format!("{}:{:?}", block.name(), block.positions()),
        None => "none".to_owned(),
    }
}

#[event]
fn break_block(player: Player, block: Block, guard: &mut Guard) -> Answer {
    let positions = block.positions();
    let unique: BTreeSet<[i32; 3]> = positions.iter().copied().collect();
    if positions.first() != Some(&block.position()) || unique.len() != positions.len() {
        return deny("bad positions");
    }
    if positions
        .iter()
        .any(|position| guard.protected.contains(position))
    {
        return deny("protected");
    }
    player.message(format!("broke:{}", positions.len()));
    allow()
}

#[event]
fn place_block(block: Block, guard: &mut Guard) -> Answer {
    let positions = block.positions();
    let unique: BTreeSet<[i32; 3]> = positions.iter().copied().collect();
    if positions.first() != Some(&block.position()) || unique.len() != positions.len() {
        return deny("bad positions");
    }
    if positions
        .iter()
        .any(|position| guard.protected.contains(position))
    {
        return deny("protected");
    }
    allow()
}

#[event]
fn click_block(player: Player, block: Block) -> Answer {
    player.message(format!("click:{:?}", block.positions()));
    allow()
}

#[event]
fn projectile_hit(thrower: Option<Player>, block: Option<Block>) {
    if let (Some(thrower), Some(block)) = (thrower, block) {
        thrower.message(format!("hit:{:?}", block.positions()));
    }
}
"#;

fn guard() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("guard", GUARD), "guard"))
}

#[test]
fn block_positions_protect_multiblock_parts_and_attached_blocks() {
    let mut server = server(GameMode::Creative, [plugin("guard", guard())]);
    let ana = server.join("Ana");
    server.tick();

    assert!(server.hold(ana, "wooden_door", 1));
    server.ticks(20);
    server.messages(ana);
    server.click_block(ana, [2, 63, 2]);
    server.tick();
    assert_eq!(server.block_at([2, 64, 2]), Some("minecraft:air"));
    assert_eq!(server.block_at([2, 65, 2]), Some("minecraft:air"));
    assert!(server.messages(ana).contains(&"protected".to_owned()));

    assert!(server.hold(ana, "bed", 1));
    server.ticks(20);
    server.messages(ana);
    server.click_block(ana, [2, 63, 4]);
    server.tick();
    assert_eq!(server.block_at([2, 64, 4]), Some("minecraft:air"));
    assert_eq!(server.block_at([2, 64, 5]), Some("minecraft:air"));
    assert!(server.messages(ana).contains(&"protected".to_owned()));

    assert!(server.hold(ana, "wooden_door", 1));
    server.click_block(ana, [4, 63, 2]);
    server.tick();
    assert_eq!(server.block_at([4, 64, 2]), Some("minecraft:wooden_door"));
    assert_eq!(server.block_at([4, 65, 2]), Some("minecraft:wooden_door"));
    assert!(server.run(ana, "/protect 4 65 2").is_empty());
    server.ticks(20);
    server.messages(ana);
    server.break_block(ana, [4, 64, 2]);
    server.tick();
    assert!(server.messages(ana).contains(&"protected".to_owned()));
    assert_eq!(server.block_at([4, 64, 2]), Some("minecraft:wooden_door"));
    assert_eq!(server.block_at([4, 65, 2]), Some("minecraft:wooden_door"));

    assert!(server.hold(ana, "bed", 1));
    server.click_block(ana, [6, 63, 2]);
    server.tick();
    assert_eq!(server.block_at([6, 64, 2]), Some("minecraft:bed"));
    assert_eq!(server.block_at([6, 64, 3]), Some("minecraft:bed"));
    assert!(server.run(ana, "/protect 6 64 3").is_empty());
    server.ticks(20);
    server.messages(ana);
    server.break_block(ana, [6, 64, 2]);
    server.tick();
    assert!(server.messages(ana).contains(&"protected".to_owned()));
    assert_eq!(server.block_at([6, 64, 2]), Some("minecraft:bed"));
    assert_eq!(server.block_at([6, 64, 3]), Some("minecraft:bed"));

    server.console("fill 8 64 2 8 64 2 stone");
    server.console("fill 8 64 -2 8 64 -2 stone");
    assert!(server.hold(ana, "torch", 2));
    server.click_block(ana, [8, 64, 2]);
    server.click_face(ana, [8, 64, -2], 5);
    server.tick();
    assert_eq!(server.block_at([8, 65, 2]), Some("minecraft:torch"));
    assert_eq!(server.block_at([9, 64, -2]), Some("minecraft:torch"));
    assert!(server.run(ana, "/protect 8 65 2").is_empty());
    assert!(server.run(ana, "/protect 9 64 -2").is_empty());

    server.ticks(20);
    server.messages(ana);
    server.break_block(ana, [8, 64, 2]);
    server.tick();
    assert!(server.messages(ana).contains(&"protected".to_owned()));
    assert_eq!(server.block_at([8, 64, 2]), Some("minecraft:stone"));
    assert_eq!(server.block_at([8, 65, 2]), Some("minecraft:torch"));

    server.ticks(20);
    server.messages(ana);
    server.break_block(ana, [8, 64, -2]);
    server.tick();
    assert!(server.messages(ana).contains(&"protected".to_owned()));
    assert_eq!(server.block_at([8, 64, -2]), Some("minecraft:stone"));
    assert_eq!(server.block_at([9, 64, -2]), Some("minecraft:torch"));

    assert_eq!(
        server.run(ana, "/check-block 8 64 2"),
        ["stone:[[8, 64, 2]]"]
    );
    server.console("fill 4 64 -2 4 64 -2 chest");
    server.tick();
    server.ticks(20);
    server.messages(ana);
    server.click_block(ana, [4, 64, -2]);
    server.tick();
    assert!(
        server
            .messages(ana)
            .contains(&"click:[[4, 64, -2]]".to_owned())
    );
    server.close_window(ana);
    server.tick();

    assert!(server.hold(ana, "snowball", 1));
    server.tick();
    server.input(ana, |input| input.pitch = 90.0);
    server.ticks(20);
    server.messages(ana);
    server.click_air(ana);
    server.ticks(20);
    assert!(
        server
            .messages(ana)
            .iter()
            .any(|msg| msg == "hit:[[0, 63, 0]]")
    );
}

#[test]
fn break_block_refuses_more_than_64_positions_only_when_heard() {
    let mut world = server(GameMode::Creative, [plugin("guard", guard())]);
    let ana = world.join("Ana");
    world.console("fill 3 64 -4 3 127 -4 white_carpet");
    world.tick();
    world.messages(ana);
    world.break_block(ana, [3, 64, -4]);
    world.tick();
    assert_eq!(world.block_at([3, 64, -4]), Some("minecraft:air"));
    assert!(world.messages(ana).contains(&"broke:64".to_owned()));

    world.console("fill 5 64 -4 5 128 -4 white_carpet");
    world.tick();
    world.messages(ana);
    world.break_block(ana, [5, 64, -4]);
    world.tick();
    assert_eq!(world.block_at([5, 64, -4]), Some("minecraft:white_carpet"));
    assert_eq!(world.block_at([5, 128, -4]), Some("minecraft:white_carpet"));
    assert!(!world.messages(ana).is_empty());

    let mut plain = server(GameMode::Creative, [plugin("patient", patient())]);
    let ana = plain.join("Ana");
    plain.console("fill 5 64 -4 5 128 -4 white_carpet");
    plain.tick();
    plain.break_block(ana, [5, 64, -4]);
    plain.tick();
    assert_eq!(plain.block_at([5, 64, -4]), Some("minecraft:air"));
}

const CUSTOM_WORLD: &str = r#"use xo::*;

#[event]
fn prepare() {
    turn_off(Feature::Projectiles);
    add_item(
        CustomItem::new("play:token")
            .name("Token")
            .icon("token")
            .max_stack(8),
    );
    add_block(
        CustomBlock::new("play:pad")
            .name("Pad")
            .texture("pad")
            .seconds_to_break(0.5)
            .property("play:on", [false, true])
            .when("play:on", true, |look| look.light(15).texture("pad_on")),
    );
    broadcast("from_prepare");
    set_block([0, 64, 0], "snow");
}

#[event]
fn click_block(player: Player, block: Block) -> Answer {
    if block.is("play:pad")
        && let Some(on) = block.flag("play:on")
    {
        set_block(block.position(), block.with("play:on", !on));
    }
    if block.is("oak_log")
        && let Some(axis) = block.text("pillar_axis")
    {
        player.message(format!("axis:{axis}"));
        set_block(block.position(), block.with("pillar_axis", "x"));
    }
    allow()
}

#[command("Reads and flips a block property")]
fn flip(x: i32, y: i32, z: i32) -> String {
    let Some(block) = block_at([x, y, z]) else {
        return "none".to_owned();
    };
    if let Some(growth) = block.number("growth") {
        set_block([x, y, z], block.with("growth", growth + 2));
        return format!("growth:{growth}");
    }
    if let Some(on) = block.flag("play:on") {
        set_block([x, y, z], block.with("play:on", !on));
        return format!("on:{on}");
    }
    "other".to_owned()
}

#[command("Tries bad property updates")]
fn bad_props(x: i32, y: i32, z: i32) {
    if let Some(block) = block_at([x, y, z]) {
        set_block([x, y, z], block.with("missing", true));
        set_block([x, y, z], block.with("growth", 999));
        set_block([x, y, z], block.with("pillar_axis", "invalid"));
    }
}

#[command("Tries prepare orders during play")]
fn late_prepare() {
    turn_off(Feature::Combat);
    add_item(CustomItem::new("late:gem"));
    add_block(CustomBlock::new("late:box"));
}
"#;

fn custom_world() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("custom_world", CUSTOM_WORLD), "custom_world"))
}

#[test]
fn prepare_adds_content_turns_off_features_and_handles_vanilla_properties() {
    let mut server = server(GameMode::Survival, [plugin("custom_world", custom_world())]);
    let ana = server.join("Ana");
    server.tick();
    assert_eq!(server.block_at([0, 64, 0]), Some("minecraft:air"));

    assert!(server.hold(ana, "snowball", 1));
    server.click_air(ana);
    server.ticks(3);
    assert!(
        !server
            .packets(ana)
            .iter()
            .any(|packet| matches!(packet, GamePacket::AddActor(_)))
    );

    server.console("fill 4 64 0 4 64 0 oak_log");
    server.tick();
    server.messages(ana);
    server.click_block(ana, [4, 64, 0]);
    server.tick();
    assert_eq!(server.messages(ana), ["axis:y"]);
    let log = server.level().world().block([4, 64, 0]).unwrap();
    let axis = server
        .level()
        .terrain()
        .properties(log)
        .get("pillar_axis")
        .cloned();
    assert_eq!(axis, Some(xo_player::PropertyValue::Text("x".to_owned())));

    server.console("fill 5 64 0 5 64 0 wheat");
    server.tick();
    assert_eq!(server.run(ana, "/flip 5 64 0"), ["growth:0"]);
    let wheat = server.level().world().block([5, 64, 0]).unwrap();
    assert_eq!(server.level().block_property(wheat, "growth"), Some(2));
    assert!(server.run(ana, "/bad-props 5 64 0").is_empty());
    assert_eq!(
        server
            .level()
            .block_property(server.level().world().block([5, 64, 0]).unwrap(), "growth"),
        Some(2)
    );

    assert!(server.hold(ana, "play:pad", 1));
    server.click_block(ana, [6, GROUND, 0]);
    assert_eq!(server.block_at([6, GROUND + 1, 0]), Some("play:pad"));
    assert_eq!(
        server.run(ana, &format!("/flip 6 {} 0", GROUND + 1)),
        ["on:false"]
    );
    let pad = server.level().world().block([6, GROUND + 1, 0]).unwrap();
    assert_eq!(server.level().block_property(pad, "play:on"), Some(1));

    assert!(server.run(ana, "/late-prepare").is_empty());
    assert!(server.level().item("late:gem", 1).is_none());
    assert!(server.level().block("late:box").is_none());
}

#[test]
fn bad_prepare_items_blocks_and_too_many_are_refused() {
    let cases = [
        (
            "bad_item_name",
            r#"use xo::*;
#[event]
fn prepare() {
    add_item(CustomItem::new("gem"));
}
"#,
            "gem",
        ),
        (
            "vanilla_item_name",
            r#"use xo::*;
#[event]
fn prepare() {
    add_item(CustomItem::new("minecraft:gem"));
}
"#,
            "minecraft:gem",
        ),
        (
            "bad_item_stack",
            r#"use xo::*;
#[event]
fn prepare() {
    add_item(CustomItem::new("ruby:gem").max_stack(65));
}
"#,
            "ruby:gem",
        ),
        (
            "bad_block_name",
            r#"use xo::*;
#[event]
fn prepare() {
    add_block(CustomBlock::new("lamp"));
}
"#,
            "lamp",
        ),
        (
            "bad_block_seconds",
            r#"use xo::*;
#[event]
fn prepare() {
    add_block(CustomBlock::new("ruby:lamp").seconds_to_break(f32::NAN));
}
"#,
            "ruby:lamp",
        ),
        (
            "bad_block_light",
            r#"use xo::*;
#[event]
fn prepare() {
    add_block(CustomBlock::new("ruby:lamp").light(16));
}
"#,
            "ruby:lamp",
        ),
        (
            "bad_block_when",
            r#"use xo::*;
#[event]
fn prepare() {
    add_block(
        CustomBlock::new("ruby:lamp")
            .property("ruby:lit", [0, 1])
            .when("ruby:lit", 2, |look| look),
    );
}
"#,
            "ruby:lamp",
        ),
        (
            "too_many_items",
            r#"use xo::*;
#[event]
fn prepare() {
    for number in 0..1025 {
        add_item(CustomItem::new(format!("many:i{number}")));
    }
}
"#,
            "many:i1024",
        ),
        (
            "too_many_blocks",
            r#"use xo::*;
#[event]
fn prepare() {
    for number in 0..1025 {
        add_block(CustomBlock::new(format!("many:b{number}")));
    }
}
"#,
            "many:b1024",
        ),
    ];
    for (name, source, expected_item) in cases {
        let code = build(&written(name, source), name);
        let error = Plugin::load(name, &code).err().unwrap().to_string();
        assert!(
            error.contains(name) && error.contains(expected_item),
            "{name}: {error}"
        );
    }
}

#[test]
fn orders_outside_prepare_do_nothing_and_do_not_break_the_world() {
    let source = r#"use xo::*;

#[command("Tries setup orders outside prepare")]
fn cheat() {
    turn_off(Feature::Projectiles);
    add_item(CustomItem::new("cheat:gem"));
    add_block(CustomBlock::new("cheat:box"));
}
"#;
    let code = build(&written("outside_prepare", source), "outside_prepare");
    let mut server = server(GameMode::Survival, [plugin("outside_prepare", &code)]);
    let ana = server.join("Ana");
    assert!(server.run(ana, "/cheat").is_empty());
    server.tick();
    assert!(server.level().item("cheat:gem", 1).is_none());
    assert!(server.level().block("cheat:box").is_none());
    assert!(server.hold(ana, "snowball", 1));
    server.click_air(ana);
    server.ticks(3);
    assert!(
        server
            .packets(ana)
            .iter()
            .any(|packet| matches!(packet, GamePacket::AddActor(_)))
    );
}

fn with_custom_section(wasm: &[u8], name: &str, data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    push_leb_u32(&mut payload, u32::try_from(name.len()).unwrap());
    payload.extend_from_slice(name.as_bytes());
    payload.extend_from_slice(data);
    let mut out = wasm.to_vec();
    out.push(0);
    push_leb_u32(&mut out, u32::try_from(payload.len()).unwrap());
    out.extend_from_slice(&payload);
    out
}

fn push_leb_u32(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let mut byte = u8::try_from(value & 0x7f).unwrap();
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

#[test]
fn bad_resource_packs_in_plugins_are_refused() {
    let base = handmade(r#"(func (export "xo1:event:start"))"#);
    let damaged = with_custom_section(&base, "xo1:pack", b"not a zip");
    let err = Plugin::load("badpack", &damaged).err().unwrap().to_string();
    assert!(err.contains("badpack") && err.contains("zip"), "{err}");

    let pack = include_bytes!("../examples/ruby/ruby.mcpack");
    let once = with_custom_section(&base, "xo1:pack", pack);
    let loaded = Plugin::load("goodpack", &once).unwrap();
    let mut setup = Plugins::from_iter([loaded])
        .add_to(Modules::default())
        .prepare()
        .unwrap();
    assert!(setup.are_packs_required());
    assert_eq!(setup.take_packs().len(), 1);

    let twice = with_custom_section(&once, "xo1:pack", pack);
    let err = Plugin::load("twopacks", &twice).err().unwrap().to_string();
    assert!(err.contains("twopacks"), "{err}");
}

#[test]
fn reload_refuses_prepare_and_pack_changes_and_reloads_when_unchanged() {
    let make = |name: &str, prepare_body: &str, reply: &str| {
        let source = format!(
            r#"use xo::*;
#[event]
fn prepare() {{
    {prepare_body}
}}
#[command("Says something")]
fn say_version() -> &'static str {{
    "{reply}"
}}
"#
        );
        build(&written(name, &source), name)
    };
    let root = std::env::temp_dir().join(format!("xo-plugin-reload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let plugins_dir = root.join("plugins");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&plugins_dir).unwrap();

    let v1 = make(
        "itemed",
        r#"add_item(CustomItem::new("rel:gem").name("Gem"));"#,
        "v1",
    );
    std::fs::write(plugins_dir.join("itemed.wasm"), &v1).unwrap();
    let opened = xo_server::read_plugins(&plugins_dir, &config_dir, &[]).unwrap();

    let v2_same = make(
        "itemed",
        r#"add_item(CustomItem::new("rel:gem").name("Gem"));"#,
        "v2",
    );
    std::fs::write(plugins_dir.join("itemed.wasm"), &v2_same).unwrap();
    let reloaded = xo_server::reload_plugins(&plugins_dir, &config_dir, &[], &opened).unwrap();
    assert_eq!(reloaded.iter().count(), 1);

    let plain = build(
        &written(
            "plain_extra",
            r#"use xo::*;
#[command("Extra command")]
fn extra() -> &'static str {
    "ok"
}
"#,
        ),
        "plain_extra",
    );
    std::fs::write(plugins_dir.join("plain_extra.wasm"), &plain).unwrap();
    assert!(xo_server::reload_plugins(&plugins_dir, &config_dir, &[], &opened).is_ok());

    let v3_changed = make(
        "itemed",
        r#"add_item(CustomItem::new("rel:gem").name("Ruby"));"#,
        "v3",
    );
    std::fs::write(plugins_dir.join("itemed.wasm"), &v3_changed).unwrap();
    let err = xo_server::reload_plugins(&plugins_dir, &config_dir, &[], &opened)
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("itemed") && err.contains("opened again"),
        "{err}"
    );

    std::fs::write(plugins_dir.join("itemed.wasm"), &v2_same).unwrap();
    let new_with_item = build(
        &written(
            "late_item",
            r#"use xo::*;
options! {
    "Note"
    note: String = "hi",
}
#[event]
fn prepare() {
    add_item(CustomItem::new("rel:extra"));
}
"#,
        ),
        "late_item",
    );
    std::fs::write(plugins_dir.join("late_item.wasm"), &new_with_item).unwrap();
    let err = xo_server::reload_plugins(&plugins_dir, &config_dir, &[], &opened)
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("late_item") && err.contains("opened again"),
        "{err}"
    );
    assert!(!config_dir.join("late_item.toml").exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn two_plugins_can_build_in_the_same_far_place() {
    let builder = |name: &str, block: &str| {
        let source = format!(
            r#"use xo::*;
#[command("Builds")]
fn {name}() {{
    fill([400, 70, 400], [402, 70, 402], "{block}");
}}
"#
        );
        plugin(name, &build(&written(name, &source), name))
    };
    let plugins = [
        builder("first_one", "stone"),
        builder("second_one", "gold_block"),
    ];
    let mut server = server(GameMode::Creative, plugins);
    let ana = server.join("Ana");
    server.run(ana, "/first-one");
    server.run(ana, "/second-one");
    server.ticks(5);
    server.console("tp Ana 400 80 400");
    server.ticks(5);
    assert_eq!(
        server.block_at([401, 70, 401]),
        Some("minecraft:gold_block")
    );
}

const HUNTER: &str = r#"use xo::*;

const SKIN: [u8; 64 * 64 * 4] = [0x80; 64 * 64 * 4];

#[derive(Default)]
struct Hunt {
    bot: Option<Player>,
    target: Option<Player>,
    swings: u32,
    hits: u32,
    last_amount: f32,
    ticks: u32,
}

#[command("Spawns a hunter bot")]
fn spawn_hunter(player: Player, hunt: &mut Hunt) -> String {
    let bot = Bot::new("Bot")
        .name_tag("Vantorio")
        .skin(&SKIN)
        .at([10.5, 64.0, 0.5])
        .facing(90.0)
        .delay(2)
        .spawn();
    hunt.bot = bot;
    hunt.target = Some(player);
    let Some(bot) = bot else {
        return "none".to_owned();
    };
    let bot_rot = bot.rotation();
    let player_rot = player.rotation();
    format!(
        "{}:{}:{bot_rot:?}:{player_rot:?}",
        bot.is_bot(),
        player.is_bot()
    )
}

#[command("Spawns a slim bot")]
fn spawn_slim() -> String {
    let bot = Bot::new("Slim")
        .slim_skin(&SKIN)
        .at([12.5, 64.0, 0.5])
        .spawn();
    format!("{}", bot.is_some_and(|bot| bot.is_bot()))
}

#[command("Pauses or resumes hunger")]
fn pause_food(player: Player, paused: u8) {
    player.pause_hunger(paused == 1);
}

#[command("Removes the hunter bot")]
fn remove_hunter(hunt: &mut Hunt) {
    if let Some(bot) = hunt.bot.take() {
        bot.remove_bot();
    }
}

#[command("Reports hunter counts")]
fn hunt_stats(hunt: &mut Hunt) -> String {
    format!(
        "{}:{}:{}:{}",
        hunt.ticks, hunt.swings, hunt.hits, hunt.last_amount
    )
}

#[event]
fn tick(hunt: &mut Hunt) {
    hunt.ticks += 1;
    let (Some(bot), Some(target)) = (hunt.bot, hunt.target) else {
        return;
    };
    let (Some(bp), Some(tp)) = (bot.position(), target.position()) else {
        return;
    };
    let dx = tp.x - bp.x;
    let dz = tp.z - bp.z;
    let yaw = (-dx).atan2(dz).to_degrees();
    let dist_sq = dx * dx + dz * dz;
    if dist_sq > 4.0 {
        bot.steer(Steering {
            forward: 1.0,
            sprint: true,
            yaw,
            ..Steering::default()
        });
    } else {
        bot.steer(Steering {
            yaw,
            ..Steering::default()
        });
        bot.swing();
    }
}

#[event]
fn swing(player: Player, hunt: &mut Hunt) {
    if Some(player) == hunt.bot {
        hunt.swings += 1;
    }
}

#[event]
fn hurt(attacker: Option<Player>, hunt: &mut Hunt) -> Answer {
    if attacker.is_some() && attacker == hunt.bot {
        return allow().with_damage(0.5).without_critical();
    }
    allow()
}

#[event]
fn was_hurt(player: Player, attacker: Option<Player>, amount: f32, hunt: &mut Hunt) {
    if attacker.is_some() && attacker == hunt.bot {
        hunt.hits += 1;
        hunt.last_amount = amount;
        player.message(format!("was_hurt:{amount}"));
    }
}

#[event]
fn chat(player: Player, message: String) -> Answer {
    if message == "judge_spawn" {
        let spawned = Bot::new("Judge").spawn().is_some();
        return deny(format!(
            "spawn:{spawned}:bot:{}:rot:{}",
            player.is_bot(),
            player.rotation().is_some()
        ));
    }
    if message == "judge_allow" {
        return allow()
            .with_damage(0.5)
            .without_critical()
            .keep_items()
            .respawn_at([1.0, 64.0, 1.0]);
    }
    allow()
}
"#;

fn hunter() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("hunter", HUNTER), "hunter"))
}

#[test]
fn a_bot_walks_to_the_player_and_hits_them() {
    let mut server = server(GameMode::Survival, [plugin("hunter", hunter())]);
    let ana = server.join("Ana");
    server.input(ana, |input| {
        input.pitch = 15.0;
        input.yaw = -45.0;
    });
    server.tick();

    let spawn_reply = server.run(ana, "/spawn-hunter");
    assert_eq!(
        spawn_reply,
        ["true:false:Some([0.0, 90.0]):Some([15.0, -45.0])"]
    );
    let bot_id = FIRST_PUPPET_ID;
    let bot_profile = server.level().profile(bot_id).unwrap();
    assert_eq!(bot_profile.name, "Bot");
    assert!(!bot_profile.skin.slim_arms);
    assert_eq!(bot_profile.skin.image.width, 64);
    assert_eq!(bot_profile.skin.image.height, 64);

    assert_eq!(server.run(ana, "/spawn-slim"), ["true"]);
    let slim_profile = server.level().profile(FIRST_PUPPET_ID + 1).unwrap();
    assert!(slim_profile.skin.slim_arms);

    assert!(server.run(ana, "/pause-food 1").is_empty());
    assert!(server.player(ana).unwrap().is_hunger_paused());
    assert!(server.run(ana, "/pause-food 0").is_empty());
    assert!(!server.player(ana).unwrap().is_hunger_paused());

    server.messages(ana);
    server.say(ana, "judge_spawn");
    assert_eq!(server.messages(ana), ["spawn:false:bot:false:rot:true"]);
    assert!(server.player(FIRST_PUPPET_ID + 2).is_none());

    server.say(ana, "judge_allow");
    assert_eq!(server.messages(ana), ["<Ana> judge_allow"]);

    server.packets(ana);
    server.ticks(60);

    let ana_health = server.player(ana).unwrap().health();
    assert!(ana_health < 20.0);
    assert!((ana_health - 19.5).abs() < 0.01);
    assert!(server.messages(ana).contains(&"was_hurt:0.5".to_owned()));

    let stats = server.run(ana, "/hunt-stats");
    let parts: Vec<&str> = stats[0].split(':').collect();
    let ticks: u32 = parts[0].parse().unwrap();
    let swings: u32 = parts[1].parse().unwrap();
    let hits: u32 = parts[2].parse().unwrap();
    let last_amount: f32 = parts[3].parse().unwrap();
    assert!(ticks >= 60);
    assert!(swings >= 1);
    assert!(hits >= 1);
    assert!((last_amount - 0.5).abs() < 0.01);

    assert!(server.run(ana, "/remove-hunter").is_empty());
    server.tick();
    assert!(server.player(bot_id).is_none());
}

const DYING_RULES: &str = r#"use xo::*;

#[event]
fn hurt(attacker: Option<Player>) -> Answer {
    let Some(attacker) = attacker else {
        return allow();
    };
    match attacker.name().as_str() {
        "Halfer" => allow().with_damage(0.5),
        "SoftCrit" => allow().without_critical(),
        "Both" => allow().with_damage(1.5).without_critical(),
        "BadDmg" => allow().with_damage(-3.0),
        "NanDmg" => allow().with_damage(f32::NAN),
        _ => allow(),
    }
}

#[event]
fn dying(player: Player, killer: Option<Player>) -> Answer {
    let _ = Bot::new("Blocked").spawn();
    let killer_name = killer.map_or_else(|| "none".to_owned(), |who| who.name());
    broadcast(format!("dying:{}:{killer_name}", player.name()));
    match player.name().as_str() {
        "Spared" => deny("spared"),
        "BadPlace" => allow().keep_items().respawn_at([f32::NAN, 64.0, 0.0]),
        "HighPlace" => allow().respawn_at([0.0, 5000.0, 0.0]),
        "KeepOnly" => allow().keep_items(),
        "Bot" => allow().keep_items().respawn_at([8.5, 64.0, 8.5]),
        _ => allow().keep_items().respawn_at([15.5, 64.0, 15.5]),
    }
}

#[command("Spawns a bot to test dying")]
fn spawn_mortal() {
    let bot = Bot::new("Bot").at([2.5, 64.0, 2.5]).spawn();
    if let Some(bot) = bot {
        bot.give("apple");
    }
}
"#;

fn dying_rules() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("dying_rules", DYING_RULES), "dying_rules"))
}

#[test]
fn hurt_and_dying_answers_change_damage_criticals_items_and_respawn() {
    let mut server = server(GameMode::Survival, [plugin("dying_rules", dying_rules())]);
    let ana = server.join("Ana");
    let halfer = server.join("Halfer");
    let soft = server.join("SoftCrit");
    let both = server.join("Both");
    let bad = server.join("BadDmg");
    let nan = server.join("NanDmg");
    let spared = server.join("Spared");
    let bad_place = server.join("BadPlace");
    let high_place = server.join("HighPlace");
    server.tick();

    let crit_attack = |server: &mut TestServer, attacker: PlayerId, victim: PlayerId| {
        let [x, y, z] = server.player(victim).unwrap().position();
        server.walk_to(attacker, [x, y + 1.5, z + 1.5]);
        server.walk_to(attacker, [x, y + 0.5, z + 1.5]);
        server.packets(victim);
        server.attack(attacker, victim);
        server.tick();
        server.packets(victim).into_iter().any(|packet| {
            matches!(packet, GamePacket::Animate(anim) if anim.action == ANIMATE_CRITICAL_HIT)
        })
    };

    assert!(!crit_attack(&mut server, both, ana));
    assert!((server.player(ana).unwrap().health() - 18.5).abs() < 0.01);

    server.ticks(15);
    assert!(!crit_attack(&mut server, soft, ana));
    assert!(server.player(ana).unwrap().health() < 18.5);

    server.ticks(15);
    let before_halfer = server.player(ana).unwrap().health();
    assert!(crit_attack(&mut server, halfer, ana));
    assert!((before_halfer - server.player(ana).unwrap().health() - 0.5).abs() < 0.01);

    server.ticks(15);
    let before_bad = server.player(ana).unwrap().health();
    server.attack(bad, ana);
    server.tick();
    assert!(before_bad - server.player(ana).unwrap().health() >= 1.0);

    server.ticks(15);
    let before_nan = server.player(ana).unwrap().health();
    server.attack(nan, ana);
    server.tick();
    assert!(before_nan - server.player(ana).unwrap().health() >= 1.0);

    assert!(server.hold(ana, "apple", 3));
    server.ticks(15);
    while server.player(ana).unwrap().health() > 1.5 {
        server.attack(both, ana);
        server.ticks(15);
    }
    server.messages(ana);
    server.attack(both, ana);
    server.tick();
    let ana_session = server.player(ana).unwrap();
    assert!(ana_session.is_alive());
    assert_eq!(ana_session.position(), [15.5, 64.0, 15.5]);
    assert_eq!(ana_session.inventory().held().map(|s| s.count), Some(3));
    assert!(server.messages(ana).contains(&"dying:Ana:Both".to_owned()));

    server.messages(spared);
    server.console("kill Spared");
    server.tick();
    assert!(server.player(spared).unwrap().is_alive());
    assert_eq!(server.player(spared).unwrap().health(), 20.0);
    assert!(server.messages(spared).contains(&"spared".to_owned()));

    assert!(server.hold(bad_place, "apple", 2));
    server.console("kill BadPlace");
    server.tick();
    assert!(!server.player(bad_place).unwrap().is_alive());
    assert_eq!(
        server
            .player(bad_place)
            .unwrap()
            .inventory()
            .held()
            .map(|s| s.count),
        Some(2)
    );

    server.console("kill HighPlace");
    server.tick();
    assert!(!server.player(high_place).unwrap().is_alive());

    assert!(server.run(spared, "/spawn-mortal").is_empty());
    let bot_id = FIRST_PUPPET_ID;
    assert!(server.player(bot_id).is_some());
    server.console("kill Bot");
    server.tick();
    let bot_session = server.player(bot_id).unwrap();
    assert!(bot_session.is_alive());
    assert_eq!(bot_session.position(), [8.5, 64.0, 8.5]);
    assert_eq!(bot_session.inventory().held().map(|s| s.count), Some(1));
}

const OWNED_BOT: &str = r#"use xo::*;

#[derive(Default)]
struct Owned(Option<Player>);

#[event]
fn start(owned: &mut Owned) {
    owned.0 = Bot::new("OwnedBot").at([5.5, 64.0, 5.5]).spawn();
}

#[command("Checks owned bot")]
fn owned_pos(owned: &mut Owned) -> String {
    match owned.0.and_then(|bot| bot.position()) {
        Some(pos) => format!("{:.2},{:.2},{:.2}", pos.x, pos.y, pos.z),
        None => "none".to_owned(),
    }
}

#[command("Tries to crash the plugin")]
fn crash_me() {
    core::arch::wasm32::unreachable();
}
"#;

const MEDDLER: &str = r#"use xo::*;

#[command("Tries to steer, swing and remove everyone")]
fn meddle() -> String {
    let mut tried = 0;
    for who in players() {
        tried += 1;
        who.steer(Steering {
            forward: 1.0,
            sprint: true,
            yaw: 45.0,
            ..Steering::default()
        });
        who.swing();
        who.remove_bot();
    }
    tried.to_string()
}
"#;

const KEEPER: &str = r#"use xo::*;

#[event]
fn start() {
    Bot::new("KeeperBot").at([2.5, 64.0, 2.5]).spawn();
}
"#;

fn owned_bot() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("owned_bot", OWNED_BOT), "owned_bot"))
}

fn meddler() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("meddler", MEDDLER), "meddler"))
}

fn keeper() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("keeper", KEEPER), "keeper"))
}

#[test]
fn a_plugin_cannot_control_another_plugins_bot_or_a_real_player() {
    let mut server = server(
        GameMode::Survival,
        [plugin("owned", owned_bot()), plugin("meddler", meddler())],
    );
    let ana = server.join("Ana");
    server.tick();
    let bot_id = FIRST_PUPPET_ID;
    assert_eq!(server.run(ana, "/owned-pos"), ["5.50,64.00,5.50"]);

    server.packets(ana);
    assert_eq!(server.run(ana, "/meddle"), ["2"]);
    server.ticks(10);

    assert!(server.player(ana).is_some());
    assert!(server.player(bot_id).is_some());
    assert_eq!(server.run(ana, "/owned-pos"), ["5.50,64.00,5.50"]);
    assert!(!server.packets(ana).iter().any(|packet| {
        matches!(packet, GamePacket::Animate(anim) if anim.action == ANIMATE_SWING_ARM)
    }));
}

static BOT_FOLDER: Mutex<Vec<Plugin>> = Mutex::new(Vec::new());

fn change_bot_folder(plugins: Vec<Plugin>) {
    *BOT_FOLDER.lock().unwrap_or_else(PoisonError::into_inner) = plugins;
}

struct BotFolder;

impl Module for BotFolder {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options_from(|| {
            let plugins = BOT_FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(plugins.iter().cloned().collect::<Plugins>())
        })
    }
}

#[test]
fn reload_restart_and_stop_remove_a_plugins_bots() {
    change_bot_folder(vec![
        plugin("owned", owned_bot()),
        plugin("keeper", keeper()),
    ]);
    let modules = Plugins::default().add_to(Modules::default().with(|| BotFolder));
    let mut server = match TestServer::with_modules(GameMode::Survival, &modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    let ana = server.join("Ana");
    server.tick();
    let owned_id = FIRST_PUPPET_ID;
    let keeper_id = FIRST_PUPPET_ID + 1;
    assert!(server.player(owned_id).is_some());
    assert!(server.player(keeper_id).is_some());

    server.packets(ana);
    change_bot_folder(vec![plugin("keeper", keeper())]);
    assert!(server.reload_options().is_ok());
    server.tick();
    assert!(server.player(owned_id).is_none());
    assert!(server.player(keeper_id).is_some());
    assert!(
        server
            .packets(ana)
            .iter()
            .any(|packet| matches!(packet, GamePacket::RemoveActor(_)))
    );

    let mut replaced_keeper = keeper().to_vec();
    replaced_keeper.extend_from_slice(&[0, 3, 2, b'v', b'2']);
    change_bot_folder(vec![plugin("keeper", &replaced_keeper)]);
    assert!(server.reload_options().is_ok());
    server.tick();
    assert!(server.player(keeper_id).is_none());
    assert!(server.player(FIRST_PUPPET_ID + 2).is_some());

    let mut server = TestServer::with_modules(
        GameMode::Survival,
        &Plugins::from_iter([plugin("owned", owned_bot())]).add_to(Modules::default()),
    )
    .unwrap();
    server.start();
    let ana = server.join("Ana");
    server.tick();
    assert!(server.player(FIRST_PUPPET_ID).is_some());
    assert_eq!(server.run(ana, "/crash-me").len(), 1);
    server.tick();
    assert!(server.player(FIRST_PUPPET_ID).is_none());
    assert!(server.player(FIRST_PUPPET_ID + 1).is_some());
}

const LIMITS_PLUGIN: &str = r#"use xo::*;

const SKIN: [u8; 64 * 64 * 4] = [0xaa; 64 * 64 * 4];

#[command("Spawns bots with bad or missing skins")]
fn spawn_skins() -> String {
    let empty = Bot::new("EmptySkin").skin(&[]).spawn().is_some();
    let short = Bot::new("ShortSkin").skin(&[1, 2, 3, 4]).spawn().is_some();
    let huge = Bot::new("HugeSkin")
        .slim_skin(&vec![9; 100_000])
        .spawn()
        .is_some();
    let plain = Bot::new("Plain").spawn().is_some();
    format!("{empty}:{short}:{huge}:{plain}")
}

#[command("Tries bad numbers when spawning bots")]
fn spawn_bad() -> String {
    let cases = [
        Bot::new("").spawn(),
        Bot::new("NanPos").at([f32::NAN, 64.0, 0.0]).spawn(),
        Bot::new("InfPos").at([f32::INFINITY, 64.0, 0.0]).spawn(),
        Bot::new("HighPos").at([0.0, 5000.0, 0.0]).spawn(),
        Bot::new("LowPos").at([0.0, -100.0, 0.0]).spawn(),
        Bot::new("FarPos").at([1e9, 64.0, 0.0]).spawn(),
        Bot::new("NanYaw").facing(f32::NAN).spawn(),
        Bot::new("InfYaw").facing(f32::NEG_INFINITY).spawn(),
    ];
    format!("{}", cases.into_iter().flatten().count())
}

#[command("Spawns bots until the limit")]
fn fill_bots() -> String {
    let mut spawned = 0;
    for i in 0..(MAX_BOTS + 10) {
        if Bot::new(format!("B{i}")).skin(&SKIN).spawn().is_some() {
            spawned += 1;
        }
    }
    spawned.to_string()
}

const MAX_BOTS: usize = 105;

#[command("Steers a bot with bad numbers")]
fn bad_steer() -> String {
    let Some(bot) = Bot::new("Steered").at([3.5, 64.0, 3.5]).spawn() else {
        return "none".to_owned();
    };
    bot.steer(Steering {
        forward: f32::NAN,
        sideways: f32::INFINITY,
        pitch: f32::NAN,
        yaw: f32::NEG_INFINITY,
        ..Steering::default()
    });
    format!("{:?}", bot.position())
}
"#;

fn limits_plugin() -> &'static [u8] {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    CODE.get_or_init(|| build(&written("limits_plugin", LIMITS_PLUGIN), "limits_plugin"))
}

#[test]
fn bot_skins_bad_numbers_sharing_and_limit_are_enforced() {
    let mut world = server(GameMode::Survival, [plugin("limits", limits_plugin())]);
    let ana = world.join("Ana");
    assert_eq!(world.run(ana, "/spawn-bad"), ["0"]);
    assert_eq!(world.run(ana, "/spawn-skins"), ["true:true:true:true"]);
    for offset in 0..4 {
        let profile = world.level().profile(FIRST_PUPPET_ID + offset).unwrap();
        assert_eq!(*profile.skin, Skin::default());
    }
    assert!(world.run(ana, "/bad-steer")[0].contains("3.5"));
    world.ticks(5);
    assert_eq!(
        world.player(FIRST_PUPPET_ID + 4).unwrap().position(),
        [3.5, 64.0, 3.5]
    );

    let mut crowded = server(GameMode::Survival, [plugin("limits", limits_plugin())]);
    let ana = crowded.join("Ana");
    assert_eq!(crowded.run(ana, "/fill-bots"), [MAX_PUPPETS.to_string()]);
    let first_skin = &crowded.level().profile(FIRST_PUPPET_ID).unwrap().skin;
    let last_skin = &crowded
        .level()
        .profile(FIRST_PUPPET_ID + u64::try_from(MAX_PUPPETS - 1).unwrap())
        .unwrap()
        .skin;
    assert!(Arc::ptr_eq(first_skin, last_skin));
}

#[test]
fn endless_tick_and_untrusted_bot_wire_messages_are_handled_safely() {
    let endless_tick = handmade(r#"(func (export "xo1:event:tick") (loop $again (br $again)))"#);
    let mut world = server(GameMode::Creative, [plugin("endless_tick", &endless_tick)]);
    let ana = world.join("Ana");
    world.ticks(5);
    world.say(ana, "hello");
    assert!(world.messages(ana).contains(&"<Ana> hello".to_owned()));

    let long_name = format!(r"\01\0e\81\01{}\00\00\00\00\00\00\00\00", "a".repeat(129));
    let wire_bots = handmade(&format!(
        r#"(data (i32.const 64) "\01\0e\03Bot\00\02\05hello\00\00\00\00\00\00\00")
        (data (i32.const 128) "{long_name}")
        (func (export "xo1:event:start")
            (call $send (i32.const 128) (i32.const 141))
            (call $send (i32.const 64) (i32.const 21)))"#
    ));
    let mut wired = server(GameMode::Survival, [plugin("wire_bots", &wire_bots)]);
    wired.tick();
    assert!(wired.player(FIRST_PUPPET_ID).is_some());
    assert!(wired.player(FIRST_PUPPET_ID + 1).is_none());
    assert_eq!(
        *wired.level().profile(FIRST_PUPPET_ID).unwrap().skin,
        Skin::default()
    );
}
