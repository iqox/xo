use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use xo_player::{ChatLine, Control, Module, Modules, PlayerId, Setup, SetupError};
use xo_protocol::{BlockPalette, GameMode, PLAINS_BIOME};
use xo_server::{GeneratorPool, MAX_GENERATOR_THREADS, MAX_PENDING_GENERATIONS};
use xo_storage::{Storage, StoredLand};
use xo_testing::{GROUND, SPAWN, TestServer, catalog};
use xo_world::{
    BlockUpgrades, Column, FlatGenerator, Generator, MAX_Y, MIN_Y, UnsavedColumn, World,
};

static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
    Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
});

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("xo-gen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn open(&self, air: u32) -> Storage {
        Storage::open(
            &self.0.join("world.redb"),
            air,
            Arc::clone(&PALETTE),
            BlockUpgrades::default(),
        )
        .unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct SeededGenerator {
    air: u32,
    stone: u32,
    dirt: u32,
}

impl SeededGenerator {
    fn hash(seed: u64, x: i32, z: i32) -> u64 {
        let mut value = seed ^ (u64::from(x.cast_unsigned()) << 32) ^ u64::from(z.cast_unsigned());
        value = value.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        value ^= value >> 30;
        value = value.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value ^ (value >> 27)
    }
}

impl Generator for SeededGenerator {
    fn column(&self, seed: u64, [cx, cz]: [i32; 2]) -> Column {
        let mut column = Column::empty(self.air);
        let value = Self::hash(seed, cx, cz);
        let biome = 1 + u32::try_from(value % 5).unwrap();
        let top = GROUND + i32::try_from(value % 4).unwrap();
        for local_x in 0..16 {
            for local_z in 0..16 {
                for y in MIN_Y..=top {
                    let block = if y == top { self.dirt } else { self.stone };
                    column.set([local_x, y, local_z], block);
                }
                for y in (MIN_Y..=MAX_Y).step_by(16) {
                    let picked = if local_x < 8 { biome } else { biome + 1 };
                    for dy in 0..16 {
                        column.set_biome([local_x, y + dy, local_z], picked);
                    }
                }
            }
        }
        column
    }
}

struct FloorGenerator {
    air: u32,
    stone: u32,
    dirt: u32,
    panic_at: Option<[i32; 2]>,
}

impl Generator for FloorGenerator {
    fn column(&self, seed: u64, position: [i32; 2]) -> Column {
        if self.panic_at == Some(position) {
            panic!("boom");
        }
        let mut column = Column::empty(self.air);
        let hash = SeededGenerator::hash(seed, position[0], position[1]);
        let block = if hash.is_multiple_of(2) {
            self.stone
        } else {
            self.dirt
        };
        let biome = 2 + u32::try_from(hash % 7).unwrap();
        for local_x in 0..16 {
            for local_z in 0..16 {
                column.set([local_x, GROUND, local_z], block);
                for y in MIN_Y..=MAX_Y {
                    column.set_biome([local_x, y, local_z], biome);
                }
            }
        }
        column
    }
}

struct GatedGenerator {
    air: u32,
    gate: Arc<AtomicBool>,
}

impl Generator for GatedGenerator {
    fn column(&self, _seed: u64, position: [i32; 2]) -> Column {
        while !self.gate.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut column = Column::empty(self.air);
        let biome = 1 + (position[0].unsigned_abs() % 8);
        for y in MIN_Y..=MAX_Y {
            column.set_biome([0, y, 0], biome);
        }
        column
    }
}

#[derive(Default)]
struct CopyHost;

impl Module for CopyHost {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        if line.message == "copy"
            && let Ok(copy) = level.open_copy("main")
            && let Some(mut player) = level.player(id)
        {
            assert!(player.send_to(&copy));
        }
    }
}

fn block(name: &str) -> u32 {
    PALETTE.default_state(name).unwrap()
}

#[test]
fn flat_world_stays_byte_for_byte_identical() {
    let air = block("minecraft:air");
    let stone = block("minecraft:stone");
    let mut flat = World::flat(air, &[stone]);
    let mut from_generator = World::new(air, 0, Arc::new(FlatGenerator::new(air, &[stone])));
    for position in [[0, 0], [3, -5], [-1, 2]] {
        let a = flat.generate(position);
        let b = from_generator.generate(position);
        assert_eq!(
            a.packet(position[0], position[1]),
            b.packet(position[0], position[1])
        );
        assert_eq!(
            a.to_disk(position, &PALETTE).unwrap(),
            b.to_disk(position, &PALETTE).unwrap()
        );
        flat.load(position, a);
        from_generator.load(position, b);
    }
    let chunk = flat.packet([0, 0]).unwrap();
    let mut expected_biomes = vec![1_u8, 2];
    expected_biomes.extend([0xff; 23]);
    expected_biomes.push(0);
    assert!(chunk.payload.ends_with(&expected_biomes));
}

