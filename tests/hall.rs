use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, Sender, channel};

use tokio::sync::{mpsc, watch};
use xo_config::WorldName;
use xo_player::{
    ChatLine, CopyNumbers, Decision, HallDoors, HallError, HallOrder, MAX_HALL_RESTARTS, Modules,
    PlayerProfile,
};
use xo_protocol::{GameMode, GamePacket};
use xo_server::api::{
    Change, Control, Hall, HallControl, Module, Note, Number, Owner, PlayerId, Setup, SetupError,
    Start, seconds,
};
use xo_server::{Halls, LedgerThread, MAX_WAITING_MESSAGES};
use xo_testing::TestServer;

const MATCHES: Number = Number::new("test:matches");

#[derive(Debug, PartialEq)]
enum Seen {
    Started(Start),
    Heard(String, String),
    Moved(PlayerId, Option<String>),
    NotSent(PlayerId, String),
    CopyFailed(String, String),
    Saved(i64),
    Tick,
}

enum Wish {
    Play(PlayerId),
    Do(PlayerId, String),
}

struct Queue {
    waiting: Vec<PlayerId>,
    seen: Sender<Seen>,
}

impl Queue {
    fn tell(&self, seen: Seen) {
        let _ = self.seen.send(seen);
    }
}

impl Hall for Queue {
    type Message = Wish;

    fn started(&mut self, _: &mut HallControl<'_, Self>, start: Start) {
        self.tell(Seen::Started(start));
    }

    fn heard(&mut self, hall: &mut HallControl<'_, Self>, from: &WorldName, wish: Wish) {
        let (id, text) = match wish {
            Wish::Play(id) => {
                if !self.waiting.contains(&id) {
                    self.waiting.push(id);
                }
                if self.waiting.len() >= 2 {
                    let arena = hall.open_copy("arena");
                    for id in self.waiting.drain(..2) {
                        hall.send_player(id, &arena);
                    }
                }
                return;
            }
            Wish::Do(id, text) => (id, text),
        };
        match text.split_once(' ') {
            Some(("send", world)) => hall.send_player(id, world),
            Some(("copy", world)) => {
                let copy = hall.open_copy(world);
                hall.send_player(id, &copy);
            }
            Some(("close", world)) => hall.close_world(world),
            Some(("note", world)) => hall.notify(world, id),
            Some(("tell", text)) => hall.tell(id, text),
            _ if text == "fail" => unreachable!("the test asks for a failure"),
            _ if text == "wait" => {
                hall.after(3, |hall, _| hall.tell(Seen::Saved(3)));
                hall.every(2, |hall, _| hall.tell(Seen::Tick));
            }
            _ if text == "save" => {
                let win = Change::new().add(&Owner::Server, &MATCHES, 1);
                hall.change(win, |hall, _, totals| {
                    hall.tell(Seen::Saved(totals.unwrap()[0]));
                });
            }
            _ => self.tell(Seen::Heard(from.to_string(), text)),
        }
    }

    fn moved(&mut self, hall: &mut HallControl<'_, Self>, id: PlayerId, world: Option<&WorldName>) {
        assert_eq!(hall.whereabouts(id), world);
        if world.is_none() {
            self.waiting.retain(|waiting| *waiting != id);
        }
        self.tell(Seen::Moved(id, world.map(WorldName::to_string)));
    }

    fn not_sent(&mut self, _: &mut HallControl<'_, Self>, id: PlayerId, world: &str) {
        self.tell(Seen::NotSent(id, world.to_owned()));
    }

    fn copy_failed(&mut self, _: &mut HallControl<'_, Self>, copy: &str, reason: &str) {
        self.tell(Seen::CopyFailed(copy.to_owned(), reason.to_owned()));
    }

    fn stopping(&mut self, hall: &mut HallControl<'_, Self>) {
        let last = Change::new().add(&Owner::Server, &MATCHES, 100);
        hall.change(last, |_, _, _| {});
    }
}

struct Nobody;

impl Hall for Nobody {
    type Message = u32;

    fn heard(&mut self, _: &mut HallControl<'_, Self>, _: &WorldName, _: u32) {}
}

struct Lobby(Option<Sender<Seen>>);

thread_local! {
    static SEEN: std::cell::RefCell<Option<Sender<Seen>>> = const { std::cell::RefCell::new(None) };
}

impl Module for Lobby {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        let seen = SEEN.take().ok_or("the test did not say who looks")?;
        setup.hall(move || Queue {
            waiting: Vec::new(),
            seen: seen.clone(),
        })
    }

