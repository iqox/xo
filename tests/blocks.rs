use std::sync::{Arc, Mutex};

use xo_gameplay::{gravity, plants};
use xo_player::{
    BUSY_TICKS, Control, EditError, JournalEntry, MAX_BLOCKS_PER_TICK, MAX_CHANGED_BLOCKS,
    MAX_DUE_BLOCKS_PER_TICK, MAX_FALLING_BLOCKS, MAX_SCHEDULED_BLOCKS, Module, Modules,
    UNLOAD_INTERVAL_TICKS, Zone, ZoneRules, Zones,
};
use xo_protocol::{BlockChange, GameMode, GamePacket, METADATA_VARIANT, MetadataValue};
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
    assert_eq!(first.len(), MAX_DUE_BLOCKS_PER_TICK);
    assert!(first.iter().all(|(tick, _)| *tick == now + 2));
    server.ticks(31);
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
    server.ticks(40);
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

fn put(watcher: &Watcher, server: &mut TestServer, blocks: &[([i32; 3], &str)]) {
    let named = |(place, name): &([i32; 3], &str)| (*place, named(server, name));
    let changes: Vec<_> = blocks.iter().map(named).collect();
    let changed = watcher.run(server, move |level| level.set_blocks(&changes));
    assert!(changed.is_ok(), "{changed:?}");
}

fn drop(watcher: &Watcher, server: &mut TestServer, position: [i32; 3]) -> Option<u64> {
    watcher.run(server, move |level| level.drop_block(position))
}

fn turned(packets: &[GamePacket], id: u64) -> Vec<([i32; 3], u32, BlockChange)> {
    let turned = packets.iter().filter_map(|packet| match packet {
        GamePacket::UpdateBlockSynced(turned) if turned.actor == id => {
            Some((turned.update.position, turned.update.block, turned.change))
        }
        _ => None,
    });
    turned.collect()
}

fn told(packets: &[GamePacket], place: [i32; 3]) -> Vec<u32> {
    let told = packets.iter().filter_map(|packet| match packet {
        GamePacket::UpdateBlock(update) if update.position == place && update.layer == 0 => {
            Some(update.block)
        }
        _ => None,
    });
    told.collect()
}

#[test]
fn a_block_broken_as_it_lands_leaves_nothing_behind() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let ana = server.join("Eva");
    let air = named(&server, "air");
    put(&watcher, &mut server, &[(above_ground(4), "sand")]);
    server.ticks(2);
    let Some(id) = drop(&watcher, &mut server, above_ground(4)) else {
        unreachable!("the block must fall");
    };
    let mut ticks = 0;
    while server.block_at(above_ground(1)) == Some("minecraft:air") && ticks < 100 {
        server.tick();
        ticks += 1;
    }
    server.packets(ana);
    put(&watcher, &mut server, &[(above_ground(1), "air")]);
    server.ticks(2);
    let packets = server.packets(ana);
    assert_eq!(told(&packets, above_ground(1)), [air]);
    assert_eq!(turned(&packets, id), []);
    assert!(is_removed(&packets, id));
}

fn is_removed(packets: &[GamePacket], id: u64) -> bool {
    packets.iter().any(|packet| {
        matches!(packet, GamePacket::RemoveActor(actor) if actor.unique_id == id.cast_signed())
    })
}

fn above_ground(height: i32) -> [i32; 3] {
    [PLACE[0], GROUND + height, PLACE[2]]
}

fn items(server: &TestServer) -> Vec<(Option<&str>, u16)> {
    let items = server.level().dropped_items().iter();
    let names = items.map(|(_, item)| {
        let stack = item.stack();
        (server.level().item_name(stack), stack.count)
    });
    names.collect()
}

