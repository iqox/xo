use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use xo_config::{AccessList, WorldName};
use xo_player::{
    AccountKey, Cause, ChatLine, Control, Decision, EMPTY_COPY_TICKS, Effect, JournalEntry, Level,
    Module, Modules, PlayerId, PlayerProfile, PlayerRecord,
};
use xo_protocol::{Disconnect, GameMode, ItemStack, Skin};
use xo_testing::{GROUND, SPAWN, TestError, TestServer};

type Log = Arc<Mutex<Vec<String>>>;

const LIMIT: u16 = 32;
const HOME: [f32; 3] = [3.5, SPAWN[1], 0.5];
const BLOCK: [i32; 3] = [2, GROUND, 2];

#[derive(Default)]
struct Host {
    log: Log,
    refuses: Arc<AtomicBool>,
}

impl Host {
    fn note(&self, line: String) {
        if let Ok(mut log) = self.log.lock() {
            log.push(line);
        }
    }

    fn open(&self, level: &mut Control<'_, Self>, template: &str) -> Option<String> {
        let opened = level.open_copy(template);
        self.note(match &opened {
            Ok(copy) => format!("asked {copy}"),
            Err(error) => error.to_string(),
        });
        opened.ok()
    }
}

impl Module for Host {
    type Player = ();

    fn may_join(&mut self, _: &PlayerProfile) -> Decision {
        Decision::allow_if(
            !self.refuses.load(Ordering::Relaxed),
            "The match has started",
        )
    }

    fn copy_failed(&mut self, level: &mut Control<'_, Self>, copy: &str, reason: &str) {
        self.note(format!("{} lost {copy}: {reason}", level.name()));
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        self.note(format!("{} joined {id}", level.name()));
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let (order, name) = line.message.split_once(' ').unwrap_or((&line.message, ""));
        match order {
            "open" => {
                self.open(level, name);
            }
            "play" => {
                if let Some(copy) = self.open(level, name) {
                    let mut sent = Vec::new();
                    level.each_player(|player| sent.push(player.send_to(&copy)));
                    assert!(sent.iter().all(|sent| *sent));
                }
            }
            "discard" => {
                if let Some(copy) = self.open(level, name)
                    && let Some(mut player) = level.player(id)
                {
                    player.send_to(&copy);
                    self.note(format!("closed {}", level.close_world(&copy)));
                }
            }
            "close" => {
                let is_closed = level.close_world(name);
                self.note(format!("closed {is_closed}"));
            }
            "end" => {
                let own = level.name().to_string();
                self.note(format!("closed {}", level.close_world(&own)));
            }
            "break" => std::panic::resume_unwind(Box::new(())),
            _ => {}
        }
        let stone = level.item("stone", 3);
        let Some(mut player) = level.player(id) else {
            return;
        };
        match order {
            "go" => {
                player.send_to(name);
            }
            "kit" => {
                player.clear_items().set_item(5, stone);
                player.set_game_mode(GameMode::Creative);
                player.set_max_health(40.0).hurt(7.0, Cause::Other("test"));
                player.add_effect(Effect::Speed, 2, 20_000);
            }
            "die" => {
                player.kill();
            }
            _ => {}
        }
    }
}

fn hosts(log: &Log) -> Modules {
    guarded_hosts(log, &Arc::default())
}

fn guarded_hosts(log: &Log, refuses: &Arc<AtomicBool>) -> Modules {
    let (log, refuses) = (Arc::clone(log), Arc::clone(refuses));
    Modules::default().with(move || Host {
        log: Arc::clone(&log),
        refuses: Arc::clone(&refuses),
    })
}