    fn may_join(&mut self, profile: &PlayerProfile) -> Decision {
        Decision::allow_if(self.0.is_none() || profile.name != "Unwanted", "Not here")
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        assert_eq!(level.tell_hall::<Nobody>(7), Err(HallError::Unknown(7)));
        let wish = if line.message == "play" {
            Wish::Play(id)
        } else {
            Wish::Do(id, line.message.clone())
        };
        assert!(level.tell_hall::<Queue>(wish).is_ok());
    }

    fn heard(&mut self, _: &mut Control<'_, Self>, note: &Note) {
        if let (Some(id), Some(seen)) = (note.read::<PlayerId>(), &self.0) {
            let _ = seen.send(Seen::Heard(note.from.to_string(), id.to_string()));
        }
    }
}

fn server() -> (TestServer, Receiver<Seen>) {
    let (seen, received) = channel();
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    server.level_mut().install(Lobby(None)).unwrap();
    SEEN.set(Some(seen.clone()));
    let arena = Modules::default().with(move || Lobby(Some(seen.clone())));
    server.prepare(&arena).unwrap();
    server
        .add_template("arena", GameMode::Survival, arena)
        .unwrap();
    assert_eq!(received.recv(), Ok(Seen::Started(Start::First)));
    (server, received)
}

fn at(id: PlayerId, world: &str) -> Seen {
    Seen::Moved(id, Some(world.to_owned()))
}

fn all(seen: &Receiver<Seen>) -> Vec<Seen> {
    seen.try_iter().collect()
}

#[test]
fn a_hundred_players_of_four_worlds_play_fifty_matches() {
    let (mut server, seen) = server();
    for world in ["one", "two", "three"] {
        server
            .add_world_with(world, GameMode::Survival, |level| {
                level.install(Lobby(None))
            })
            .unwrap();
    }
    let players: Vec<PlayerId> = (0..100)
        .map(|number| server.join(&format!("Player{number}")))
        .collect();
    for (id, world) in players
        .iter()
        .zip(["main", "one", "two", "three"].iter().cycle())
    {
        if *world != "main" {
            server.console(&format!("world tp {world} Player{}", id - 1));
        }
    }
    server.ticks(3);
    server.say(players[0], "play");
    for id in &players {
        server.say(*id, "play");
    }
    server.ticks(6);
    let mut arenas: BTreeMap<String, BTreeSet<PlayerId>> = BTreeMap::new();
    for seen in all(&seen) {
        match seen {
            Seen::Moved(id, Some(world)) if world.starts_with("arena") => {
                assert!(arenas.entry(world).or_default().insert(id));
            }
            Seen::Moved(_, Some(_)) => {}
            other => unreachable!("{other:?}"),
        }
    }
    assert_eq!(arenas.len(), 50);
    assert!(arenas.values().all(|players| players.len() == 2));
    let playing: BTreeSet<PlayerId> = arenas.values().flatten().copied().collect();
    assert_eq!(playing.len(), 100);
}

#[test]
fn who_leaves_the_queue_never_gets_a_match() {
    let (mut server, seen) = server();
    let [ana, luis, eva] = ["Ana", "Luis", "Eva"].map(|name| server.join(name));
    server.tick();
    server.say(ana, "play");
    server.leave(ana);
    let short = server.join("Short");
    server.say(short, "play");
    server.leave(short);
    server.ticks(2);
    server.say(luis, "play");
    server.ticks(3);
    assert_eq!(server.whereabouts(luis), Some("main"));
    server.say(eva, "play");
    server.ticks(4);
    let arena = server.whereabouts(luis).unwrap().to_owned();
    assert!(arena.starts_with("arena"));
    assert_eq!(server.whereabouts(eva), Some(arena.as_str()));
    let seen = all(&seen);
    assert!(seen.contains(&Seen::Moved(ana, None)));
    assert!(seen.contains(&Seen::Moved(short, None)));
}