#[tokio::test]
async fn same_seed_in_another_order_gives_equal_bytes() {
    let generator: Arc<dyn Generator> = Arc::new(SeededGenerator {
        air: block("minecraft:air"),
        stone: block("minecraft:stone"),
        dirt: block("minecraft:dirt"),
    });
    let positions = [[0, 0], [1, 0], [-2, 3], [5, -4]];
    let mut forward = World::new(block("minecraft:air"), 42, Arc::clone(&generator));
    let mut reverse = World::new(block("minecraft:air"), 42, Arc::clone(&generator));
    let other_seed = World::new(block("minecraft:air"), 99, Arc::clone(&generator));

    for position in positions {
        forward.load(position, forward.generate(position));
    }
    for position in positions.into_iter().rev() {
        reverse.load(position, reverse.generate(position));
    }
    for position in positions {
        let a = forward.packet(position).unwrap();
        let b = reverse.packet(position).unwrap();
        assert_eq!(a.payload, b.payload);
        let c = other_seed
            .generate(position)
            .packet(position[0], position[1]);
        assert_ne!(a.payload, c.payload);
    }

    let pool = GeneratorPool::new(2, 16).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    for position in positions.into_iter().rev() {
        assert!(pool.request(position, 42, Arc::clone(&generator), tx.clone()));
    }
    drop(tx);
    let mut received = BTreeSet::new();
    while let Some((position, column)) = rx.recv().await {
        let column = column.unwrap();
        assert_eq!(
            column.packet(position[0], position[1]).payload,
            forward.packet(position).unwrap().payload
        );
        assert!(received.insert(position));
    }
    assert_eq!(received, BTreeSet::from(positions));
}

#[test]
fn biomes_survive_the_disk_and_generated_columns_wait_for_edits() {
    let air = block("minecraft:air");
    let stone = block("minecraft:stone");
    let folder = Folder::new("biomes");
    let position = [3, -2];

    let mut column = Column::empty(air);
    column.set([0, MIN_Y, 0], stone);
    for local_x in 0..16 {
        for local_z in 0..16 {
            for y in MIN_Y..MIN_Y + 16 {
                column.set_biome([local_x, y, local_z], 2);
            }
            for y in 64..80 {
                let biome = if local_x < 8 { 4 } else { 12 };
                column.set_biome([local_x, y, local_z], biome);
            }
            for y in 80..96 {
                column.set_biome([local_x, y, local_z], 17);
            }
        }
    }
    let expected_packet = column.packet(position[0], position[1]);

    let mut storage = folder.open(air);
    let report = storage
        .save(
            &[UnsavedColumn {
                position,
                revision: 1,
                column: column.clone(),
            }],
            &[],
            0,
            None,
        )
        .unwrap();
    assert_eq!(report.saved.len(), 1);
    drop(storage);

    let mut storage = folder.open(air);
    let mut loaded = storage.load(position).unwrap().unwrap();
    assert_eq!(loaded.biome([0, MIN_Y, 0]), 2);
    assert_eq!(loaded.biome([3, 64, 5]), 4);
    assert_eq!(loaded.biome([12, 64, 5]), 12);
    assert_eq!(loaded.biome([12, 80, 5]), 17);
    assert_eq!(loaded.biome([12, 200, 5]), PLAINS_BIOME.cast_unsigned());
    assert_eq!(loaded.packet(position[0], position[1]), expected_packet);
    assert!(!loaded.set_biome([3, 64, 5], u32::MAX));
    assert_eq!(loaded.biome([3, 64, 5]), 4);
    assert!(loaded.set_biome([3, 64, 5], 9));
    storage
        .save(
            &[UnsavedColumn {
                position,
                revision: 2,
                column: loaded,
            }],
            &[],
            0,
            None,
        )
        .unwrap();
    drop(storage);
    let mut storage = folder.open(air);
    let reloaded = storage.load(position).unwrap().unwrap();
    assert_eq!(reloaded.biome([3, 64, 5]), 9);
    assert_eq!(reloaded.biome([12, 64, 5]), 12);

    let generator: Arc<dyn Generator> = Arc::new(SeededGenerator {
        air,
        stone,
        dirt: block("minecraft:dirt"),
    });
    let mut world = World::new(air, 123, generator);
    world.load([0, 0], world.generate([0, 0]));
    assert!(world.unsaved_columns().is_empty());
    let current = world.biome([0, 64, 0]).unwrap();
    assert_eq!(world.set_biome([0, 64, 0], current), Ok(()));
    assert!(world.unsaved_columns().is_empty());
    assert_eq!(world.set_biome([0, 64, 0], current + 20), Ok(()));
    assert_eq!(world.unsaved_columns().len(), 1);
}

