use std::sync::{Arc, Mutex};

use xo_player::{
    BUSY_TICKS, Control, EditError, JournalEntry, MAX_BLOCKS_PER_TICK, MAX_CHANGED_BLOCKS,
    MAX_SCHEDULED_BLOCKS, Module, Modules, UNLOAD_INTERVAL_TICKS, Zone,
};
use xo_protocol::GameMode;
use xo_testing::{GROUND, TestServer};
use xo_world::WorldError;

const PLACE: [i32; 3] = [3, GROUND + 1, 3];
const FAR: [i32; 3] = [4_000, GROUND + 1, 4_000];

type Job = Box<dyn FnOnce(&mut Control<'_, Watcher>) + Send>;

#[derive(Default)]
struct Notes {
    job: Option<Job>,
    settled: Vec<(String, u64, Vec<[i32; 3]>)>,
    due: Vec<(String, u64, [i32; 3])>,
}

#[derive(Clone, Default)]
struct Watcher {
    notes: Arc<Mutex<Notes>>,
    flips: usize,
}

impl Watcher {
    fn read<R>(&self, read: impl FnOnce(&mut Notes) -> R) -> R {
        match self.notes.lock() {
            Ok(mut notes) => read(&mut notes),
            Err(err) => unreachable!("{err}"),
        }
    }

    fn run<R: Send + 'static>(
        &self,
        server: &mut TestServer,
        job: impl FnOnce(&mut Control<'_, Self>) -> R + Send + 'static,
    ) -> R {
        let answer = Arc::new(Mutex::new(None));
        let shared = Arc::clone(&answer);
        self.read(|notes| {
            notes.job = Some(Box::new(move |level| {
                if let Ok(mut answer) = shared.lock() {
                    *answer = Some(job(level));
                }
            }));
        });
        server.tick();
        match answer.lock().map(|mut answer| answer.take()) {
            Ok(Some(answer)) => answer,
            _ => unreachable!("the job must run"),
        }
    }

    fn settled(&self) -> Vec<Vec<[i32; 3]>> {
        self.read(|notes| {
            let settled = notes.settled.drain(..);
            settled.map(|(_, _, changed)| changed).collect()
        })
    }

    fn due(&self) -> Vec<(u64, [i32; 3])> {
        self.read(|notes| {
            let due = notes.due.drain(..);
            due.map(|(_, tick, position)| (tick, position)).collect()
        })
    }
}

impl Module for Watcher {
    type Player = ();

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        if let Some(job) = self.read(|notes| notes.job.take()) {
            job(level);
        }
    }

    fn settled(&mut self, level: &mut Control<'_, Self>, changed: &[[i32; 3]]) {
        let note = (level.name().to_string(), level.now(), changed.to_vec());
        self.read(|notes| notes.settled.push(note));
        if self.flips > 0 {
            let (stone, air) = (level.block("stone"), level.world().air());
            let changes: Vec<_> = changed
                .iter()
                .map(|position| {
                    let is_air = level.world().block(*position) == Some(air);
                    (*position, stone.filter(|_| is_air).unwrap_or(air))
                })
                .collect();
            assert!(level.set_blocks(&changes).is_ok());
        }
    }

    fn due(&mut self, level: &mut Control<'_, Self>, position: [i32; 3]) {
        let note = (level.name().to_string(), level.now(), position);
        self.read(|notes| notes.due.push(note));
    }
}

fn server_with(watchers: &[&Watcher]) -> TestServer {
    let mut server = match TestServer::new(GameMode::Creative) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    for watcher in watchers {
        assert_eq!(server.level_mut().install((*watcher).clone()), Ok(()));
    }
    server.start();
    server.join("Ana");
    server.ticks(3);
    for watcher in watchers {
        watcher.settled();
    }
    server
}

fn named(server: &TestServer, name: &str) -> u32 {
    match server.level().block(name) {
        Some(block) => block,
        None => unreachable!("{name} must exist"),
    }
}

fn cube(count: usize) -> Vec<[i32; 3]> {
    let zone = Zone::between([-32, 100, -32], [31, 140, 31]);
    zone.blocks().take(count).collect()
}

