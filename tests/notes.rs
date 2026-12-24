use std::sync::{Arc, Mutex};

use xo_player::{ChatLine, Control, Module, Modules, Note, PlayerId, PlayerProfile};
use xo_protocol::{GameMode, GamePacket, Text};
use xo_testing::TestServer;

type Log = Arc<Mutex<Vec<String>>>;

struct Kit(String);

struct Prize(u32);

fn note(log: &Log, line: String) {
    if let Ok(mut log) = log.lock() {
        log.push(line);
    }
}

struct Arena {
    log: Log,
}

impl Module for Arena {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let (order, name) = line.message.split_once(' ').unwrap_or((&line.message, ""));
        match order {
            "kit" => {
                let is_known = level.notify(name, Kit("sword".to_owned()));
                note(&self.log, format!("known {is_known}"));
            }
            "all" => level.notify_all(Kit("bow".to_owned())),
            "match" => {
                let copy = level.open_copy(name).unwrap_or_default();
                assert!(level.notify(&copy, Kit(format!("for {copy}"))));
                assert!(level.send_player(id, &copy));
            }
            "end" => {
                let own = level.name().to_string();
                level.notify(&own, Kit("last".to_owned()));
                level.notify("main", Prize(5));
                level.close_world(&own);
            }
            _ => {}
        }
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        note(&self.log, format!("{} joined {id}", level.name()));
    }

    fn left(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &PlayerProfile) {
        note(&self.log, format!("{} left {id}", level.name()));
    }

    fn stopping(&mut self, level: &mut Control<'_, Self>) {
        if level.name().is_copy() {
            level.notify("main", Prize(7));
        }
    }

    fn heard(&mut self, level: &mut Control<'_, Self>, heard: &Note) {
        if let Some(Kit(kit)) = heard.read() {
            let line = format!("{} heard {kit} from {}", level.name(), heard.from);
            note(&self.log, line);
        }
    }
}

struct Prizes {
    log: Log,
    total: u32,
}

impl Module for Prizes {
    type Player = ();

    fn heard(&mut self, level: &mut Control<'_, Self>, heard: &Note) {
        if let Some(Prize(amount)) = heard.read() {
            self.total += amount;
            note(&self.log, format!("{} prizes {}", level.name(), self.total));
        }
    }
}

struct Echo;

impl Module for Echo {
    type Player = u32;

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        level.notify("main", id);
    }

    fn heard(&mut self, level: &mut Control<'_, Self>, heard: &Note) {
        if let Some(id) = heard.read::<PlayerId>() {
            if let Some(count) = level.data(*id) {
                *count += 1;
            }
            level.notify("main", *id);
        }
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &ChatLine) {
        let count = level.data(id).map_or(0, |count| *count);
        level.tell(id, format!("{count}"));
    }
}

struct Entrant(PlayerId);

struct Desk;

impl Module for Desk {
    type Player = ();

    fn heard(&mut self, level: &mut Control<'_, Self>, heard: &Note) {
        if let Some(id) = heard.read::<PlayerId>().filter(|_| level.name().is_main()) {
            level.tell(*id, "Your match is ready");
            assert!(level.send_player(*id, "mine"));
        }
        if let Some(Entrant(id)) = heard.read() {
            let copy = level.open_copy("arena").unwrap_or_default();
            assert!(level.send_player(*id, &copy));
        }
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        match line.message.as_str() {
            "arena" => assert!(level.send_player(id, "arena")),
            "enter" => assert!(level.notify("main", Entrant(id))),
            "ready" => assert!(level.notify("main", id)),
            _ => {}
        }
    }
}

fn arenas(log: &Log) -> Modules {
    let (first, second) = (Arc::clone(log), Arc::clone(log));
    let arena = move || Arena {
        log: Arc::clone(&first),
    };
    let prizes = move || Prizes {
        log: Arc::clone(&second),
        total: 0,
    };
    Modules::default().with(arena).with(prizes)
}

fn server(modules: impl Fn() -> Modules) -> TestServer {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert!(modules().install_in(server.level_mut()).is_ok());
    for name in ["arena", "mine"] {
        let added = server.add_template(name, GameMode::Survival, modules());
        assert!(added.is_ok());
    }
    server.start();
    server
}

fn taken(log: &Log) -> Vec<String> {
    log.lock()
        .map(|mut log| std::mem::take(&mut *log))
        .unwrap_or_default()
}