#[test]
fn a_dropped_block_falls_and_lands_where_everyone_sees_it() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let ana = server.join("Eva");
    let sand = named(&server, "sand");
    put(&watcher, &mut server, &[(above_ground(11), "sand")]);
    server.ticks(2);
    server.packets(ana);
    let Some(id) = drop(&watcher, &mut server, above_ground(11)) else {
        unreachable!("the block must fall");
    };
    assert_eq!(server.block_at(above_ground(11)), Some("minecraft:air"));
    let packets = server.packets(ana);
    let shown = packets.iter().find_map(|packet| match packet {
        GamePacket::AddActor(actor) if actor.runtime_id == id => Some(actor),
        _ => None,
    });
    let Some(shown) = shown else {
        unreachable!("the player must see it fall");
    };
    assert_eq!(shown.kind, "minecraft:falling_block");
    let variant = shown.metadata.0.get(&METADATA_VARIANT);
    assert_eq!(variant, Some(&MetadataValue::Int(sand.cast_signed())));
    let air = named(&server, "air");
    let started = [(above_ground(11), air, BlockChange::BecomesActor)];
    assert_eq!(turned(&packets, id), started);
    let mut ticks = 0;
    while server.block_at(above_ground(1)) == Some("minecraft:air") && ticks < 100 {
        server.tick();
        ticks += 1;
    }
    assert!((20..30).contains(&ticks), "{ticks}");
    assert_eq!(server.block_at(above_ground(1)), Some("minecraft:sand"));
    let packets = server.packets(ana);
    assert_eq!(turned(&packets, id), []);
    assert!(told(&packets, above_ground(1)).is_empty());
    server.ticks(3);
    let packets = server.packets(ana);
    let landed = [(above_ground(1), sand, BlockChange::BecomesBlock)];
    assert_eq!(turned(&packets, id), landed);
    assert!(told(&packets, above_ground(1)).is_empty());
    assert!(!is_removed(&packets, id));
    server.ticks(3);
    assert!(is_removed(&server.packets(ana), id));
    server.ticks(10);
    assert_eq!(told(&server.packets(ana), above_ground(1)), [sand]);
    assert!(watcher.settled().concat().contains(&above_ground(1)));
    assert!(items(&server).is_empty());
}

#[test]
fn a_block_that_falls_on_a_torch_becomes_an_item() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let blocks = [(above_ground(1), "torch"), (above_ground(5), "sand")];
    put(&watcher, &mut server, &blocks);
    assert!(drop(&watcher, &mut server, above_ground(5)).is_some());
    server.ticks(40);
    assert_eq!(server.block_at(above_ground(1)), Some("minecraft:torch"));
    assert_eq!(items(&server), [(Some("minecraft:sand"), 1)]);
}

#[test]
fn what_stood_on_a_dropped_block_comes_loose() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let blocks = [(above_ground(5), "sand"), (above_ground(6), "torch")];
    put(&watcher, &mut server, &blocks);
    assert!(drop(&watcher, &mut server, above_ground(5)).is_some());
    assert_eq!(server.block_at(above_ground(6)), Some("minecraft:air"));
    assert_eq!(items(&server), [(Some("minecraft:torch"), 1)]);
}

#[test]
fn a_falling_block_is_never_missing_from_what_is_saved() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    put(&watcher, &mut server, &[(above_ground(50), "gravel")]);
    assert!(drop(&watcher, &mut server, above_ground(50)).is_some());
    server.ticks(3);
    assert_eq!(server.block_at(above_ground(1)), Some("minecraft:air"));
    server.save();
    assert_eq!(server.block_at(above_ground(1)), Some("minecraft:gravel"));
    server.ticks(100);
    assert_eq!(server.block_at(above_ground(1)), Some("minecraft:gravel"));
    assert_eq!(server.block_at(above_ground(2)), Some("minecraft:air"));
}

#[test]
fn some_blocks_do_not_fall() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let blocks = [(above_ground(5), "chest"), (above_ground(9), "water")];
    put(&watcher, &mut server, &blocks);
    for place in [above_ground(5), above_ground(9), above_ground(7), FAR] {
        assert_eq!(drop(&watcher, &mut server, place), None);
    }
    assert_eq!(server.block_at(above_ground(5)), Some("minecraft:chest"));

    let sand = named(&server, "sand");
    let places = cube(MAX_FALLING_BLOCKS + 1);
    let changes: Vec<_> = places.iter().map(|place| (*place, sand)).collect();
    let falling = watcher.run(&mut server, move |level| {
        assert!(level.set_blocks(&changes).is_ok());
        let falling = places.iter().filter_map(|place| level.drop_block(*place));
        falling.count()
    });
    assert_eq!(falling, MAX_FALLING_BLOCKS);
}

#[test]
fn a_block_that_falls_out_of_the_world_is_gone() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let bottom = [PLACE[0], -64, PLACE[2]];
    put(&watcher, &mut server, &[(bottom, "sand")]);
    assert!(drop(&watcher, &mut server, bottom).is_some());
    server.ticks(40);
    assert_eq!(server.block_at(bottom), Some("minecraft:air"));
    assert!(items(&server).is_empty());
}

