use std::process::Command;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use xo_gameplay::terrain;
use xo_player::Modules;
use xo_protocol::{BlockPalette, GameMode};
use xo_server::GeneratorPool;
use xo_storage::{Storage, StoredLand};
use xo_testing::{TestServer, catalog};
use xo_world::{BlockUpgrades, Column, Generator, MAX_Y, MIN_Y, World};

const SEEDS: [u64; 4] = [0, 1, 1234, u64::MAX];
const FOREST: u32 = 4;
const SEA_LEVEL: i32 = 62;
const STEEPEST_STEP: u32 = 12;
const SLOWEST_COLUMN: Duration = Duration::from_millis(250);

static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
    Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
});

static TERRAIN: LazyLock<Arc<dyn Generator>> = LazyLock::new(|| {
    let modules = Modules::default().with(terrain::module);
    let mut setup = modules.prepare().unwrap();
    let generators = setup.take_generators().create(&PALETTE).unwrap();
    generators.find("terrain").unwrap()
});

fn block(name: &str) -> u32 {
    PALETTE.default_state(name).unwrap()
}

fn is_ground(block: u32) -> bool {
    let name = PALETTE.state(block).map_or("", |state| &state.name);
    let above_ground = ["air", "water", "leaves", "log", "snow_layer"];
    !above_ground.iter().any(|part| name.ends_with(part))
}

fn height(column: &Column, x: i32, z: i32) -> i32 {
    (MIN_Y..=MAX_Y)
        .rev()
        .find(|y| is_ground(column.block([x, *y, z])))
        .unwrap()
}

#[tokio::test]
async fn any_order_and_any_thread_give_the_same_columns() {
    let positions: Vec<[i32; 2]> = (-3..3).flat_map(|x| (-3..3).map(move |z| [x, z])).collect();
    let pool = GeneratorPool::new(3, 64).unwrap();
    let (replies, mut columns) = tokio::sync::mpsc::channel(64);
    for position in positions.iter().rev() {
        assert!(pool.request(*position, 1234, Arc::clone(&TERRAIN), replies.clone()));
    }
    drop(replies);
    let mut count = 0;
    while let Some(([x, z], column)) = columns.recv().await {
        let alone = TERRAIN.column(1234, [x, z]);
        assert_eq!(column.unwrap().packet(x, z), alone.packet(x, z));
        count += 1;
    }
    assert_eq!(count, positions.len());
    let other = TERRAIN.column(1235, [0, 0]).packet(0, 0);
    assert_ne!(other, TERRAIN.column(1234, [0, 0]).packet(0, 0));
}

#[test]
fn the_ground_continues_across_the_borders_of_columns() {
    for seed in SEEDS {
        for [x, z] in [[0, 0], [-1, -1], [40, -25], [-300, 77]] {
            let here = TERRAIN.column(seed, [x, z]);
            let east = TERRAIN.column(seed, [x + 1, z]);
            let south = TERRAIN.column(seed, [x, z + 1]);
            for along in 0..16 {
                let step = height(&here, 15, along).abs_diff(height(&east, 0, along));
                assert!(step <= STEEPEST_STEP, "{seed} {x} {z}: {step}");
                let step = height(&here, along, 15).abs_diff(height(&south, along, 0));
                assert!(step <= STEEPEST_STEP, "{seed} {x} {z}: {step}");
            }
        }
    }
}

#[test]
fn a_tree_on_a_border_is_whole() {
    let logs = [block("minecraft:oak_log"), block("minecraft:spruce_log")];
    let leaves = [
        block("minecraft:oak_leaves"),
        block("minecraft:spruce_leaves"),
    ];
    let mut on_borders = 0;
    let is_forest = |x: &i32| {
        let column = TERRAIN.column(1234, [*x, 0]);
        [[0, 0], [15, 15]].map(|[x, z]| column.biome([x, 0, z])) == [FOREST; 2]
    };
    let forest = (0..400).step_by(4).find(is_forest).unwrap();
    for z in -4..4 {
        let mut here = TERRAIN.column(1234, [forest - 4, z]);
        for x in forest - 3..forest + 4 {
            let east = TERRAIN.column(1234, [x, z]);
            for along in 2..14 {
                let ground = height(&here, 15, along);
                if !logs.contains(&here.block([15, ground + 1, along])) {
                    continue;
                }
                let top = (ground + 1..)
                    .find(|y| !logs.contains(&here.block([15, *y, along])))
                    .unwrap();
                let beside = east.block([0, top - 1, along]);
                assert!(leaves.contains(&beside) || logs.contains(&beside) || is_ground(beside));
                on_borders += 1;
            }
            here = east;
        }
    }
    assert!(on_borders > 3, "{on_borders}");
}