fn server() -> (TestServer, Log) {
    let log = Log::default();
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    assert!(hosts(&log).install_in(server.level_mut()).is_ok());
    server.level_mut().limit_copies(LIMIT);
    for name in ["arena", "mine"] {
        let added = server.add_template(name, GameMode::Survival, hosts(&log));
        assert!(added.is_ok());
    }
    (server, log)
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

fn open_many(server: &mut TestServer, id: PlayerId, count: usize) {
    for _ in 0..count {
        server.ticks(20);
        server.say(id, "open arena");
    }
    server.ticks(5);
}

fn walk(server: &mut TestServer, id: PlayerId, place: [f32; 3]) {
    server.walk_to(id, SPAWN);
    server.walk_to(id, place);
}

fn state(server: &TestServer, id: PlayerId) -> Option<PlayerRecord> {
    server.player(id).map(|session| session.record())
}

fn stored(server: &TestServer, id: PlayerId) -> Option<PlayerRecord> {
    server.stored(&AccountKey::Xuid(id.to_string())).cloned()
}

fn count(server: &TestServer, id: PlayerId) -> u16 {
    let record = state(server, id).unwrap_or_default();
    let stacks = record.items.slots.into_iter().flatten();
    stacks.map(|stack: ItemStack| stack.count).sum()
}

fn block(level: Option<&Level>) -> Option<u32> {
    level.and_then(|level| level.world().block(BLOCK))
}

fn profile(server: &TestServer, id: PlayerId) -> PlayerProfile {
    let known = server.level().profile(id).cloned();
    known.unwrap_or_else(|| {
        let mut uuid = [0; 16];
        uuid[..8].copy_from_slice(&id.to_be_bytes());
        PlayerProfile {
            name: "Ana".to_owned(),
            uuid,
            xuid: id.to_string(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        }
    })
}

fn playing() -> (TestServer, Log, PlayerId, PlayerRecord) {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 40));
    server.ticks(20);
    walk(&mut server, ana, HOME);
    let before = state(&server, ana).unwrap_or_default();
    assert_eq!((before.position, count(&server, ana)), (HOME, 40));
    order(&mut server, ana, "play arena");
    assert_eq!(server.whereabouts(ana), Some("arena#1"));
    order(&mut server, ana, "kit");
    walk(&mut server, ana, [1.5, SPAWN[1], 3.5]);
    let inside = state(&server, ana).unwrap_or_default();
    assert_eq!(count(&server, ana), 3);
    assert!(inside.effects.len() == 1 && inside.health.is_some());
    assert_eq!(inside.game_mode, Some(GameMode::Creative));
    taken(&log);
    (server, log, ana, before)
}

fn join_again(server: &mut TestServer, id: PlayerId) -> PlayerId {
    let profile = profile(server, id);
    let again = server.join_as(profile);
    server.ticks(5);
    again
}

#[test]
fn players_sent_right_after_opening_a_copy_arrive_when_it_is_ready() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(20);
    taken(&log);
    server.say(ana, "play arena");
    assert!(server.world("arena#1").is_none());
    assert_eq!(server.whereabouts(ana), Some("main"));
    server.ticks(20);
    for id in [ana, luis] {
        assert_eq!(server.whereabouts(id), Some("arena#1"));
    }
    assert_eq!(
        taken(&log),
        ["asked arena#1", "arena#1 joined 1", "arena#1 joined 2"]
    );
    let copy = server.world("arena#1");
    assert!(copy.is_some_and(|copy| copy.sees(ana, luis) && copy.sees(luis, ana)));
}

#[test]
fn a_copy_starts_as_its_template_and_changes_alone() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.level_mut().set_access(AccessList {
        operators: [(ana.to_string(), String::new())].into(),
        ..AccessList::default()
    });
    let air = Some(server.level().world().air());
    for id in [ana, luis] {
        order(&mut server, id, "go arena");
    }
    let ground = block(server.world("arena"));
    assert!(ground.is_some() && ground != air);
    order(&mut server, ana, "open arena");
    order(&mut server, ana, "go arena#1");
    server.run(ana, "/gamemode creative");
    walk(&mut server, ana, SPAWN);
    server.break_block(ana, BLOCK);
    assert_eq!(block(server.world("arena#1")), air);
    assert_eq!(block(server.world("arena")), ground);

    order(&mut server, luis, "open arena");
    order(&mut server, luis, "go arena#2");
    assert_eq!(server.whereabouts(luis), Some("arena#2"));
    assert_eq!(block(server.world("arena#2")), ground);

    order(&mut server, ana, "go arena");
    server.run(ana, "/gamemode creative");
    walk(&mut server, ana, SPAWN);
    server.break_block(ana, BLOCK);
    assert_eq!(block(server.world("arena")), air);
    assert_eq!(block(server.world("arena#2")), ground);
    order(&mut server, ana, "open arena");
    order(&mut server, ana, "go arena#3");
    assert_eq!(block(server.world("arena#3")), air);
}