fn order(server: &mut TestServer, id: PlayerId, order: &str) {
    server.ticks(20);
    server.say(id, order);
    server.ticks(20);
}

#[test]
fn a_note_reaches_the_modules_of_the_world_it_names() {
    let log = Log::default();
    let mut server = server(|| arenas(&log));
    let ana = server.join("Ana");
    taken(&log);
    order(&mut server, ana, "kit arena");
    assert_eq!(taken(&log), ["known true", "arena heard sword from main"]);
    order(&mut server, ana, "kit main");
    assert_eq!(taken(&log), ["known true", "main heard sword from main"]);
    for name in ["kit nowhere", "kit arena#9", "kit"] {
        order(&mut server, ana, name);
        assert_eq!(taken(&log), ["known false"]);
    }
}

#[test]
fn a_note_for_everyone_is_heard_once_in_each_world() {
    let log = Log::default();
    let mut server = server(|| arenas(&log));
    let ana = server.join("Ana");
    taken(&log);
    order(&mut server, ana, "all");
    let mut heard = taken(&log);
    heard.sort_unstable();
    let from_main = ["arena", "main", "mine"].map(|world| format!("{world} heard bow from main"));
    assert_eq!(heard, from_main);

    server.console("world tp arena Ana");
    server.ticks(2);
    taken(&log);
    order(&mut server, ana, "all");
    let mut heard = taken(&log);
    heard.sort_unstable();
    let from_arena = ["arena", "main", "mine"].map(|world| format!("{world} heard bow from arena"));
    assert_eq!(heard, from_arena);
}

#[test]
fn a_copy_hears_its_notes_before_its_players_arrive() {
    for world in ["main", "mine"] {
        let log = Log::default();
        let mut server = server(|| arenas(&log));
        let ana = server.join("Ana");
        if world != "main" {
            server.console("world tp mine Ana");
            server.ticks(2);
        }
        taken(&log);
        order(&mut server, ana, "match arena");
        assert_eq!(server.whereabouts(ana), Some("arena#1"));
        assert_eq!(
            taken(&log),
            [
                format!("{world} left {ana}"),
                format!("arena#1 heard for arena#1 from {world}"),
                format!("arena#1 joined {ana}"),
            ]
        );
    }
}

#[test]
fn a_world_that_closes_can_still_tell_its_result() {
    let log = Log::default();
    let mut server = server(|| arenas(&log));
    let ana = server.join("Ana");
    order(&mut server, ana, "match arena");
    taken(&log);
    order(&mut server, ana, "end");
    let heard = taken(&log);
    assert!(heard.contains(&"arena#1 heard last from arena#1".to_owned()));
    let prizes: Vec<&String> = heard
        .iter()
        .filter(|line| line.contains("prizes"))
        .collect();
    assert_eq!(prizes, ["main prizes 5", "main prizes 12"]);
    assert_eq!(server.whereabouts(ana), Some("main"));
}

#[test]
fn a_module_that_answers_itself_does_not_stop_its_world() {
    let mut server = server(|| Modules::default().with(|| Echo));
    let ana = server.join("Ana");
    order(&mut server, ana, "count");
    let texts = server.packets(ana).into_iter();
    let texts = texts.filter_map(|packet| match packet {
        GamePacket::Text(Text::System(text)) => text.parse::<u32>().ok(),
        _ => None,
    });
    assert!(
        texts
            .max()
            .is_some_and(|count| (20..1_000).contains(&count))
    );
}

#[test]
fn the_main_world_can_tell_and_send_players_that_are_elsewhere() {
    let mut server = server(|| Modules::default().with(|| Desk));
    let ana = server.join("Ana");
    order(&mut server, ana, "arena");
    assert_eq!(server.whereabouts(ana), Some("arena"));
    server.packets(ana);
    order(&mut server, ana, "ready");
    assert_eq!(server.whereabouts(ana), Some("mine"));
    let text = GamePacket::Text(Text::System("Your match is ready".to_owned()));
    let told = server.packets(ana).into_iter();
    assert_eq!(told.filter(|packet| *packet == text).count(), 1);
}

#[test]
fn the_main_world_can_send_a_player_that_is_elsewhere_to_a_new_copy() {
    let mut server = server(|| Modules::default().with(|| Desk));
    let ana = server.join("Ana");
    order(&mut server, ana, "enter");
    assert_eq!(server.whereabouts(ana), Some("arena#1"));
    order(&mut server, ana, "enter");
    assert_eq!(server.whereabouts(ana), Some("arena#2"));
}
