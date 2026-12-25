use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use serde::Deserialize;
use xo_config::WorldName;
use xo_player::{
    Control, Hall, HallControl, Module, Modules, Note, PlayerId, Setup, SetupError, Start,
};
use xo_protocol::{GameMode, GamePacket};
use xo_testing::TestServer;

const DEFAULTS: &str = "welcome = \"Hello\"\nprice = 5\n[kits]\nsword = 1\n";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    welcome: String,
    price: u32,
    kits: BTreeMap<String, u32>,
}

#[derive(Default)]
struct Greeter {
    options: Arc<Options>,
    reloads: u32,
}

impl Module for Greeter {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options::<Options>("greeter", DEFAULTS)?;
        setup.hall(Office::default)
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.options = level.options().unwrap_or_default();
        if !level.name().is_main() {
            let shared = (level.name().to_string(), Arc::clone(&self.options));
            level.notify("main", shared);
        }
    }

    fn reloaded(&mut self, level: &mut Control<'_, Self>) {
        self.options = level.options().unwrap_or_default();
        self.reloads += 1;
        let Options {
            welcome,
            price,
            kits,
        } = &*self.options;
        let kits = kits.len();
        level.broadcast(format!("{welcome} {price} {kits} {}", self.reloads));
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        level.tell(id, self.options.welcome.as_str());
    }

    fn heard(&mut self, level: &mut Control<'_, Self>, note: &Note) {
        if let Some((world, theirs)) = note.read::<(String, Arc<Options>)>() {
            let is_shared = Arc::ptr_eq(theirs, &self.options);
            level.broadcast(format!("{world} shares: {is_shared}"));
        }
    }
}

#[derive(Default)]
struct Office;

impl Hall for Office {
    type Message = ();

    fn started(&mut self, hall: &mut HallControl<'_, Self>, _: Start) {
        assert!(hall.options::<Options>().is_some());
    }

    fn heard(&mut self, _: &mut HallControl<'_, Self>, _: &WorldName, (): ()) {}

    fn reloaded(&mut self, hall: &mut HallControl<'_, Self>) {
        let price = hall.options::<Options>().map_or(0, |options| options.price);
        hall.tell(1, format!("the office asks {price}"));
    }
}

fn server() -> TestServer {
    let modules = Modules::default().with(Greeter::default);
    let mut server = match TestServer::with_modules(GameMode::Survival, &modules) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    server.start();
    server
}

fn setup_with(name: &'static str, defaults: &'static str) -> Result<Setup, String> {
    let mut setup = Setup::default();
    let added = setup.options::<Options>(name, defaults);
    added.map_err(|err| err.to_string()).map(|()| setup)
}

fn read(written: &str) -> Result<(), String> {
    let plans = setup_with("greeter", DEFAULTS)?.take_options();
    let read = plans.read(|_, _| Ok::<_, Infallible>(written.to_owned()));
    read.map(drop).map_err(|err| err.to_string())
}

fn told(server: &mut TestServer, id: PlayerId) -> String {
    let packets = server.packets(id).into_iter();
    let texts = packets.filter(|packet| matches!(packet, GamePacket::Text(_)));
    texts.map(|text| format!("{text:?}")).collect()
}

fn reload(server: &mut TestServer, written: &str) -> Result<(), String> {
    server.write_options("greeter", written);
    server.reload_options().map_err(|err| err.to_string())
}

#[test]
fn every_world_reads_the_same_copy_and_hears_of_a_reload() {
    let mut server = server();
    let ana = server.join("Ana");
    let texts = told(&mut server, ana);
    assert!(texts.contains("Hello"), "{texts}");
    let added = server.add_world_with("arena", GameMode::Survival, |level| {
        Modules::default().with(Greeter::default).install_in(level)
    });
    assert!(added.is_ok());
    server.start();
    server.tick();
    let texts = told(&mut server, ana);
    assert!(texts.contains("arena shares: true"), "{texts}");

    server.console("world tp arena Ana");
    server.ticks(5);
    drop(told(&mut server, ana));
    let written = "welcome = \"Hola\"\n[kits]\naxe = 1\nbow = 2\n";
    assert_eq!(reload(&mut server, written), Ok(()));
    server.tick();
    let texts = told(&mut server, ana);
    assert!(texts.contains("Hola 5 2 1"), "{texts}");
    assert!(texts.contains("the office asks 5"), "{texts}");
    let luis = server.join("Luis");
    let texts = told(&mut server, luis);
    assert!(texts.contains("Hola"), "{texts}");
}

#[test]
fn a_mistake_changes_nothing_and_says_where_it_is() {
    let mut server = server();
    let ana = server.join("Ana");
    drop(told(&mut server, ana));
    let reason = reload(&mut server, "price = \"free\"").err();
    let reason = reason.unwrap_or_default();
    assert!(
        reason.contains("greeter") && reason.contains("price"),
        "{reason}"
    );
    server.tick();
    assert_eq!(told(&mut server, ana), "");
    let luis = server.join("Luis");
    assert!(told(&mut server, luis).contains("Hello"));
}

#[test]
fn an_older_file_takes_what_it_lacks_from_the_module() {
    assert_eq!(read(""), Ok(()));
    assert_eq!(read("price = 9\n[kits]\n"), Ok(()));
    for wrong in [
        "prize = 9",
        "price = -1",
        "price = ",
        "price = 1\nprice = 2",
    ] {
        assert!(read(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn only_plain_names_and_valid_defaults_are_accepted() {
    assert!(setup_with("my_game-2", DEFAULTS).is_ok());
    let long = "a".repeat(65).leak();
    for name in [
        "", "..", "../xo", "a/b", "a\\b", "Game", "a.b", "a b", "ñ", long,
    ] {
        assert!(setup_with(name, DEFAULTS).is_err(), "{name}");
    }
    for defaults in ["", "price = 5", "welcome = "] {
        assert!(setup_with("greeter", defaults).is_err(), "{defaults}");
    }
    let mut setup = Setup::default();
    assert!(setup.options::<Options>("one", DEFAULTS).is_ok());
    assert!(setup.options::<Options>("two", DEFAULTS).is_err());
    assert!(setup.options::<toml::Table>("one", "").is_err());
    assert!(setup.options::<toml::Table>("two", "").is_ok());
}