#[test]
fn leaving_a_copy_brings_everything_back() {
    let (mut server, _, ana, before) = playing();
    order(&mut server, ana, "go main");
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(state(&server, ana), Some(before.clone()));
    server.save();
    assert_eq!(stored(&server, ana), Some(before));
}

#[test]
fn what_happens_in_a_copy_is_never_saved() {
    let (mut server, _, ana, before) = playing();
    let ground = block(server.world("arena"));
    server.break_block(ana, BLOCK);
    assert_ne!(block(server.world("arena#1")), ground);
    let copy = WorldName::parse("arena").map(|arena| arena.copy(1));
    let Ok(copy) = copy else {
        unreachable!("the name is valid");
    };
    let unsaved = server.change_in(Some(&copy), |level, _| {
        level.request_save();
        let unsaved = level.take_unsaved();
        assert!(!level.is_saving());
        unsaved
    });
    assert!(unsaved.is_none());
    server.save();
    server.ticks(700);
    server.save();
    assert_eq!(server.whereabouts(ana), Some("arena#1"));
    assert_eq!(stored(&server, ana), Some(before));
    assert_ne!(block(server.world("arena#1")), ground);
    assert_eq!(block(server.world("arena")), ground);
}

#[test]
fn disconnecting_or_being_kicked_in_a_copy_brings_everything_back() {
    for is_kicked in [false, true] {
        let (mut server, _, ana, before) = playing();
        if is_kicked {
            server.console("kick Ana");
            assert!(server.kicked(ana).is_some());
        } else {
            server.leave(ana);
        }
        assert_eq!((server.whereabouts(ana), server.level().len()), (None, 0));
        server.save();
        assert_eq!(stored(&server, ana), Some(before.clone()));
        let again = join_again(&mut server, ana);
        assert_eq!(server.whereabouts(again), Some("main"));
        assert_eq!(state(&server, again), Some(before));
    }
}

#[test]
fn a_player_from_another_world_returns_to_it_after_disconnecting_in_a_copy() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 12));
    order(&mut server, ana, "go mine");
    walk(&mut server, ana, HOME);
    order(&mut server, ana, "play arena");
    order(&mut server, ana, "kit");
    server.leave(ana);
    let again = join_again(&mut server, ana);
    assert_eq!(server.whereabouts(again), Some("mine"));
    let after = state(&server, again).unwrap_or_default();
    assert_eq!((after.position, count(&server, again)), (HOME, 12));
}

#[test]
fn dying_in_a_copy_costs_nothing() {
    for leaves_dead in [false, true] {
        let (mut server, _, ana, before) = playing();
        order(&mut server, ana, "die");
        let is_alive = server.player(ana).map(|session| session.is_alive());
        assert_eq!(is_alive, Some(false));
        let ana = if leaves_dead {
            server.leave(ana);
            join_again(&mut server, ana)
        } else {
            server.console("world tp main Ana");
            server.ticks(20);
            ana
        };
        assert_eq!(server.whereabouts(ana), Some("main"));
        assert_eq!(state(&server, ana), Some(before));
    }
}