#[test]
fn a_hall_knows_which_players_did_not_arrive() {
    let (mut server, seen) = server();
    let ana = server.join("Ana");
    let unwanted = server.join("Unwanted");
    server.tick();
    all(&seen);

    server.say(ana, "send nowhere");
    server.say(unwanted, "send arena");
    server.ticks(3);
    let refused = all(&seen);
    assert!(refused.contains(&Seen::NotSent(ana, "nowhere".to_owned())));
    assert!(refused.contains(&Seen::NotSent(unwanted, "arena".to_owned())));
    assert!(!refused.contains(&at(unwanted, "arena")));
    assert_eq!(server.whereabouts(unwanted), Some("main"));

    server.say(ana, "send arena");
    server.ticks(3);
    server.say(ana, "send main");
    server.ticks(3);
    assert_eq!(all(&seen), [at(ana, "arena"), at(ana, "main")]);

    server.level_mut().limit_copies(0);
    server.say(ana, "copy arena");
    server.ticks(3);
    let failed = all(&seen);
    let [Seen::CopyFailed(copy, reason), Seen::NotSent(id, world)] = &failed[..] else {
        unreachable!("{failed:?}");
    };
    assert_eq!((*id, world), (ana, copy));
    assert!(copy.starts_with("arena#") && reason.contains("copies"));
}

#[test]
fn a_hall_talks_to_players_and_worlds_and_closes_copies() {
    let (mut server, seen) = server();
    let ana = server.join("Ana");
    server.say(ana, "copy arena");
    server.ticks(4);
    let copy = server.whereabouts(ana).unwrap().to_owned();
    assert!(copy.starts_with("arena#"));
    assert_eq!(all(&seen), [at(ana, "main"), at(ana, &copy)]);
    server.packets(ana);
    server.say(ana, "tell Fight!");
    server.say(ana, &format!("note {copy}"));
    server.say(ana, "hello");
    server.ticks(3);
    let told = server.packets(ana);
    let told = told.iter().any(|packet| {
        matches!(packet, GamePacket::Text(_)) && format!("{packet:?}").contains("Fight!")
    });
    assert!(told);
    let heard = |from: &str, text: &str| Seen::Heard(from.to_owned(), text.to_owned());
    assert_eq!(
        all(&seen),
        [heard(&copy, "hello"), heard("main", &ana.to_string())]
    );
    server.say(ana, &format!("close {copy}"));
    server.ticks(3);
    assert_eq!(server.whereabouts(ana), Some("main"));
    assert_eq!(all(&seen), [at(ana, "main")]);
    server.say(ana, "copy Not a world");
    server.ticks(3);
    let failed = all(&seen);
    assert!(failed.contains(&Seen::NotSent(ana, "Not a world".to_owned())));
    let is_failure =
        |seen: &Seen| matches!(seen, Seen::CopyFailed(name, _) if name == "Not a world");
    assert!(failed.iter().any(is_failure));
}

#[test]
fn a_failed_hall_starts_again_and_the_fourth_failure_stops_the_server() {
    let (mut server, seen) = server();
    let ana = server.join("Ana");
    server.say(ana, "wait");
    server.say(ana, "play");
    server.tick();
    all(&seen);
    for _ in 0..MAX_HALL_RESTARTS {
        server.say(ana, "fail");
        server.ticks(10);
        assert_eq!(
            all(&seen),
            [Seen::Started(Start::AfterFailure), at(ana, "main")]
        );
        assert!(!server.level_mut().take_stop());
    }
    server.ticks(u32::try_from(seconds(60)).unwrap());
    server.say(ana, "fail");
    server.tick();
    assert_eq!(all(&seen).len(), 2);
    assert!(!server.level_mut().take_stop());
    for _ in 0..MAX_HALL_RESTARTS {
        assert!(!server.level_mut().take_stop());
        server.say(ana, "fail");
        server.tick();
    }
    assert!(server.level_mut().take_stop());
    server.say(ana, "hello");
    server.tick();
    assert_eq!(all(&seen).len(), 2 * (MAX_HALL_RESTARTS - 1));
}

#[test]
fn a_hall_waits_saves_and_saves_once_more_while_stopping() {
    let (mut server, seen) = server();
    let ana = server.join("Ana");
    server.tick();
    all(&seen);
    server.say(ana, "save");
    server.tick();
    server.say(ana, "save");
    server.tick();
    assert_eq!(all(&seen), [Seen::Saved(1), Seen::Saved(2)]);
    server.say(ana, "wait");
    server.ticks(7);
    assert_eq!(
        all(&seen),
        [Seen::Tick, Seen::Saved(3), Seen::Tick, Seen::Tick]
    );
    server.stop_halls();
    let stored = server
        .ledger()
        .read(&[(Owner::Server, "test:matches".into())])
        .unwrap();
    let stored = stored[0].clone().unwrap().unwrap();
    assert_eq!(stored.value, xo_player::DataValue::Number(102));
}