fn server_of(module: impl Module, watcher: &Watcher) -> TestServer {
    let mut server = server_with(&[watcher]);
    assert_eq!(server.level_mut().install(module), Ok(()));
    server.start();
    server
}

#[test]
fn sand_floats_until_a_module_gives_it_weight() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    put(&watcher, &mut server, &[(above_ground(5), "sand")]);
    server.ticks(20);
    assert_eq!(server.block_at(above_ground(5)), Some("minecraft:sand"));
}

#[test]
fn a_pillar_of_sand_comes_down_whole() {
    let watcher = Watcher::default();
    let mut server = server_of(gravity::module(), &watcher);
    let sand = (6..12).map(|height| (above_ground(height), "sand"));
    let blocks: Vec<_> = [(above_ground(5), "stone")]
        .into_iter()
        .chain(sand)
        .collect();
    put(&watcher, &mut server, &blocks);
    server.ticks(20);
    assert_eq!(server.block_at(above_ground(11)), Some("minecraft:sand"));
    put(&watcher, &mut server, &[(above_ground(5), "air")]);
    server.ticks(80);
    let pillar: Vec<_> = (1..12)
        .filter(|height| server.block_at(above_ground(*height)) == Some("minecraft:sand"))
        .collect();
    assert_eq!(pillar, [1, 2, 3, 4, 5, 6]);
    assert!(items(&server).is_empty());
}

#[test]
fn concrete_powder_hardens_where_it_meets_water() {
    let watcher = Watcher::default();
    let mut server = server_of(gravity::module(), &watcher);
    let water = (1..4).map(|height| (above_ground(height), "water"));
    let powder = (above_ground(9), "red_concrete_powder");
    let blocks: Vec<_> = water.chain([powder]).collect();
    put(&watcher, &mut server, &blocks);
    server.ticks(60);
    assert_eq!(
        server.block_at(above_ground(3)),
        Some("minecraft:red_concrete")
    );
    assert_eq!(server.block_at(above_ground(2)), Some("minecraft:water"));
    let [x, y, z] = above_ground(1);
    put(
        &watcher,
        &mut server,
        &[([x + 1, y, z], "blue_concrete_powder")],
    );
    server.ticks(5);
    assert_eq!(
        server.block_at([x + 1, y, z]),
        Some("minecraft:blue_concrete")
    );
}

fn field() -> Vec<[i32; 3]> {
    let zone = Zone::between([0, GROUND + 1, 0], [15, GROUND + 1, 15]);
    zone.blocks().collect()
}

#[test]
fn random_blocks_are_only_the_wanted_ones() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let picked = watcher.run(&mut server, |level| {
        let wheat = level.blocks_named(|name| name == "minecraft:wheat");
        level.random_blocks(255, &wheat)
    });
    assert_eq!(picked, []);
    let wheat = named(&server, "wheat");
    let changes: Vec<_> = field().into_iter().map(|place| (place, wheat)).collect();
    let picked = watcher.run(&mut server, move |level| {
        assert!(level.set_blocks(&changes).is_ok());
        let wheat = level.blocks_named(|name| name == "minecraft:wheat");
        (0..20)
            .flat_map(|_| level.random_blocks(255, &wheat))
            .collect::<Vec<_>>()
    });
    assert!(picked.len() > 100, "{}", picked.len());
    let field = field();
    assert!(
        picked
            .iter()
            .all(|(place, block)| *block == wheat && field.contains(place))
    );
    let everything = watcher.run(&mut server, |level| {
        let all = level.blocks_named(|_| true);
        level.random_blocks(255, &all).len()
    });
    assert_eq!(everything, MAX_BLOCKS_PER_TICK);
}

#[test]
fn random_blocks_follow_every_change_of_the_world() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let sets = ["wheat", "carrots"].map(|crop| {
        let is_crop = |name: &str| name.ends_with(crop);
        server.level().blocks_named(is_crop)
    });
    let mut found = |crop: &str| {
        let block = named(&server, crop);
        let changes: Vec<_> = field().into_iter().map(|place| (place, block)).collect();
        let sets = sets.clone();
        watcher.run(&mut server, move |level| {
            assert!(level.set_blocks(&changes).is_ok());
            sets.map(|set| {
                let mut picks = (0..20).flat_map(|_| level.random_blocks(255, &set));
                picks.next().map(|(_, picked)| picked == block)
            })
        })
    };
    assert_eq!(found("air"), [None, None]);
    assert_eq!(found("wheat"), [Some(true), None]);
    assert_eq!(found("carrots"), [None, Some(true)]);
    assert_eq!(found("air"), [None, None]);
}