#[test]
fn a_change_is_told_once_on_the_next_tick() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let [stone, dirt] = ["stone", "dirt"].map(|name| named(&server, name));
    watcher.run(&mut server, move |level| {
        for block in [stone, dirt, stone] {
            assert_eq!(level.set_block(PLACE, block), Ok(()));
        }
    });
    assert_eq!(watcher.settled(), Vec::<Vec<[i32; 3]>>::new());
    server.tick();
    assert_eq!(watcher.settled(), [vec![PLACE]]);
    server.ticks(3);
    assert_eq!(watcher.settled(), Vec::<Vec<[i32; 3]>>::new());
}

#[test]
fn what_players_break_settles_too() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let ana = server.join("Luis");
    server.ticks(3);
    watcher.settled();
    let broken = [1, GROUND, 1];
    server.break_block(ana, broken);
    server.ticks(2);
    assert_eq!(server.block_at(broken), Some("minecraft:air"));
    assert_eq!(watcher.settled(), [vec![broken]]);
}

#[test]
fn a_large_change_arrives_in_order_and_in_parts() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let stone = named(&server, "stone");
    let places = cube(MAX_BLOCKS_PER_TICK + 10);
    let changes: Vec<_> = places.iter().map(|place| (*place, stone)).collect();
    let changed = watcher.run(&mut server, move |level| level.set_blocks(&changes));
    assert_eq!(changed, Ok(4_106));
    server.ticks(3);
    let settled = watcher.settled();
    let sizes: Vec<usize> = settled.iter().map(Vec::len).collect();
    assert_eq!(sizes, [MAX_BLOCKS_PER_TICK, 10]);
    assert_eq!(settled.concat(), places);
}

#[test]
fn modules_that_answer_each_other_forever_stay_within_the_limit() {
    let watcher = Watcher {
        flips: 1,
        ..Watcher::default()
    };
    let mut server = server_with(&[&watcher]);
    let stone = named(&server, "stone");
    let changes: Vec<_> = cube(MAX_BLOCKS_PER_TICK * 2)
        .into_iter()
        .map(|place| (place, stone))
        .collect();
    let changed = watcher.run(&mut server, move |level| level.set_blocks(&changes));
    assert_eq!(changed, Ok(8_192));
    let busy = |server: &mut TestServer| {
        let journal = server.level_mut().take_journal();
        let busy = journal
            .iter()
            .filter(|entry| **entry == JournalEntry::BlocksBusy);
        busy.count()
    };
    let ticks = u32::try_from(BUSY_TICKS).unwrap_or_default();
    server.ticks(ticks - 1);
    assert_eq!(busy(&mut server), 0);
    server.ticks(10);
    assert_eq!(busy(&mut server), 1);
    let settled = watcher.settled();
    assert!(settled.iter().all(|part| part.len() == MAX_BLOCKS_PER_TICK));
}

#[test]
fn a_scheduled_block_is_due_once_and_only_for_its_module() {
    let (watcher, other) = (Watcher::default(), Watcher::default());
    let mut server = server_with(&[&watcher, &other]);
    let now = watcher.run(&mut server, |level| {
        assert!(level.schedule(PLACE, 5));
        assert!(level.schedule(PLACE, 9));
        assert!(level.schedule(PLACE, 3));
        assert!(level.schedule([4, 80, 4], 0));
        assert!(!level.schedule([0, 320, 0], 1));
        assert!(!level.schedule([0, -65, 0], 1));
        level.now()
    });
    server.ticks(20);
    assert_eq!(watcher.due(), [(now + 1, [4, 80, 4]), (now + 3, PLACE)]);
    assert_eq!(other.due(), []);
}

#[test]
fn the_world_waits_for_a_limited_number_of_blocks() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let places = cube(MAX_SCHEDULED_BLOCKS);
    let expected = places.clone();
    let now = watcher.run(&mut server, move |level| {
        assert!(places.iter().all(|place| level.schedule(*place, 2)));
        assert!(!level.schedule(PLACE, 2));
        assert!(level.schedule(places[0], 7));
        level.now()
    });
    server.ticks(2);
    let first = watcher.due();
    assert_eq!(first.len(), MAX_BLOCKS_PER_TICK);
    assert!(first.iter().all(|(tick, _)| *tick == now + 2));
    server.ticks(15);
    let places: Vec<_> = first
        .into_iter()
        .chain(watcher.due())
        .map(|due| due.1)
        .collect();
    assert!(places == expected);
    assert!(watcher.run(&mut server, |level| level.schedule(PLACE, 2)));
}

