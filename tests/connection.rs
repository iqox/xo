use std::sync::LazyLock;

use xo_nbt::NbtTag;
use xo_player::connected_block;
use xo_protocol::SpawnCatalog;

const DOWN: u8 = 0;
const UP: u8 = 1;
const NORTH: u8 = 2;
const SOUTH: u8 = 3;
const WEST: u8 = 4;
const EAST: u8 = 5;
const SIDES: [(u8, &str); 4] = [
    (NORTH, "north"),
    (SOUTH, "south"),
    (WEST, "west"),
    (EAST, "east"),
];

fn vanilla() -> &'static SpawnCatalog {
    static CATALOG: LazyLock<SpawnCatalog> =
        LazyLock::new(|| xo_vanilla::load().unwrap_or_default());
    &CATALOG
}

fn variant(name: &str, changes: &[(&str, NbtTag)]) -> u32 {
    let name = format!("minecraft:{name}");
    let blocks = &vanilla().blocks;
    let mut states = blocks
        .default_state(&name)
        .and_then(|block| blocks.state(block))
        .map(|state| state.states.clone())
        .unwrap_or_default();
    for (key, value) in changes {
        assert!(states.contains_key(*key), "{name} has no {key}");
        states.insert((*key).to_owned(), value.clone());
    }
    let found = blocks.hash(&name, &states);
    assert!(found.is_some(), "{name} {changes:?} is not in the palette");
    found.unwrap_or_default()
}

fn block(name: &str) -> u32 {
    variant(name, &[])
}

fn text(value: &str) -> NbtTag {
    NbtTag::String(value.to_owned())
}

fn connect(block: u32, around: &[(u8, u32)]) -> u32 {
    let vanilla = vanilla();
    connected_block(&vanilla.blocks, &vanilla.collision, block, &|side| {
        let found = around.iter().find(|(place, _)| *place == side);
        Some(found.map_or(self::block("air"), |(_, block)| *block))
    })
}

fn state(block: u32, key: &str) -> Option<NbtTag> {
    vanilla().blocks.state(block)?.states.get(key).cloned()
}

fn joins(name: &str, side: (u8, &str), beside: u32) -> bool {
    let joined = connect(block(name), &[(side.0, beside)]);
    let sides = SIDES.map(|(_, name)| {
        state(joined, &format!("minecraft:connection_{name}")) == Some(NbtTag::Byte(1))
    });
    for (other, joined) in SIDES.iter().zip(sides) {
        assert!(other.0 == side.0 || !joined, "{name} joined {}", other.1);
    }
    SIDES
        .iter()
        .zip(sides)
        .any(|(other, joined)| other.0 == side.0 && joined)
}

fn gate(facing: &str) -> u32 {
    variant(
        "fence_gate",
        &[("minecraft:cardinal_direction", text(facing))],
    )
}

#[test]
fn fences_and_panes_join_their_kin_and_whole_faces() {
    for side in SIDES {
        for (name, kin, strangers) in [
            (
                "oak_fence",
                "oak_fence birch_fence stone glass oak_planks",
                "air nether_brick_fence oak_leaves pumpkin melon_block barrier glass_pane \
                 cobblestone_wall torch white_shulker_box oak_slab",
            ),
            (
                "nether_brick_fence",
                "nether_brick_fence stone",
                "oak_fence iron_bars",
            ),
            (
                "glass_pane",
                "glass_pane red_stained_glass_pane iron_bars cobblestone_wall stone",
                "air oak_fence oak_leaves fence_gate",
            ),
            (
                "iron_bars",
                "iron_bars copper_bars glass_pane cobblestone_wall glass",
                "oak_fence pumpkin",
            ),
        ] {
            for other in kin.split_whitespace() {
                assert!(joins(name, side, block(other)), "{name} {side:?} {other}");
            }
            for other in strangers.split_whitespace() {
                assert!(!joins(name, side, block(other)), "{name} {side:?} {other}");
            }
        }
        let is_east_west = matches!(side.0, EAST | WEST);
        for (facing, is_aligned) in [("north", is_east_west), ("east", !is_east_west)] {
            assert_eq!(joins("oak_fence", side, gate(facing)), is_aligned);
        }
    }
}

fn wall(around: &[(u8, u32)]) -> (String, bool) {
    let wall = connect(block("cobblestone_wall"), around);
    let heights = ["north", "south", "west", "east"].map(|side| {
        match state(wall, &format!("wall_connection_type_{side}")) {
            Some(NbtTag::String(height)) => height[..1].to_owned(),
            _ => "?".to_owned(),
        }
    });
    let has_post = state(wall, "wall_post_bit") == Some(NbtTag::Byte(1));
    (heights.concat(), has_post)
}