#[tokio::test]
async fn panic_in_generator_closes_nothing_and_leaves_column_unloaded() {
    let air = block("minecraft:air");
    let stone = block("minecraft:stone");
    let dirt = block("minecraft:dirt");
    let generator: Arc<dyn Generator> = Arc::new(FloorGenerator {
        air,
        stone,
        dirt,
        panic_at: Some([5, 0]),
    });

    let pool = GeneratorPool::new(2, 16).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    for position in [[0, 0], [5, 0], [2, 0]] {
        assert!(pool.request(position, 7, Arc::clone(&generator), tx.clone()));
    }
    let mut replies = Vec::new();
    for _ in 0..3 {
        replies.push(rx.recv().await.unwrap());
    }
    assert!(
        replies
            .iter()
            .any(|(pos, col)| *pos == [5, 0] && col.is_none())
    );
    assert!(
        replies
            .iter()
            .any(|(pos, col)| *pos == [0, 0] && col.is_some())
    );
    assert!(
        replies
            .iter()
            .any(|(pos, col)| *pos == [2, 0] && col.is_some())
    );
    assert!(pool.request([3, 0], 7, Arc::clone(&generator), tx));
    let (pos, col) = rx.recv().await.unwrap();
    assert_eq!(pos, [3, 0]);
    assert!(col.is_some());

    let world = World::new(air, 7, generator);
    let mut server = TestServer::with_world(GameMode::Creative, world).unwrap();
    let ana = server.join("Ana");
    server.ticks(10);
    assert!(server.level().world().is_loaded([0, 0]));
    for step in 1..=12_u8 {
        server.walk_to(ana, [0.5 + 3.0 * f32::from(step), SPAWN[1], 0.5]);
        server.tick();
    }
    server.ticks(10);
    assert!(server.player(ana).is_some());
    assert!(server.kicked(ana).is_none());
    assert!(!server.level().world().is_loaded([5, 0]));
    assert!(server.level().world().is_loaded([4, 1]));
    assert!(server.level().world().is_loaded([6, 0]));
    assert!(server.level_mut().take_column_requests().is_empty());
}

struct OpenGate(Arc<AtomicBool>);

impl Drop for OpenGate {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[tokio::test]
async fn many_pending_columns() {
    assert!(GeneratorPool::new(0, 1).is_err());
    assert!(GeneratorPool::new(MAX_GENERATOR_THREADS + 1, 1).is_err());
    assert!(GeneratorPool::new(1, 0).is_err());
    assert!(GeneratorPool::new(1, MAX_PENDING_GENERATIONS + 1).is_err());

    let gate = Arc::new(AtomicBool::new(false));
    let generator: Arc<dyn Generator> = Arc::new(GatedGenerator {
        air: block("minecraft:air"),
        gate: Arc::clone(&gate),
    });
    let pool = GeneratorPool::new(4, 512).unwrap();
    let _open = OpenGate(Arc::clone(&gate));
    let (tx, mut rx) = tokio::sync::mpsc::channel(600);
    for x in 0..512 {
        assert!(pool.request([x, 0], 7, Arc::clone(&generator), tx.clone()));
    }
    let mut accepted = 512;
    while pool.request([accepted, 0], 7, Arc::clone(&generator), tx.clone()) {
        accepted += 1;
        assert!(accepted < 530);
    }
    gate.store(true, Ordering::Release);
    drop(tx);
    let mut count = 0;
    while let Some((_, column)) = rx.recv().await {
        assert!(column.is_some());
        count += 1;
    }
    assert_eq!(count, usize::try_from(accepted).unwrap());
}

#[test]
fn world_copy_keeps_generator_seed_and_saved_edits() {
    let catalog = catalog().unwrap();
    let air = catalog.blocks.default_state("minecraft:air").unwrap();
    let stone = catalog.blocks.default_state("minecraft:stone").unwrap();
    let dirt = catalog.blocks.default_state("minecraft:dirt").unwrap();
    let generator: Arc<dyn Generator> = Arc::new(FloorGenerator {
        air,
        stone,
        dirt,
        panic_at: None,
    });
    let expected_distant = generator.column(777, [1, 0]);
    let world = World::new(air, 777, generator);
    let mut server = TestServer::with_world(GameMode::Creative, world).unwrap();
    let modules = Modules::default().with(CopyHost::default);
    server
        .add_template("main", GameMode::Creative, modules)
        .unwrap();

    let ana = server.join("Ana");
    server.ticks(10);
    assert!(server.level().world().unsaved_columns().is_empty());

    server.break_block(ana, [2, GROUND, 2]);
    assert_eq!(server.level().world().block([2, GROUND, 2]), Some(air));

    server.say(ana, "copy");
    server.ticks(20);
    assert_eq!(server.whereabouts(ana), Some("main#1"));

    let copy = server.world("main#1").unwrap();
    assert_eq!(copy.world().block([2, GROUND, 2]), Some(air));
    assert_eq!(
        copy.world().block([17, GROUND, 2]),
        Some(expected_distant.block([1, GROUND, 2]))
    );
    assert_eq!(
        copy.world().biome([17, GROUND, 2]),
        Some(expected_distant.biome([1, GROUND, 2]))
    );

    for step in 1..=6_u8 {
        server.walk_to(ana, [0.5 + 3.0 * f32::from(step), SPAWN[1], 2.5]);
        server.tick();
    }
    server.break_block(ana, [17, GROUND, 2]);
    assert_eq!(
        server
            .world("main#1")
            .unwrap()
            .world()
            .block([17, GROUND, 2]),
        Some(air)
    );
    assert_eq!(
        server.level().world().block([17, GROUND, 2]),
        Some(expected_distant.block([1, GROUND, 2]))
    );
}

struct Bringer<const CASE: u8>;

fn floor(setup: &mut Setup, name: &'static str, ground: &'static str) -> Result<(), SetupError> {
    setup.generator(name, move |blocks| {
        Ok(FloorGenerator {
            air: blocks.air(),
            stone: blocks.block(ground)?,
            dirt: blocks.block("minecraft:dirt")?,
            panic_at: None,
        })
    })
}

impl<const CASE: u8> Module for Bringer<CASE> {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        match CASE {
            0 => floor(setup, "floor", "stone"),
            1 => floor(setup, "flat", "stone"),
            2 => floor(setup, "", "stone"),
            3 => floor(setup, "My Land", "stone"),
            _ => floor(setup, "broken", "no_such_block"),
        }
    }
}