#[test]
fn a_block_that_is_not_loaded_waits_for_its_column() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    watcher.run(&mut server, |level| assert!(level.schedule(FAR, 2)));
    server.ticks(50);
    assert_eq!(watcher.due(), []);
    let zone = Zone::between(FAR, FAR);
    let kept = watcher.run(&mut server, move |level| level.keep_loaded(zone, |_, _| {}));
    assert_eq!(kept, Ok(()));
    server.ticks(3);
    assert_eq!(watcher.due().len(), 1);

    watcher.run(&mut server, move |level| {
        let interval = u32::try_from(UNLOAD_INTERVAL_TICKS).unwrap_or_default();
        assert!(level.schedule(FAR, interval * 2));
        level.release(zone);
    });
    server.ticks(450);
    assert!(server.level().world().block(FAR).is_none());
    assert_eq!(watcher.due(), []);
    let kept = watcher.run(&mut server, move |level| level.keep_loaded(zone, |_, _| {}));
    assert_eq!(kept, Ok(()));
    server.ticks(3);
    assert_eq!(watcher.due().len(), 1);
}

#[test]
fn blocks_that_never_load_give_way_to_the_others() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let far = cube(MAX_SCHEDULED_BLOCKS).into_iter();
    let far: Vec<_> = far.map(|[x, y, z]| [x + 4_000, y, z]).collect();
    watcher.run(&mut server, move |level| {
        assert!(far.iter().all(|place| level.schedule(*place, 1)));
        assert!(!level.schedule(PLACE, 1));
    });
    server.ticks(20);
    watcher.run(&mut server, |level| assert!(level.schedule(PLACE, 1)));
    server.tick();
    assert_eq!(watcher.due().len(), 1);
}

#[test]
fn a_copy_has_its_own_blocks_to_wait_for() {
    let shared = Watcher::default();
    let mut server = server_with(&[]);
    let installed = shared.clone();
    let modules = Modules::default().with(move || installed.clone());
    assert!(
        server
            .add_template("main", GameMode::Creative, modules)
            .is_ok()
    );
    server.start();
    let copy = shared.run(&mut server, |level| {
        assert!(level.schedule(PLACE, 10));
        level.open_copy("main")
    });
    assert!(copy.is_ok());
    server.ticks(20);
    let due = shared.read(|notes| std::mem::take(&mut notes.due));
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].0, "main");
}

#[test]
fn many_blocks_change_together_or_not_at_all() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let stone = named(&server, "stone");
    let ground = server
        .level()
        .world()
        .block([5, GROUND, 5])
        .unwrap_or_default();
    for (wrong, error) in [
        ((FAR, stone), WorldError::NotLoaded([250, 250]).into()),
        (
            ([0, 320, 0], stone),
            WorldError::OutOfBounds([0, 320, 0]).into(),
        ),
        ((PLACE, 1), EditError::UnknownBlock(1)),
    ] {
        let changes = [(PLACE, stone), wrong];
        let changed = watcher.run(&mut server, move |level| level.set_blocks(&changes));
        assert_eq!(changed, Err(error));
        assert_eq!(server.block_at(PLACE), Some("minecraft:air"));
    }
    let changes = [([5, GROUND, 5], ground), (PLACE, stone), (PLACE, stone)];
    let changed = watcher.run(&mut server, move |level| level.set_blocks(&changes));
    assert_eq!(changed, Ok(1));
    assert_eq!(server.block_at(PLACE), Some("minecraft:stone"));
    let changes = vec![(PLACE, stone); MAX_CHANGED_BLOCKS + 1];
    let changed = watcher.run(&mut server, move |level| level.set_blocks(&changes));
    assert_eq!(
        changed,
        Err(EditError::TooManyChanges(MAX_CHANGED_BLOCKS + 1))
    );
}