#[test]
fn joining_twice_from_a_copy_never_copies_items() {
    let (mut server, _, ana, before) = playing();
    let again = join_again(&mut server, ana);
    assert!(server.kicked(ana).is_some());
    assert_eq!((server.whereabouts(ana), server.level().len()), (None, 1));
    assert_eq!(server.whereabouts(again), Some("main"));
    assert_eq!(state(&server, again), Some(before));
    assert_eq!(server.world("arena#1").map(Level::len), Some(0));
}

#[test]
fn stopping_the_server_saves_the_items_of_before_the_copy() {
    let (mut server, _, ana, before) = playing();
    let reason = Disconnect::new(0, "bye");
    server.change_in(None, |level, _| level.close_worlds(&reason));
    assert_eq!(server.kicked(ana), Some(&reason));
    assert_eq!(server.level().len(), 0);
    server.save();
    assert_eq!(stored(&server, ana), Some(before));
}

#[test]
fn a_module_that_fails_in_a_copy_sends_its_players_back() {
    let (mut server, _, ana, before) = playing();
    server.say(ana, "break");
    server.ticks(2);
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(state(&server, ana), Some(before));
    assert!(!server.level_mut().take_stop());
    assert!(server.world("arena#1").is_none());
    assert!(server.world("arena").is_some());
}

#[test]
fn a_copy_that_disappears_loses_nothing() {
    let (mut server, _, ana, before) = playing();
    server.close_world("arena#1");
    assert_eq!((server.whereabouts(ana), server.level().len()), (None, 0));
    let again = join_again(&mut server, ana);
    assert_eq!(state(&server, again), Some(before));
}

#[test]
fn going_from_a_copy_to_any_world_uses_the_items_of_before() {
    let (mut server, log, ana, before) = playing();
    order(&mut server, ana, "play arena");
    assert_eq!(server.whereabouts(ana), Some("arena#2"));
    assert_eq!(state(&server, ana).map(|now| now.items), Some(before.items));
    order(&mut server, ana, "kit");
    order(&mut server, ana, "go mine");
    assert_eq!(server.whereabouts(ana), Some("mine"));
    assert_eq!(count(&server, ana), 40);
    assert!(taken(&log).contains(&"mine joined 1".to_owned()));
    server.save();
    let world = stored(&server, ana).and_then(|record| record.world);
    assert_eq!(world.as_ref().map(WorldName::as_str), Some("mine"));
}

#[test]
fn players_stay_where_they_are_when_the_copy_cannot_be_opened() {
    let (mut server, log) = server();
    assert!(server.add_world("plain", GameMode::Survival).is_ok());
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 7));
    server.ticks(20);
    for (world, copy) in [("main", "plain#1"), ("mine", "plain#2")] {
        if world != "main" {
            order(&mut server, ana, "go mine");
        }
        taken(&log);
        order(&mut server, ana, "play plain");
        assert_eq!(
            (server.whereabouts(ana), count(&server, ana)),
            (Some(world), 7)
        );
        let lines = taken(&log);
        assert_eq!(lines[0], format!("asked {copy}"));
        assert!(
            lines[1].starts_with(&format!("{world} lost {copy}: ")),
            "{lines:?}"
        );
    }
    order(&mut server, ana, "go plain#2");
    assert_eq!(server.whereabouts(ana), Some("mine"));
}

#[test]
fn a_copy_closed_before_it_opens_never_receives_players() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    for world in ["main", "mine"] {
        order(&mut server, ana, &format!("go {world}"));
        taken(&log);
        order(&mut server, ana, "discard arena");
        assert_eq!(server.whereabouts(ana), Some(world));
        assert_eq!(taken(&log)[1..], ["closed true"]);
        let copies = server.level().worlds().filter(|name| name.is_copy());
        assert_eq!(copies.count(), 0);
        assert!(
            server
                .level_mut()
                .take_journal()
                .iter()
                .all(|entry| { !matches!(entry, JournalEntry::CopyFailed { .. }) })
        );
    }
}

