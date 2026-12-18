use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, BlockState};

pub const REPLACEABLE_BLOCKS: [&str; 12] = [
    "minecraft:air",
    "minecraft:short_grass",
    "minecraft:tall_grass",
    "minecraft:fern",
    "minecraft:large_fern",
    "minecraft:deadbush",
    "minecraft:fire",
    "minecraft:soul_fire",
    "minecraft:vine",
    "minecraft:nether_sprouts",
    "minecraft:glow_lichen",
    "minecraft:resin_clump",
];

const LIGHT_BLOCK_PREFIX: &str = "minecraft:light_block_";
const SNOW_LAYER: &str = "minecraft:snow_layer";
const PILLAR_AXIS: &str = "pillar_axis";
const CARDINAL_DIRECTION: &str = "minecraft:cardinal_direction";
const STAIRS_DIRECTION: &str = "weirdo_direction";
const UPSIDE_DOWN: &str = "upside_down_bit";
const VERTICAL_HALF: &str = "minecraft:vertical_half";
const BLOCK_FACE: &str = "minecraft:block_face";
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Direction {
    North,
    South,
    West,
    East,
}

impl Direction {
    fn from_yaw(yaw: f32) -> Self {
        let yaw = (yaw % 360.0 + 540.0) % 360.0 - 180.0;
        if yaw > 45.0 && yaw <= 135.0 {
            Self::West
        } else if yaw > -45.0 && yaw <= 45.0 {
            Self::South
        } else if yaw > -135.0 && yaw <= -45.0 {
            Self::East
        } else {
            Self::North
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }

    fn index(self) -> i32 {
        match self {
            Self::North => 0,
            Self::South => 1,
            Self::West => 2,
            Self::East => 3,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::South => "south",
            Self::West => "west",
            Self::East => "east",
        }
    }
}

#[must_use]
pub fn is_replaceable(palette: &BlockPalette, block: u32) -> bool {
    palette.state(block).is_some_and(|state| {
        REPLACEABLE_BLOCKS.contains(&state.name.as_str())
            || state.name.starts_with(LIGHT_BLOCK_PREFIX)
            || (state.name == SNOW_LAYER && state.states.get("height").and_then(integer) == Some(0))
    })
}

#[must_use]
pub fn oriented_block(
    palette: &BlockPalette,
    block: u32,
    face: u8,
    clicked: [f32; 3],
    yaw: f32,
) -> u32 {
    let Some(state) = palette.state(block) else {
        return block;
    };
    let top = face == FACE_DOWN || (clicked[1] > 0.5 && face != FACE_UP);
    let direction = Direction::from_yaw(yaw);
    let mut states = state.states.clone();
    for (key, value) in &mut states {
        let replacement = match key.as_str() {
            PILLAR_AXIS => face_axis(face).map(text),
            CARDINAL_DIRECTION => Some(text(direction.opposite().name())),
            STAIRS_DIRECTION => Some(retyped(value, 3 - direction.index())),
            UPSIDE_DOWN if state.states.contains_key(STAIRS_DIRECTION) => {
                Some(retyped(value, i32::from(top)))
            }
            VERTICAL_HALF if is_half_slab(state) => Some(text(if top { "top" } else { "bottom" })),
            BLOCK_FACE => face_name(face).map(text),
            _ => None,
        };
        if let Some(replacement) = replacement {
            *value = replacement;
        }
    }
    palette.hash(&state.name, &states).unwrap_or(block)
}

#[must_use]
pub fn merged_slab(palette: &BlockPalette, existing: u32, placed: u32) -> Option<u32> {
    let existing = palette.state(existing)?;
    let placed = palette.state(placed)?;
    if existing.states.get(VERTICAL_HALF) == placed.states.get(VERTICAL_HALF) {
        return None;
    }
    stacked_slab(palette, existing, placed)
}

#[must_use]
pub fn completed_slab(palette: &BlockPalette, existing: u32, placed: u32) -> Option<u32> {
    stacked_slab(palette, palette.state(existing)?, palette.state(placed)?)
}

fn stacked_slab(palette: &BlockPalette, existing: &BlockState, placed: &BlockState) -> Option<u32> {
    if !is_half_slab(existing) || existing.name != placed.name {
        return None;
    }
    let name = double_slab_name(palette, &existing.name)?;
    palette
        .hash(&name, &existing.states)
        .or_else(|| palette.hash(&name, &bottom_half()))
}

fn is_half_slab(state: &BlockState) -> bool {
    state.name.ends_with("_slab")
        && !state.name.contains("double")
        && state.states.contains_key(VERTICAL_HALF)
}

fn double_slab_name(palette: &BlockPalette, name: &str) -> Option<String> {
    let stem = name.strip_suffix("_slab")?;
    let mut candidates = vec![format!("{stem}_double_slab")];
    if let Some(prefix) = name.strip_suffix("cut_copper_slab") {
        candidates.push(format!("{prefix}double_cut_copper_slab"));
    }
    candidates
        .into_iter()
        .find(|candidate| palette.default_state(candidate).is_some())
}

fn bottom_half() -> BTreeMap<String, NbtTag> {
    BTreeMap::from([(VERTICAL_HALF.to_owned(), text("bottom"))])
}

fn face_axis(face: u8) -> Option<&'static str> {
    match face {
        0 | 1 => Some("y"),
        2 | 3 => Some("z"),
        4 | 5 => Some("x"),
        _ => None,
    }
}

fn face_name(face: u8) -> Option<&'static str> {
    match face {
        0 => Some("down"),
        1 => Some("up"),
        2 => Some("north"),
        3 => Some("south"),
        4 => Some("west"),
        5 => Some("east"),
        _ => None,
    }
}

fn text(value: &str) -> NbtTag {
    NbtTag::String(value.to_owned())
}

fn retyped(original: &NbtTag, value: i32) -> NbtTag {
    match original {
        NbtTag::Byte(_) => NbtTag::Byte(i8::try_from(value).unwrap_or_default()),
        NbtTag::Short(_) => NbtTag::Short(i16::try_from(value).unwrap_or_default()),
        _ => NbtTag::Int(value),
    }
}

fn integer(tag: &NbtTag) -> Option<i32> {
    match tag {
        NbtTag::Byte(value) => Some(i32::from(*value)),
        NbtTag::Short(value) => Some(i32::from(*value)),
        NbtTag::Int(value) => Some(*value),
        _ => None,
    }
}