#[test]
fn there_are_mountains_seas_and_many_biomes() {
    let mut biomes = std::collections::BTreeSet::new();
    let (mut lowest, mut highest) = (MAX_Y, MIN_Y);
    for x in (-150..150).step_by(20) {
        for z in (-150..150).step_by(20) {
            let column = TERRAIN.column(7, [x, z]);
            assert_eq!(column.block([0, MIN_Y, 0]), block("minecraft:bedrock"));
            let top = height(&column, 0, 0);
            lowest = lowest.min(top);
            highest = highest.max(top);
            biomes.insert(column.biome([0, 100, 0]));
            if top < SEA_LEVEL {
                assert_eq!(
                    column.block([0, SEA_LEVEL, 0]),
                    block("minecraft:water"),
                    "{x} {z}"
                );
            }
        }
    }
    println!("from {lowest} to {highest}, biomes {biomes:?}");
    assert!(lowest < 50 && highest > 130 && highest < 300);
    assert_eq!(Vec::from_iter(biomes), [0, 1, 2, 3, 4, 5, 12, 16]);
}

#[test]
fn players_appear_on_dry_and_solid_ground() {
    let known: Vec<String> = catalog()
        .unwrap()
        .biomes
        .iter()
        .map(|biome| biome.name.clone())
        .collect();
    assert!(known.iter().any(|name| name.ends_with("extreme_hills")));
    for seed in (0..200).chain(SEEDS) {
        let [x, y, z] = TERRAIN.spawn(seed);
        let column = TERRAIN.column(seed, [x >> 4, z >> 4]);
        assert!(
            is_ground(column.block([x, y - 1, z])),
            "{seed}: {x} {y} {z}"
        );
        assert!(y > SEA_LEVEL + 1, "{seed}");
        let feet = column.block([x, y, z]);
        assert!(feet == block("minecraft:air") || feet == block("minecraft:snow_layer"));
        for above in y + 1..=MAX_Y {
            assert_eq!(
                column.block([x, above, z]),
                block("minecraft:air"),
                "{seed}"
            );
        }
    }
}

#[test]
fn far_places_are_made_like_the_others() {
    for position in [[i32::MAX, i32::MIN], [i32::MIN, i32::MAX], [1 << 27, 0]] {
        let column = TERRAIN.column(5, position);
        assert_eq!(column.block([3, MIN_Y, 3]), block("minecraft:bedrock"));
    }
}

#[test]
fn a_column_takes_little_time() {
    let columns = 256;
    let started = Instant::now();
    for number in 0..columns {
        let column = TERRAIN.column(9, [number % 16 * 7, number / 16 * 7]);
        assert!(column.highest_block(0, 0).is_some());
    }
    let each = started.elapsed() / columns.unsigned_abs();
    println!("{each:?} for each column");
    assert!(each < SLOWEST_COLUMN, "{each:?}");
}

#[test]
fn a_player_joins_and_nothing_is_saved_until_it_changes() {
    let world = World::new(block("minecraft:air"), 1234, Arc::clone(&TERRAIN));
    let mut server = TestServer::with_world(GameMode::Creative, world).unwrap();
    let ana = server.join("Ana");
    server.ticks(20);
    assert!(server.player(ana).is_some());
    let world = server.level().world();
    let expected = TERRAIN.column(1234, [0, 0]).block([0, 0, 0]);
    assert_eq!(world.block([0, 0, 0]), Some(expected));
    assert!(world.unsaved_columns().is_empty());
}

fn first_words(name: &str, settings: &str, stored: Option<&str>) -> String {
    let folder = std::env::temp_dir().join(format!("xo-land-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("xo.toml"), settings).unwrap();
    if let Some(generator) = stored {
        let path = folder.join("world.redb");
        let blocks = Arc::clone(&PALETTE);
        let air = block("minecraft:air");
        let mut storage = Storage::open(&path, air, blocks, BlockUpgrades::default()).unwrap();
        let land = StoredLand {
            generator: generator.to_owned(),
            seed: 5,
            version: 1,
        };
        storage.keep_land(&land).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_xo"))
        .current_dir(&folder)
        .env("RUST_LOG", "info")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert!(!output.status.success());
    let said = [output.stdout, output.stderr].concat();
    String::from_utf8_lossy(&said).into_owned()
}

#[test]
fn a_generator_that_nobody_brings_stops_the_start() {
    let said = first_words(
        "unknown",
        "[server]\nxbox_auth = false\n[world]\ngenerator = \"mountans\"\n",
        None,
    );
    let reason =
        "cannot open world.redb: no module brings the generator \"mountans\", there are only: flat";
    assert!(said.contains(reason), "{said}");
}

#[test]
fn a_world_whose_generator_is_missing_does_not_open_as_flat() {
    let said = first_words(
        "missing",
        "[server]\nxbox_auth = false\n",
        Some("mountains"),
    );
    let reason = "no module brings the generator \"mountains\"";
    assert!(said.contains(reason), "{said}");
}

#[test]
fn the_land_of_a_seed_never_changes() {
    let mut print = 0xcbf2_9ce4_8422_2325_u64;
    for seed in SEEDS {
        for [x, z] in (0..64).map(|step| [step % 8 * 37 - 130, step / 8 * 41 - 150]) {
            for byte in TERRAIN.column(seed, [x, z]).packet(x, z).payload {
                print = (print ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    assert_eq!(print, 0xee51_fce2_e65d_e541, "{print:#x}");
}