#[test]
fn a_player_that_leaves_or_goes_elsewhere_stops_waiting_for_the_copy() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    let eva = server.join("Eva");
    server.ticks(20);
    server.say(ana, "play arena");
    server.console("world tp mine Ana");
    server.leave(luis);
    server.ticks(20);
    assert_eq!(server.whereabouts(ana), Some("mine"));
    assert_eq!(server.whereabouts(luis), None);
    assert_eq!(server.whereabouts(eva), Some("arena#1"));
}

#[test]
fn a_copy_that_refuses_a_player_changes_nothing() {
    let (mut server, log) = server();
    let closed = guarded_hosts(&log, &Arc::new(AtomicBool::new(true)));
    assert!(
        server
            .add_template("closed", GameMode::Survival, closed)
            .is_ok()
    );
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 7));
    server.ticks(20);
    walk(&mut server, ana, HOME);
    let before = state(&server, ana);
    server.messages(ana);
    order(&mut server, ana, "play closed");
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(state(&server, ana), before);
    let messages = server.messages(ana);
    assert!(
        messages.iter().any(|text| text.contains("has started")),
        "{messages:?}"
    );
}

#[test]
fn only_copies_can_be_closed_by_a_module() {
    let (mut server, log, ana, before) = playing();
    order(&mut server, ana, "go mine");
    taken(&log);
    for (name, is_closed) in [
        ("arena", false),
        ("main", false),
        ("mine", false),
        ("arena#9", false),
        ("arena#1", true),
    ] {
        order(&mut server, ana, &format!("close {name}"));
        assert_eq!(taken(&log), [format!("closed {is_closed}")]);
    }
    assert!(server.world("arena#1").is_none());
    assert!(server.world("arena").is_some());
    order(&mut server, ana, "play arena");
    assert_eq!(server.whereabouts(ana), Some("arena#2"));
    order(&mut server, ana, "end");
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(state(&server, ana).map(|now| now.items), Some(before.items));
    assert!(server.world("arena#2").is_none());
}

#[test]
fn an_empty_copy_closes_by_itself() {
    let (mut server, _, ana, _) = playing();
    let wait = u32::try_from(EMPTY_COPY_TICKS).unwrap_or(u32::MAX);
    order(&mut server, ana, "open mine");
    server.ticks(wait - 60);
    assert!(server.world("mine#2").is_some());
    server.ticks(100);
    assert!(server.world("mine#2").is_none());
    assert_eq!(server.whereabouts(ana), Some("arena#1"));
    server.leave(ana);
    server.ticks(wait - 60);
    assert!(server.world("arena#1").is_some());
    server.ticks(100);
    assert!(server.world("arena#1").is_none());
    let known: Vec<&str> = server.level().worlds().map(WorldName::as_str).collect();
    assert_eq!(known, ["main", "arena", "mine"]);
}

#[test]
fn there_is_a_limit_of_open_copies_and_closing_one_makes_room() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(20);
    order(&mut server, luis, "go mine");
    open_many(&mut server, ana, usize::from(LIMIT));
    let copies = server.level().worlds().filter(|name| name.is_copy());
    assert_eq!(copies.count(), usize::from(LIMIT));
    taken(&log);
    let refusal = format!("no more than {LIMIT} copies can be open");
    order(&mut server, ana, "open arena");
    order(&mut server, luis, "open arena");
    assert_eq!(taken(&log), [refusal.clone(), refusal]);
    assert_eq!(
        server.console("world create sky"),
        ["Opening the world sky"]
    );
    order(&mut server, ana, "close arena#7");
    taken(&log);
    order(&mut server, luis, "play arena");
    assert_eq!(server.whereabouts(luis), Some("arena#33"));
}

#[test]
fn a_server_without_copies_refuses_all_of_them() {
    let (mut server, log) = server();
    server.level_mut().limit_copies(0);
    let ana = server.join("Ana");
    taken(&log);
    order(&mut server, ana, "open arena");
    assert_eq!(taken(&log), ["no more than 0 copies can be open"]);
    assert_eq!(server.level().worlds().count(), 3);
}