#[test]
fn modules_bring_generators_by_name() {
    let mut setup = Modules::default().with(|| Bringer::<0>).prepare().unwrap();
    let generators = setup.take_generators().create(&PALETTE).unwrap();
    let found = generators.find("floor").unwrap();
    assert_ne!(
        found.column(1, [0, 0]).block([0, GROUND, 0]),
        block("minecraft:air")
    );
    let unknown = generators.find("flor").err().unwrap().to_string();
    assert_eq!(
        unknown,
        "no module brings the generator \"flor\", there are only: flat, floor"
    );
}

#[test]
fn repeated_and_wrong_names_stop_the_start() {
    let refused = |modules: Modules| modules.prepare().err().unwrap().to_string();
    let twice = Modules::default()
        .with(|| Bringer::<0>)
        .with(|| Bringer::<0>);
    assert!(refused(twice).contains("there is already a generator named \"floor\""));
    let flat = refused(Modules::default().with(|| Bringer::<1>));
    assert!(flat.contains("there is already a generator named \"flat\""));
    for wrong in [
        Modules::default().with(|| Bringer::<2>),
        Modules::default().with(|| Bringer::<3>),
    ] {
        assert!(refused(wrong).contains("is not a generator name"));
    }
}

#[test]
fn a_generator_that_needs_an_unknown_block_stops_the_start() {
    let modules = Modules::default().with(|| Bringer::<4>);
    let mut setup = modules.prepare().unwrap();
    let refused = setup.take_generators().create(&PALETTE).err().unwrap();
    assert_eq!(
        refused.to_string(),
        "the generator \"broken\" did not start: the block no_such_block does not exist"
    );
}

#[test]
fn a_world_remembers_its_land() {
    let folder = Folder::new("land");
    let air = block("minecraft:air");
    let mut storage = folder.open(air);
    assert_eq!(storage.land().unwrap(), None);
    let mut land = StoredLand {
        generator: "floor".to_owned(),
        seed: u64::MAX - 4,
        version: 3,
    };
    storage.keep_land(&land).unwrap();
    land.version = 4;
    storage.keep_land(&land).unwrap();
    drop(storage);
    assert_eq!(folder.open(air).land().unwrap(), Some(land));
}

#[test]
fn painted_biomes_fill_the_height_of_the_column() {
    let mut column = Column::empty(block("minecraft:air"));
    assert!(column.paint_biomes(|[x, z]| if x < 4 && z > 8 { 3 } else { 12 }));
    for y in [MIN_Y, 0, 77, MAX_Y] {
        assert_eq!(column.biome([3, y, 9]), 3);
        assert_eq!(column.biome([4, y, 9]), 12);
        assert_eq!(column.biome([3, y, 8]), 12);
    }
    assert!(!column.paint_biomes(|_| u32::MAX));
    assert_eq!(column.biome([3, 0, 9]), 3);
}