#[test]
fn walls_raise_their_sides_and_their_post() {
    let stone = block("stone");
    let line = [(NORTH, stone), (SOUTH, stone)];
    let with = |above: u32| [line[0], line[1], (UP, above)];
    let expect = |heights: &str, has_post| (heights.to_owned(), has_post);
    assert_eq!(wall(&[]), expect("nnnn", true));
    assert_eq!(wall(&[(EAST, stone)]), expect("nnns", true));
    assert_eq!(wall(&line), expect("ssnn", false));
    assert_eq!(wall(&[(NORTH, stone), (EAST, stone)]), expect("snns", true));
    assert_eq!(
        wall(&SIDES.map(|(side, _)| (side, stone))),
        expect("ssss", false)
    );
    assert_eq!(wall(&with(stone)), expect("ttnn", false));
    assert_eq!(wall(&with(block("torch"))), expect("ssnn", true));
    assert_eq!(wall(&with(block("short_grass"))), expect("ssnn", false));
    let post = variant("cobblestone_wall", &[("wall_post_bit", NbtTag::Byte(1))]);
    assert!(wall(&with(post)).1);
    let straight = connect(block("cobblestone_wall"), &line);
    assert_eq!(wall(&with(straight)), expect("ttnn", false));
    for kin in ["brick_wall", "glass_pane", "iron_bars"] {
        assert_eq!(wall(&[(WEST, block(kin))]), expect("nnsn", true));
    }
    assert_eq!(wall(&[(WEST, block("oak_fence"))]), expect("nnnn", true));
}

#[test]
fn stairs_turn_at_the_corner() {
    let stairs = |name: &str, direction: i32, flipped: i8| {
        variant(
            name,
            &[
                ("weirdo_direction", NbtTag::Int(direction)),
                ("upside_down_bit", NbtTag::Byte(flipped)),
                ("minecraft:corner", text("none")),
            ],
        )
    };
    let [east, west, south, north] =
        [0, 1, 2, 3].map(|direction| stairs("oak_stairs", direction, 0));
    let corner = |around: &[(u8, u32)]| state(connect(north, around), "minecraft:corner");
    for (around, shape) in [
        (vec![], "none"),
        (vec![(NORTH, west)], "outer_left"),
        (vec![(NORTH, east)], "outer_right"),
        (vec![(SOUTH, west)], "inner_left"),
        (vec![(SOUTH, east)], "inner_right"),
        (vec![(NORTH, south)], "none"),
        (vec![(NORTH, stairs("oak_stairs", 1, 1))], "none"),
        (vec![(NORTH, stairs("stone_stairs", 1, 0))], "outer_left"),
        (vec![(NORTH, west), (EAST, north)], "none"),
        (vec![(NORTH, west), (WEST, north)], "outer_left"),
        (vec![(SOUTH, west), (WEST, north)], "none"),
    ] {
        assert_eq!(corner(&around), Some(text(shape)), "{around:?}");
    }
}

#[test]
fn gates_sink_between_walls() {
    let wall = block("cobblestone_wall");
    let sinks = |side| state(connect(gate("north"), &[(side, wall)]), "in_wall_bit");
    assert_eq!(sinks(EAST), Some(NbtTag::Byte(1)));
    assert_eq!(sinks(WEST), Some(NbtTag::Byte(1)));
    assert_eq!(sinks(NORTH), Some(NbtTag::Byte(0)));
}

#[test]
fn sides_that_are_not_loaded_stay_as_they_were() {
    let vanilla = vanilla();
    let connect = |block, side: u8, beside| {
        connected_block(&vanilla.blocks, &vanilla.collision, block, &|face| {
            (face != side).then_some(beside)
        })
    };
    let joined = variant(
        "oak_fence",
        &[("minecraft:connection_east", NbtTag::Byte(1))],
    );
    assert_eq!(connect(joined, EAST, block("air")), joined);
    assert_ne!(connect(joined, WEST, block("air")), joined);
    let tall = variant(
        "cobblestone_wall",
        &[
            ("wall_connection_type_east", text("tall")),
            ("wall_post_bit", NbtTag::Byte(1)),
        ],
    );
    assert_eq!(connect(tall, EAST, block("air")), tall);
}

#[test]
fn other_blocks_are_left_alone() {
    let stone = block("stone");
    let around: Vec<_> = (DOWN..=EAST).map(|side| (side, stone)).collect();
    for name in ["stone", "trip_wire", "chorus_plant", "fire", "wooden_door"] {
        assert_eq!(connect(block(name), &around), block(name), "{name}");
    }
    assert_eq!(connect(0xdead_beef, &around), 0xdead_beef);
}
