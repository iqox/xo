use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use redb::backends::InMemoryBackend;
use redb::{Database, ReadableDatabase, StorageBackend, TableDefinition};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use xo_config::WorldName;
use xo_player::{
    AccountKey, ChangeAnswer, ChatLine, DataAnswer, DataOutcome, DataRequest, MAX_CHANGE_STEPS,
    MAX_RECORD_BYTES, MAX_WAITING_DATA_REQUESTS, MAX_WORDS_BYTES, Modules, NumberedChange,
    ReadAnswer,
};
use xo_protocol::GameMode;
use xo_server::api::{
    Change, Control, DataError, DataValue, Found, Key, Ledger, LedgerError, Module, Number, Owner,
    PlayerId, PlayerProfile, Record, Setup, SetupError, Standing, StoredValue, Words,
};
use xo_server::{LedgerOrder, LedgerThread};
use xo_storage::DataFile;
use xo_testing::{MemoryLedger, TestServer};

const COINS: Number = Number::ranked("test:coins");
const LIVES: Number = Number::new("test:lives");
const TITLE: Words = Words::new("test:title");
const PROFILE: Record = Record::new("test:profile");
const KITS: Record<Vec<String>> = Record::new("test:kits");
const DATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("data");
const NEVER: u64 = u64::MAX;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("xo-ledger-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn data(&self) -> PathBuf {
        self.0.join("data.redb")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn player(number: u8) -> Owner {
    Owner::Player(AccountKey::Xuid(number.to_string()))
}

fn change(ledger: &mut dyn Ledger, change: Change) -> ChangeAnswer {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut id = [0; 16];
    id[..8].copy_from_slice(&NEXT.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    ledger.change(&[NumberedChange { id, change }]).unwrap()[0].clone()
}

fn read<K: Key>(ledger: &mut dyn Ledger, owner: &Owner, key: &K) -> Option<K::Value> {
    let stored = ledger
        .read(&[(owner.clone(), key.name().to_owned())])
        .unwrap();
    let stored = stored[0].clone().unwrap()?;
    Some(K::decode(stored.value).unwrap())
}

fn revision(ledger: &mut dyn Ledger, owner: &Owner, key: &str) -> u64 {
    let stored = ledger.read(&[(owner.clone(), key.to_owned())]).unwrap();
    stored[0].clone().unwrap().map_or(0, |found| found.revision)
}

fn on_both_ledgers(name: &str, check: impl Fn(&mut dyn Ledger)) {
    let folder = Folder::new(name);
    check(&mut DataFile::open(&folder.data()).unwrap());
    check(&mut MemoryLedger::new());
}

#[test]
fn every_kind_of_value_survives_a_restart() {
    let folder = Folder::new("restart");
    let arena = Owner::World(WorldName::parse("arena").unwrap());
    let kits = vec!["archer".to_owned(), "tank".to_owned()];
    let written = Change::new()
        .add(&player(1), &COINS, 42)
        .add(&player(2), &COINS, i64::MIN)
        .set(&arena, &TITLE, "Año 1".to_owned())
        .set(&arena, &KITS, kits.clone())
        .set(&Owner::Server, &PROFILE, json!({"season": 4}));
    let mut file = DataFile::open(&folder.data()).unwrap();
    assert_eq!(change(&mut file, written), Ok(vec![42, i64::MIN]));
    drop(file);

    let file = &mut DataFile::open(&folder.data()).unwrap();
    assert_eq!(read(file, &player(1), &COINS), Some(42));
    assert_eq!(read(file, &player(2), &COINS), Some(i64::MIN));
    assert_eq!(read(file, &arena, &TITLE), Some("Año 1".to_owned()));
    assert_eq!(read(file, &arena, &KITS), Some(kits));
    assert_eq!(
        read(file, &Owner::Server, &PROFILE),
        Some(json!({"season": 4}))
    );
    assert_eq!(read(file, &player(3), &COINS), None);
}

#[test]
fn a_refused_change_changes_nothing() {
    on_both_ledgers("refused", |ledger| {
        let one = player(1);
        let start = Change::new()
            .add(&one, &COINS, 10)
            .set(&one, &TITLE, "old".to_owned());
        assert_eq!(change(ledger, start), Ok(vec![10]));
        let bought = || Change::new().set(&one, &TITLE, "new".to_owned());
        let old = revision(ledger, &one, TITLE.name());
        let refused = [
            (bought().take(&one, &COINS, 11), DataError::NotEnough),
            (bought().take(&player(2), &COINS, 1), DataError::NotEnough),
            (bought().add(&one, &COINS, i64::MAX), DataError::Invalid),
            (
                bought().add(&one, &Number::owned(TITLE.name()), 1),
                DataError::WrongType,
            ),
            (
                bought().set(&one, &Words::owned(COINS.name()), String::new()),
                DataError::WrongType,
            ),
            (
                bought().replace(&one, &COINS, old + 7, 1),
                DataError::Changed,
            ),
            (bought().replace(&one, &LIVES, 1, 1), DataError::Changed),
            (
                bought().replace(&one, &TITLE, old, "late".to_owned()),
                DataError::Changed,
            ),
        ];
        for (refused, reason) in refused {
            assert_eq!(change(ledger, refused), Err(reason));
            assert_eq!(read(ledger, &one, &COINS), Some(10));
            assert_eq!(read(ledger, &one, &TITLE), Some("old".to_owned()));
            assert_eq!(read(ledger, &one, &LIVES), None);
            assert_eq!(read(ledger, &player(2), &COINS), None);
            assert_eq!(ledger.top(COINS.name(), 9).unwrap().len(), 1);
        }
        let paid = bought().take(&one, &COINS, 10).add(&player(2), &COINS, 10);
        assert_eq!(change(ledger, paid), Ok(vec![0, 10]));
        assert_eq!(read(ledger, &one, &TITLE), Some("new".to_owned()));
    });
}

#[test]
fn a_replacement_notices_a_value_that_was_removed_and_written_again() {
    on_both_ledgers("again", |ledger| {
        let owner = &player(1);
        let text = |text: &str| text.to_owned();
        let first = Change::new().replace(owner, &TITLE, 0, text("first"));
        assert_eq!(change(ledger, first), Ok(vec![]));
        let seen = revision(ledger, owner, TITLE.name());
        assert_eq!(
            change(ledger, Change::new().remove(owner, &TITLE)),
            Ok(vec![])
        );
        assert_eq!(read(ledger, owner, &TITLE), None);
        let again = Change::new().set(owner, &TITLE, text("again"));
        assert_eq!(change(ledger, again), Ok(vec![]));
        let late = Change::new().replace(owner, &TITLE, seen, text("late"));
        assert_eq!(change(ledger, late), Err(DataError::Changed));
        let seen = revision(ledger, owner, TITLE.name());
        let last = Change::new().replace(owner, &TITLE, seen, text("last"));
        assert_eq!(change(ledger, last), Ok(vec![]));
        assert_eq!(read(ledger, owner, &TITLE), Some(text("last")));
    });
}

#[test]
fn what_is_too_large_or_badly_named_never_reaches_a_ledger() {
    let one = &player(1);
    let copy = Owner::World(WorldName::main().copy(1));
    let nobody = Owner::Player(AccountKey::Xuid(String::new()));
    let many = |steps| (0..steps).fold(Change::new(), |change, _| change.add(one, &COINS, 1));
    assert!(many(MAX_CHANGE_STEPS).steps().is_ok());
    let text = |length| Change::new().set(one, &TITLE, "a".repeat(length));
    assert!(text(MAX_WORDS_BYTES).steps().is_ok());
    let record = |length| Change::new().set(one, &PROFILE, Value::from("a".repeat(length)));
    assert!(record(MAX_RECORD_BYTES - 2).steps().is_ok());
    let named = |name: &str| Change::new().add(one, &Number::owned(name), 1);
    let long = format!("a:{}", "b".repeat(127));
    let invalid = [
        many(MAX_CHANGE_STEPS + 1),
        text(MAX_WORDS_BYTES + 1),
        text(MAX_WORDS_BYTES + 1).add(one, &COINS, 1),
        record(MAX_RECORD_BYTES - 1),
        Change::new().add(&copy, &COINS, 1),
        Change::new().add(&nobody, &COINS, 1),
        named("coins"),
        named(":coins"),
        named("test:"),
        named("test:my coins"),
        named("test:a\0b"),
        named(&long),
    ];
    for change in invalid {
        assert_eq!(change.steps(), Err(DataError::Invalid));
    }
}

#[test]
fn the_highest_numbers_come_first_and_follow_every_change() {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    let folder = Folder::new("top");
    server.keep_data_in(DataFile::open(&folder.data()).unwrap());
    let (bank, events) = Bank::new();
    server.level_mut().install(bank).unwrap();
    for (name, coins) in [("Ana", -10), ("Luis", 0), ("Eva", 50), ("Zoe", 50)] {
        let id = server.join(name);
        server.say(id, &format!("add {coins}"));
    }
    let top = |server: &mut TestServer, count| -> Vec<(String, i64)> {
        let standings = server.ledger().top(COINS.name(), count).unwrap();
        let pair = |standing: Standing| (standing.name, standing.value);
        standings.into_iter().map(pair).collect()
    };
    let named = |list: &[(&str, i64)]| -> Vec<(String, i64)> {
        let pair = |(name, value): &(&str, i64)| ((*name).to_owned(), *value);
        list.iter().map(pair).collect()
    };
    let all = [("Eva", 50), ("Zoe", 50), ("Luis", 0), ("Ana", -10)];
    assert_eq!(top(&mut server, 255), named(&all));
    assert_eq!(top(&mut server, 2), named(&all[..2]));
    assert_eq!(top(&mut server, 0), named(&[]));

    let unnamed = Change::new()
        .add(&player(1), &Number::owned(COINS.name()), 100)
        .remove(&player(3), &COINS);
    assert_eq!(change(server.ledger(), unnamed), Ok(vec![90]));
    let after = [("Ana", 90), ("Zoe", 50), ("Luis", 0)];
    assert_eq!(top(&mut server, 255), named(&after));

    events.try_iter().for_each(drop);
    server.say(1, "top");
    let Ok(Event::Top(Ok(standings))) = events.try_recv() else {
        unreachable!("the callback gets the list");
    };
    assert_eq!(standings.len(), 2);
    assert_eq!(standings[0].owner, player(1));
}

#[test]
fn one_unreadable_value_does_not_stop_the_others() {
    let folder = Folder::new("unreadable");
    let mut file = DataFile::open(&folder.data()).unwrap();
    let both = Change::new()
        .add(&player(1), &COINS, 1)
        .add(&player(2), &COINS, 2);
    change(&mut file, both).unwrap();
    drop(file);
    let database = Database::open(folder.data()).unwrap();
    let place = [[2, 1].as_slice(), b"1test:coins"].concat();
    let read_only = database.begin_read().unwrap();
    let table = read_only.open_table(DATA).unwrap();
    let mut bytes = table
        .get(place.as_slice())
        .unwrap()
        .unwrap()
        .value()
        .to_vec();
    bytes[0] = 9;
    drop((table, read_only));
    let transaction = database.begin_write().unwrap();
    let mut table = transaction.open_table(DATA).unwrap();
    table.insert(place.as_slice(), bytes.as_slice()).unwrap();
    drop(table);
    transaction.commit().unwrap();
    drop(database);

    let mut file = DataFile::open(&folder.data()).unwrap();
    let wanted = [
        (player(1), COINS.name().to_owned()),
        (player(2), COINS.name().to_owned()),
    ];
    let found = file.read(&wanted).unwrap();
    assert_eq!(found[0], Err(DataError::WrongType));
    assert!(found[1].is_ok());
    let numbered = |id, owner| NumberedChange {
        id: [id; 16],
        change: Change::new().add(&player(owner), &COINS, 1),
    };
    let answers = file.change(&[numbered(1, 1), numbered(2, 2)]).unwrap();
    assert_eq!(answers, [Err(DataError::WrongType), Ok(vec![3])]);
}

#[derive(Clone, Debug)]
struct Disk {
    contents: Arc<InMemoryBackend>,
    until_failure: Arc<AtomicU64>,
    is_failing_forever: bool,
}

impl Disk {
    fn new(is_failing_forever: bool) -> Self {
        Self {
            contents: Arc::new(InMemoryBackend::new()),
            until_failure: Arc::new(AtomicU64::new(NEVER)),
            is_failing_forever,
        }
    }

    fn file(&self) -> DataFile {
        let disk = self.clone();
        let open = move || Ok(Database::builder().create_with_backend(disk.clone())?);
        DataFile::opened_by(open).unwrap()
    }

    fn step(&self) -> io::Result<()> {
        match self.until_failure.load(Ordering::SeqCst) {
            NEVER => Ok(()),
            0 => {
                if !self.is_failing_forever {
                    self.until_failure.store(NEVER, Ordering::SeqCst);
                }
                Err(io::Error::other("the disk failed"))
            }
            left => {
                self.until_failure.store(left - 1, Ordering::SeqCst);
                Ok(())
            }
        }
    }
}

impl StorageBackend for Disk {
    fn len(&self) -> io::Result<u64> {
        self.contents.len()
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        self.contents.read(offset, out)
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        self.step()?;
        self.contents.set_len(len)
    }

    fn sync_data(&self) -> io::Result<()> {
        self.step()
    }

    fn write(&self, offset: u64, data: &[u8]) -> io::Result<()> {
        self.step()?;
        self.contents.write(offset, data)
    }
}

fn five_and_five() -> Change {
    Change::new()
        .add(&player(1), &COINS, 5)
        .add(&player(2), &COINS, 5)
}

#[test]
fn a_change_the_disk_interrupts_once_is_never_applied_twice() {
    for step in 0..100 {
        let disk = Disk::new(false);
        let mut file = disk.file();
        change(&mut file, five_and_five()).unwrap();
        disk.until_failure.store(step, Ordering::SeqCst);
        assert_eq!(change(&mut file, five_and_five()), Ok(vec![10, 10]));
        if disk.until_failure.load(Ordering::SeqCst) != NEVER {
            assert!(step > 3, "only {step} failures were tried");
            return;
        }
        assert_eq!(read(&mut file, &player(1), &COINS), Some(10));
        assert_eq!(file.top(COINS.name(), 9).unwrap().len(), 2);
    }
    unreachable!("a change takes fewer steps");
}

#[test]
fn a_dead_disk_refuses_changes_and_keeps_whole_ones() {
    for step in 0..12 {
        let disk = Disk::new(true);
        let mut file = disk.file();
        change(&mut file, five_and_five()).unwrap();
        disk.until_failure.store(step, Ordering::SeqCst);
        let numbered = NumberedChange {
            id: [9; 16],
            change: five_and_five(),
        };
        let answer = file.change(&[numbered]);
        disk.until_failure.store(NEVER, Ordering::SeqCst);
        let one = read(&mut file, &player(1), &COINS);
        assert_eq!(one, read(&mut file, &player(2), &COINS));
        assert!(one == Some(10) || (one == Some(5) && answer.is_err()));
    }
}

fn request(change: Change) -> DataRequest {
    DataRequest::Change(change)
}

async fn ask(
    orders: &mpsc::Sender<LedgerOrder>,
    request: DataRequest,
    answers: &mpsc::Sender<(u64, DataAnswer)>,
) {
    let answers = answers.clone();
    let order = LedgerOrder::Answer {
        id: 7,
        request,
        answers,
    };
    assert!(orders.send(order).await.is_ok());
}

#[tokio::test]
async fn two_worlds_changing_the_same_number_lose_nothing() {
    let folder = Folder::new("worlds");
    let ledger = LedgerThread::start(&folder.data(), None).unwrap();
    let worlds = [ledger.orders(), ledger.orders()].map(|orders| {
        tokio::spawn(async move {
            let (sender, mut answers) = mpsc::channel(MAX_WAITING_DATA_REQUESTS);
            for _ in 0..250 {
                let add = Change::new().add(&player(1), &COINS, 40);
                ask(&orders, request(add), &sender).await;
            }
            drop(sender);
            let mut totals = Vec::new();
            while let Some((7, Ok(DataOutcome::Changed(total)))) = answers.recv().await {
                totals.extend(total);
            }
            totals
        })
    });
    let mut totals = Vec::new();
    for world in worlds {
        totals.extend(world.await.unwrap());
    }
    totals.sort_unstable();
    let expected: Vec<i64> = (1..=500).map(|count| count * 40).collect();
    assert_eq!(totals, expected);
    ledger.close().await;
    let mut file = DataFile::open(&folder.data()).unwrap();
    assert_eq!(read(&mut file, &player(1), &COINS), Some(20_000));
}

#[tokio::test]
async fn closing_saves_what_was_asked_before_and_a_backup_opens_by_itself() {
    let folder = Folder::new("closing");
    let ledger = LedgerThread::start(&folder.data(), None).unwrap();
    let orders = ledger.orders();
    let (sender, answers) = mpsc::channel(1);
    drop(answers);
    for _ in 0..100 {
        let add = Change::new().add(&player(1), &COINS, 1);
        ask(&orders, request(add), &sender).await;
    }
    let (taker, backup) = oneshot::channel();
    assert!(orders.send(LedgerOrder::BackUp(taker)).await.is_ok());
    let backup = backup.await.unwrap().unwrap().unwrap();
    let add = Change::new().add(&player(1), &COINS, 1);
    ask(&orders, request(add), &sender).await;
    drop(orders);
    let copy = folder.0.join("copy.redb");
    backup.write(&copy, || false).unwrap();
    drop(backup);
    ledger.close().await;

    let mut file = DataFile::open(&folder.data()).unwrap();
    assert_eq!(read(&mut file, &player(1), &COINS), Some(101));
    let mut file = DataFile::open(&copy).unwrap();
    assert_eq!(read(&mut file, &player(1), &COINS), Some(100));
    assert_eq!(file.top(COINS.name(), 1).unwrap()[0].value, 100);
    let late = Change::new().set(&player(1), &COINS, 1);
    assert_eq!(change(&mut file, late), Ok(vec![]));
    assert!(revision(&mut file, &player(1), COINS.name()) > 100);
}

struct External {
    work: Sender<()>,
    may_go_on: Receiver<()>,
}

impl Ledger for External {
    fn read(&mut self, _: &[(Owner, String)]) -> Result<Vec<ReadAnswer>, LedgerError> {
        unreachable!("this ledger breaks when it reads")
    }

    fn change(&mut self, changes: &[NumberedChange]) -> Result<Vec<ChangeAnswer>, LedgerError> {
        self.work.send(())?;
        self.may_go_on.recv()?;
        Ok(vec![Ok(vec![99]); changes.len()])
    }

    fn top(&mut self, _: &str, _: u8) -> Result<Vec<Standing>, LedgerError> {
        Err("the connection was lost".into())
    }
}

#[tokio::test]
async fn a_slow_or_broken_external_ledger_only_delays_the_answers() {
    let (work, has_work) = channel();
    let (go_on, may_go_on) = channel();
    let external = External { work, may_go_on };
    let ledger = LedgerThread::start(Path::new("unused"), Some(Box::new(external))).unwrap();
    assert!(!Path::new("unused").exists());
    let orders = ledger.orders();
    let (sender, mut answers) = mpsc::channel(MAX_WAITING_DATA_REQUESTS);
    let add = || request(Change::new().add(&player(1), &COINS, 1));
    ask(&orders, add(), &sender).await;
    has_work.recv_timeout(Duration::from_secs(10)).unwrap();
    for _ in 1..MAX_WAITING_DATA_REQUESTS {
        let order = LedgerOrder::Answer {
            id: 8,
            request: add(),
            answers: sender.clone(),
        };
        assert!(orders.try_send(order).is_ok());
    }
    assert!(answers.try_recv().is_err());
    go_on.send(()).unwrap();
    go_on.send(()).unwrap();
    for _ in 0..MAX_WAITING_DATA_REQUESTS {
        let (_, answer) = answers.recv().await.unwrap();
        assert_eq!(answer, Ok(DataOutcome::Changed(vec![99])));
    }
    let broken = [
        DataRequest::Top(COINS.name().to_owned(), 5),
        DataRequest::Read(player(1), COINS.name().to_owned()),
        DataRequest::Top(COINS.name().to_owned(), 5),
    ];
    for request in broken {
        ask(&orders, request, &sender).await;
        let (_, answer) = answers.recv().await.unwrap();
        assert_eq!(answer, Err(DataError::NotSaved));
    }
    let (taker, backup) = oneshot::channel();
    assert!(orders.send(LedgerOrder::BackUp(taker)).await.is_ok());
    assert!(backup.await.unwrap().unwrap().is_none());
    drop(orders);
    ledger.close().await;
}

#[derive(Debug, PartialEq)]
enum Event {
    Changed(Result<Vec<i64>, DataError>),
    Read(Result<Found<i64>, DataError>),
    Top(Result<Vec<Standing>, DataError>),
}

struct Bank {
    events: Sender<Event>,
}

impl Bank {
    fn new() -> (Self, Receiver<Event>) {
        let (events, received) = channel();
        (Self { events }, received)
    }

    fn add(&self, level: &mut Control<'_, Self>, owner: &Owner, coins: i64) {
        let change = Change::new().add(owner, &COINS, coins);
        level.change(change, |bank, _, totals| bank.tell(Event::Changed(totals)));
    }

    fn tell(&self, event: Event) {
        let _ = self.events.send(event);
    }
}

impl Module for Bank {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if !level.name().is_main() {
            let owner = level.account(id).unwrap();
            level.read(&owner, &COINS, |bank, _, found| {
                bank.tell(Event::Read(found));
            });
        }
    }

    fn left(&mut self, level: &mut Control<'_, Self>, _: PlayerId, profile: &PlayerProfile) {
        if level.name().is_main() {
            self.add(level, &Owner::Player(profile.account()), 7);
        }
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        let owner = level.account(id).unwrap();
        match line.message.split_once(' ') {
            Some(("add", coins)) => self.add(level, &owner, coins.parse().unwrap()),
            Some(("spam", times)) => {
                for _ in 0..times.parse().unwrap() {
                    self.add(level, &owner, 1);
                }
            }
            _ if line.message == "top" => {
                level.top(&COINS, 2, |bank, _, top| bank.tell(Event::Top(top)));
            }
            _ => level.top(&LIVES, 2, move |bank, level, top| {
                level.tell(id, "answered");
                bank.tell(Event::Top(top));
            }),
        }
    }
}

#[test]
fn a_change_made_while_leaving_is_seen_by_the_next_world_and_keeps_the_name() {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    let (bank, here) = Bank::new();
    server.level_mut().install(bank).unwrap();
    let (bank, there) = Bank::new();
    server
        .add_world_with("arena", GameMode::Survival, |level| level.install(bank))
        .unwrap();
    let ana = server.join("Ana");
    server.console("world tp arena Ana");
    server.ticks(5);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    assert_eq!(here.try_recv(), Ok(Event::Changed(Ok(vec![7]))));
    let Ok(Event::Read(Ok(found))) = there.try_recv() else {
        unreachable!("the arena reads the coins");
    };
    assert_eq!(found.value, Some(7));
    assert_eq!(server.ledger().top(COINS.name(), 1).unwrap()[0].name, "Ana");
}

#[test]
fn a_world_with_too_many_waiting_requests_is_told_and_goes_on() {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    let (bank, events) = Bank::new();
    server.level_mut().install(bank).unwrap();
    let ana = server.join("Ana");
    server.say(ana, &format!("spam {}", MAX_WAITING_DATA_REQUESTS + 3));
    let answers: Vec<Event> = events.try_iter().collect();
    assert_eq!(answers.len(), MAX_WAITING_DATA_REQUESTS);
    assert_eq!(answers.last(), Some(&Event::Changed(Ok(vec![256]))));
    server.tick();
    let refused: Vec<Event> = events.try_iter().collect();
    assert_eq!(refused.len(), 3);
    assert_eq!(refused[0], Event::Changed(Err(DataError::Busy)));
    server.say(ana, "add 1");
    assert_eq!(events.try_recv(), Ok(Event::Changed(Ok(vec![257]))));
}

#[test]
fn an_answer_that_comes_late_does_no_harm() {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    let (bank, events) = Bank::new();
    server.level_mut().install(bank).unwrap();
    let ana = server.join("Ana");
    server.say(ana, "top of a number without a list");
    server.leave(ana);
    assert_eq!(events.try_recv(), Ok(Event::Changed(Ok(vec![7]))));
    assert!(events.try_recv().is_err());
    server.tick();
    assert_eq!(events.try_recv(), Ok(Event::Top(Err(DataError::Invalid))));
    let level = server.level_mut();
    let mut out = Vec::new();
    level.answer_data_requests(vec![(999, Err(DataError::NotSaved))], &mut out);
    server.ticks(3);
    assert!(events.try_recv().is_err());
}

struct Elsewhere;

impl Module for Elsewhere {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.keep_data_in(|| Ok(Box::new(MemoryLedger::new())))
    }
}

struct Unready;

impl Module for Unready {
    type Player = ();

    fn prepare(_: &mut Setup) -> Result<(), SetupError> {
        Err("no password".into())
    }
}

#[test]
fn a_module_is_prepared_once_and_its_failure_says_its_name() {
    let mut setup = Modules::default().with(|| Elsewhere).prepare().unwrap();
    let mut ledger = setup.take_ledger().unwrap();
    let add = Change::new().add(&Owner::Server, &LIVES, 3);
    assert_eq!(change(ledger.as_mut(), add), Ok(vec![3]));
    let wanted = [(Owner::Server, LIVES.name().to_owned())];
    let stored = StoredValue {
        value: DataValue::Number(3),
        revision: 1,
    };
    assert_eq!(ledger.read(&wanted).unwrap(), [Ok(Some(stored))]);

    let failure = |modules: Modules| match modules.prepare() {
        Ok(_) => unreachable!("one module does not start"),
        Err(err) => err.to_string(),
    };
    let twice = failure(Modules::default().with(|| Elsewhere).with(|| Elsewhere));
    assert!(twice.contains("Elsewhere"), "{twice}");
    let unready = failure(Modules::default().with(|| Unready));
    assert!(unready.contains("Unready") && unready.contains("no password"));
}