#[test]
fn a_block_tells_and_changes_its_properties() {
    let watcher = Watcher::default();
    let server = server_with(&[&watcher]);
    let (level, wheat) = (server.level(), named(&server, "wheat"));
    let grown = level.with_block_property(wheat, "growth", 7);
    assert_eq!(level.block_property(wheat, "growth"), Some(0));
    assert_eq!(
        grown.and_then(|grown| level.block_property(grown, "growth")),
        Some(7)
    );
    assert_eq!(level.with_block_property(wheat, "growth", 8), None);
    assert_eq!(level.with_block_property(wheat, "age", 1), None);
    assert_eq!(level.block_property(1, "growth"), None);
    let torch = named(&server, "torch");
    assert_eq!(level.block_property(torch, "torch_facing_direction"), None);
}

#[test]
fn crops_ripen_and_reeds_stop_at_three() {
    let watcher = Watcher::default();
    let mut server = server_of(plants::module(), &watcher);
    let [wheat, reeds] = ["wheat", "reeds"].map(|name| named(&server, name));
    let farmland = named(&server, "farmland");
    let old = server.level().with_block_property(reeds, "age", 15);
    let ripe = server.level().with_block_property(wheat, "growth", 7);
    let (Some(old), Some(ripe)) = (old, ripe) else {
        unreachable!("the states must exist");
    };
    let crops = field().into_iter().flat_map(|[x, y, z]| {
        let crop = if x < 4 { ripe } else { wheat };
        [([x, y - 1, z], farmland), ([x, y, z], crop)]
    });
    let stalks = field().into_iter().flat_map(|[x, y, z]| {
        let height = if x < 8 { 1 } else { 3 };
        (0..height).map(move |level| ([x, y + 32 + level, z], old))
    });
    let changes: Vec<_> = crops.chain(stalks).collect();
    let changed = watcher.run(&mut server, move |level| level.set_blocks(&changes));
    assert!(changed.is_ok());
    server.ticks(2_000);
    let level = server.level();
    let growth = |[x, y, z]: [i32; 3]| {
        let block = level.world().block([x, y, z])?;
        level.block_property(block, "growth")
    };
    let grown: Vec<_> = field()
        .into_iter()
        .map(|place| (place[0], growth(place)))
        .collect();
    assert!(
        grown
            .iter()
            .all(|(x, growth)| *x >= 4 || *growth == Some(7))
    );
    assert!(grown.iter().any(|(x, growth)| *x >= 4 && *growth > Some(0)));
    let is_reeds = |place| server.block_at(place) == Some("minecraft:reeds");
    let second = |[x, y, z]: &[i32; 3]| *x < 8 && is_reeds([*x, y + 33, *z]);
    assert!(field().iter().filter(|place| second(place)).count() > 20);
    assert!(!field().iter().any(|[x, y, z]| is_reeds([*x, y + 35, *z])));
}

#[test]
fn second_layer_changes_drain_and_reject_errors() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let slab = named(&server, "oak_slab");
    let water = named(&server, "water");
    let air = server.level().world().air();
    put(&watcher, &mut server, &[(PLACE, "oak_slab")]);
    server.ticks(2);
    watcher.settled();

    assert_eq!(
        watcher.run(&mut server, move |level| level
            .set_second_layer(PLACE, water)),
        Ok(())
    );
    assert_eq!(server.level().world().block(PLACE), Some(slab));
    assert_eq!(server.level().world().second_layer(PLACE), Some(water));
    server.tick();
    assert_eq!(watcher.settled(), [vec![PLACE]]);

    assert_eq!(
        watcher.run(&mut server, move |level| level.set_second_layer(PLACE, air)),
        Ok(())
    );
    assert_eq!(server.level().world().block(PLACE), Some(slab));
    assert_eq!(server.level().world().second_layer(PLACE), Some(air));

    assert_eq!(
        watcher.run(&mut server, move |level| level.set_second_layer(FAR, water)),
        Err(WorldError::NotLoaded([250, 250]).into())
    );
    assert_eq!(
        watcher.run(&mut server, move |level| level.set_second_layer(PLACE, 1)),
        Err(EditError::UnknownBlock(1))
    );
}