#[test]
fn the_same_hall_is_not_opened_twice() {
    let mut setup = Setup::default();
    setup.hall(|| Nobody).unwrap();
    let twice = setup.hall(|| Nobody).unwrap_err().to_string();
    assert!(twice.contains("Nobody"), "{twice}");
    assert_eq!(setup.take_halls().len(), 1);
}

struct Slow {
    may_go_on: Receiver<()>,
    heard: Sender<u32>,
}

impl Hall for Slow {
    type Message = u32;

    fn heard(&mut self, hall: &mut HallControl<'_, Self>, _: &WorldName, number: u32) {
        if number == 0 {
            self.may_go_on.recv().unwrap();
        }
        hall.tell(1, number.to_string());
        self.heard.send(number).unwrap();
    }

    fn stopping(&mut self, hall: &mut HallControl<'_, Self>) {
        let last = Change::new().add(&Owner::Server, &MATCHES, 5);
        hall.change(last, |_, _, _| {});
    }
}

struct Teller;

impl Module for Teller {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, _: PlayerId, line: &ChatLine) {
        let mut accepted = 0;
        for number in 0..line.message.parse().unwrap() {
            match level.tell_hall::<Slow>(number) {
                Ok(()) => accepted += 1,
                Err(HallError::Full(back) | HallError::Closed(back)) => assert_eq!(back, number),
                Err(HallError::Unknown(_)) => unreachable!("the hall is known"),
            }
        }
        level.broadcast(format!("accepted {accepted}"));
    }
}

fn accepted(server: &mut TestServer, id: PlayerId, sent: usize) -> bool {
    server.packets(id);
    server.say(id, &(sent + 1).to_string());
    let packets = format!("{:?}", server.packets(id));
    packets.contains(&format!("accepted {sent}"))
}

#[tokio::test]
async fn a_slow_hall_gives_back_what_does_not_fit_and_loses_nothing_it_took() {
    let folder = std::env::temp_dir().join(format!("xo-hall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let ledger = LedgerThread::start(&folder.join("data.redb"), None).unwrap();
    let (go_on, may_go_on) = channel();
    let (heard, received) = channel();
    let parts = std::cell::Cell::new(Some((may_go_on, heard)));
    let mut setup = Setup::default();
    setup
        .hall(move || {
            let (may_go_on, heard) = parts.take().unwrap();
            Slow { may_go_on, heard }
        })
        .unwrap();
    let halls = Halls::new(setup.take_halls());
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    let doors: HallDoors = halls.doors();
    let copies: CopyNumbers = server.level_mut().open_halls(doors);
    server.level_mut().install(Teller).unwrap();
    let ana = server.join("Ana");

    let (orders, mut ordered) = mpsc::channel(8);
    assert!(accepted(&mut server, ana, MAX_WAITING_MESSAGES));
    let (_, options) = watch::channel(
        setup
            .take_options()
            .read(|_, defaults| Ok::<_, std::io::Error>(defaults.to_owned()))
            .unwrap(),
    );
    let open = halls
        .start(&copies, &options, &ledger.orders(), &orders)
        .unwrap();
    drop(orders);
    go_on.send(()).unwrap();
    for number in 0..MAX_WAITING_MESSAGES {
        let order = ordered.recv().await.unwrap();
        assert_eq!(order, (0, HallOrder::Tell(1, number.to_string())));
    }
    assert_eq!(received.try_iter().count(), MAX_WAITING_MESSAGES);
    drop(ordered);
    open.close().await;
    server.say(ana, "1");
    ledger.close().await;
    let mut file = xo_storage::DataFile::open(&folder.join("data.redb")).unwrap();
    let wanted = [(Owner::Server, "test:matches".into())];
    let stored = xo_player::Ledger::read(&mut file, &wanted).unwrap();
    assert_eq!(
        stored[0].clone().unwrap().unwrap().value,
        xo_player::DataValue::Number(5)
    );
    drop(file);
    let _ = std::fs::remove_dir_all(&folder);
}