#[test]
fn copies_asked_at_the_same_time_by_several_worlds_respect_the_limit() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    order(&mut server, luis, "go mine");
    open_many(&mut server, ana, usize::from(LIMIT) - 1);
    taken(&log);
    server.say(ana, "open arena");
    server.say(luis, "play arena");
    server.ticks(20);
    let lines = taken(&log);
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("mine lost arena#33: no more than")),
        "{lines:?}"
    );
    assert_eq!(server.whereabouts(luis), Some("mine"));
}

#[test]
fn the_name_of_a_copy_cannot_be_made_by_a_player() {
    let (mut server, log, ana, _) = playing();
    let listed = server.console("world list");
    assert!(
        listed.contains(&"arena#1: 1 players".to_owned()),
        "{listed:?}"
    );
    for line in ["world create arena#2", "world load arena#1"] {
        let answer = server.console(line);
        assert!(answer[0].contains("is not a world name"), "{answer:?}");
    }
    assert!(server.asked_worlds().is_empty());
    assert!(WorldName::parse("arena#1").is_err());
    for name in ["arena#1", "../arena", ""] {
        taken(&log);
        order(&mut server, ana, &format!("open {name}"));
        assert_eq!(
            taken(&log),
            [format!(
                "{name} is not the name of a world that can be copied"
            )]
        );
    }
    let luis = server.join("Luis");
    server.ticks(20);
    server.console("world tp arena#1 Luis");
    server.ticks(20);
    assert_eq!(server.whereabouts(luis), Some("arena#1"));
    let closing = server.console("world unload arena#1");
    assert_eq!(
        closing,
        ["Closing the world arena#1, its players go to the main world"]
    );
    assert_eq!(server.whereabouts(ana), Some("main"));
}

#[test]
fn a_copy_stays_open_when_its_world_is_closed() {
    let (mut server, log, ana, before) = playing();
    let luis = server.join("Luis");
    server.ticks(20);
    let ground = block(server.world("arena#1"));
    let closing = server.console("world unload arena");
    assert_eq!(
        closing,
        ["Closing the world arena, its players go to the main world"]
    );
    taken(&log);
    server.say(luis, "open arena");
    server.ticks(5);
    assert!(taken(&log).contains(&"main lost arena#2: the world it copies is closing".to_owned()));
    server.close_world("arena");
    server.ticks(20);
    assert_eq!(server.whereabouts(luis), Some("main"));
    assert_eq!(server.whereabouts(ana), Some("arena#1"));
    server.break_block(ana, BLOCK);
    assert_ne!(block(server.world("arena#1")), ground);
    order(&mut server, ana, "go main");
    assert_eq!(state(&server, ana), Some(before));
}

#[test]
fn returning_from_a_copy_cannot_be_refused() {
    for (origin, way, end) in [
        ("main", "go main", "main"),
        ("main", "end", "main"),
        ("main", "go mine", "main"),
        ("mine", "go mine", "mine"),
        ("mine", "end", "mine"),
        ("mine", "go main", "mine"),
    ] {
        let log = Log::default();
        let refuses = Arc::new(AtomicBool::new(false));
        let guarded = || guarded_hosts(&log, &refuses);
        let Ok(mut server) = TestServer::new(GameMode::Survival) else {
            unreachable!("the game data is valid");
        };
        for (name, modules) in [
            ("main", guarded()),
            ("mine", guarded()),
            ("arena", hosts(&log)),
        ] {
            let added = server.add_template(name, GameMode::Survival, modules);
            assert!(added.is_ok());
        }
        let ana = server.join("Ana");
        assert!(server.hold(ana, "dirt", 7));
        order(&mut server, ana, &format!("go {origin}"));
        order(&mut server, ana, "play arena");
        order(&mut server, ana, "kit");
        assert_eq!(server.whereabouts(ana), Some("arena#1"));
        refuses.store(true, Ordering::Relaxed);
        order(&mut server, ana, way);
        assert_eq!(server.kicked(ana), None, "{origin}, {way}");
        assert_eq!(server.whereabouts(ana), Some(end), "{origin}, {way}");
        assert_eq!(count(&server, ana), 7);
    }
}