#[test]
fn catalog_queries_and_block_drops_match_vanilla() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let [stone, slab, torch, wheat, air] = [
        named(&server, "stone"),
        named(&server, "oak_slab"),
        named(&server, "torch"),
        named(&server, "wheat"),
        server.level().world().air(),
    ];
    let level = server.level();
    assert!(level.is_full_block(stone));
    assert!(!level.is_full_block(slab));
    assert!(!level.is_full_block(torch));
    assert!(!level.is_full_block(air));
    assert!(level.has_collision(stone));
    assert!(level.has_collision(slab));
    assert!(!level.has_collision(torch));
    assert!(!level.has_collision(wheat));
    assert!(!level.has_collision(air));

    let torch_drops = watcher.run(&mut server, move |level| level.block_drops(torch));
    let torch_names: Vec<_> = torch_drops
        .iter()
        .filter_map(|stack| server.level().item_name(stack))
        .collect();
    assert_eq!(torch_names, ["minecraft:torch"]);

    let wheat_drops = watcher.run(&mut server, move |level| level.block_drops(wheat));
    let wheat_names: Vec<_> = wheat_drops
        .iter()
        .filter_map(|stack| server.level().item_name(stack))
        .collect();
    assert_eq!(wheat_names, ["minecraft:wheat_seeds"]);
}

#[test]
fn may_edit_and_player_checks_ask_protected_zones() {
    let watcher = Watcher::default();
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let protected = Zone::between([2, GROUND, 2], [4, GROUND + 5, 4]);
    let zones = Zones::default().with(protected, ZoneRules::protected());
    assert_eq!(server.level_mut().install(zones), Ok(()));
    assert_eq!(server.level_mut().install(watcher.clone()), Ok(()));
    server.start();
    let ana = server.join("Ana");
    server.ticks(3);
    let stone = named(&server, "stone");
    let inside = [3, GROUND + 1, 3];
    let outside = [6, GROUND + 1, 6];

    let results = watcher.run(&mut server, move |level| {
        let edit_in = level.may_edit(Zone::between(inside, inside));
        let edit_out = level.may_edit(Zone::between(outside, outside));
        let (place_in, break_in, place_out) = match level.player(ana) {
            Some(mut player) => (
                player.may_place(inside, stone),
                player.may_break([3, GROUND, 3]),
                player.may_place(outside, stone),
            ),
            None => (true, true, false),
        };
        (edit_in, edit_out, place_in, break_in, place_out)
    });
    assert_eq!(results, (false, true, false, false, true));
}

#[test]
fn only_the_items_beside_a_change_wake() {
    let watcher = Watcher::default();
    let mut server = server_with(&[&watcher]);
    let stone = named(&server, "stone");
    watcher.run(&mut server, move |level| {
        let floor = Zone::between([-10, 80, -2], [10, 80, 2]);
        assert!(level.fill(floor, stone).is_ok());
        for x in -9..=9 {
            let sword = level.item("diamond_sword", 1);
            assert!(sword.is_some_and(|sword| level.drop_item([x, 81, 0], sword)));
        }
    });
    server.ticks(100);
    let resting = |server: &TestServer| {
        let items = server.level().dropped_items().iter();
        let places = items.map(|(id, item)| (id, item.position(), item.is_resting()));
        places.collect::<Vec<_>>()
    };
    let before = resting(&server);
    assert_eq!(before.len(), 19);
    assert!(before.iter().all(|(_, _, is_resting)| *is_resting));
    for x in -10..=10 {
        watcher.run(&mut server, move |level| {
            let air = level.world().air();
            let row = Zone::between([x, 80, -2], [x, 80, 2]);
            assert!(level.fill(row, air).is_ok());
        });
        server.ticks(40);
        for (id, [at, height, _], is_resting) in resting(&server) {
            let falls = at + 0.125 < (x + 1) as f32;
            let stays = at - 0.125 > (x + 1) as f32;
            assert!(!falls || height < 80.0, "{id} floats at {at} after {x}");
            assert!(!stays || height > 80.0 && is_resting, "{id} left {at}");
        }
    }
}