#[test]
fn a_copy_starts_at_the_time_of_its_world() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    server.ticks(20);
    server.save();
    let Ok(arena) = WorldName::parse("arena") else {
        unreachable!("the name is valid");
    };
    server.change_in(Some(&arena), |level, out| {
        level.run_console("time set 13000", out)
    });
    assert_eq!(server.world("arena").map(Level::time), Some(13_000));
    order(&mut server, ana, "open arena");
    assert_eq!(server.world("arena#1").map(Level::time), Some(13_000));
}

#[test]
fn the_main_world_can_be_copied() {
    let log = Log::default();
    let Ok(mut server) = TestServer::new(GameMode::Creative) else {
        unreachable!("the game data is valid");
    };
    let wrong = server.add_template("main", GameMode::Survival, hosts(&log));
    assert!(matches!(wrong, Err(TestError::MainGameMode)));
    let added = server.add_template("main", GameMode::Creative, hosts(&log));
    assert!(added.is_ok());
    let ana = server.join("Ana");
    server.ticks(20);
    let air = Some(server.level().world().air());
    server.break_block(ana, BLOCK);
    assert_eq!(block(Some(server.level())), air);
    server.console("time set 13000");
    order(&mut server, ana, "play main");
    assert_eq!(server.whereabouts(ana), Some("main#1"));
    assert_eq!(block(server.world("main#1")), air);
    assert_eq!(server.world("main#1").map(Level::time), Some(13_000));
    let other = [3, GROUND, 2];
    server.break_block(ana, other);
    let at = |level: Option<&Level>| level.and_then(|level| level.world().block(other));
    assert_eq!(at(server.world("main#1")), air);
    assert_ne!(at(Some(server.level())), air);
    order(&mut server, ana, "end");
    assert_eq!(server.whereabouts(ana), Some("main"));
}

#[test]
fn a_copy_of_a_closed_world_opens_it_first() {
    let (mut server, log) = server();
    let ana = server.join("Ana");
    server.ticks(20);
    for (template, is_found) in [("sky", true), ("nowhere", false)] {
        taken(&log);
        server.say(ana, &format!("play {template}"));
        server.ticks(5);
        let asked = server.asked_worlds();
        let asked: Vec<_> = asked
            .iter()
            .map(|(name, is_new)| (name.as_str(), *is_new))
            .collect();
        assert_eq!(asked, [(template, false)]);
        assert_eq!(server.whereabouts(ana), Some("main"));
        if is_found {
            let added = server.add_template(template, GameMode::Survival, hosts(&log));
            assert!(added.is_ok());
            server.ticks(20);
            assert_eq!(server.whereabouts(ana), Some("sky#1"));
            order(&mut server, ana, "go main");
        } else if let Ok(name) = WorldName::parse(template) {
            server.change_in(None, |level, out| {
                level.refuse_world(&name, "it does not exist", out);
            });
            server.ticks(20);
            assert!(taken(&log).contains(&"main lost nowhere#2: it does not exist".to_owned()));
            assert_eq!(server.whereabouts(ana), Some("main"));
        }
    }
}

#[test]
fn opening_and_closing_many_copies_leaves_nothing_behind() {
    let (mut server, _) = server();
    let ana = server.join("Ana");
    assert!(server.hold(ana, "dirt", 9));
    for number in 1..=100 {
        server.ticks(20);
        server.say(ana, "play arena");
        server.ticks(3);
        let copy = format!("arena#{number}");
        assert_eq!(server.whereabouts(ana), Some(copy.as_str()));
        server.console(&format!("world unload {copy}"));
        server.ticks(2);
        assert!(server.world(&copy).is_none());
        assert_eq!(
            (server.whereabouts(ana), count(&server, ana)),
            (Some("main"), 9)
        );
    }
    assert_eq!(server.level().worlds().count(), 3);
}
