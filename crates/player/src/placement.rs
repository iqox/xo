use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, BlockState, CollisionBox, CollisionShapes, PLAYER_EYE_HEIGHT};
use xo_world::World;

use crate::session::neighbour;

pub const REPLACEABLE_BLOCKS: [&str; 17] = [
    "minecraft:air",
    "minecraft:water",
    "minecraft:flowing_water",
    "minecraft:lava",
    "minecraft:flowing_lava",
    "minecraft:seagrass",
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
const SNOW_HEIGHT: &str = "height";
const PILLAR_AXIS: &str = "pillar_axis";
pub(crate) const CARDINAL_DIRECTION: &str = "minecraft:cardinal_direction";
const STAIRS_DIRECTION: &str = "weirdo_direction";
const UPSIDE_DOWN: &str = "upside_down_bit";
const VERTICAL_HALF: &str = "minecraft:vertical_half";
const BLOCK_FACE: &str = "minecraft:block_face";
const FACING: &str = "facing_direction";
const NAMED_FACING: &str = "minecraft:facing_direction";
const DIRECTION: &str = "direction";
const LEVER_DIRECTION: &str = "lever_direction";
const RAIL_DIRECTION: &str = "rail_direction";
const ATTACHMENT: &str = "attachment";
const PERSISTENT: &str = "persistent_bit";
const DOOR_HINGE: &str = "door_hinge_bit";
pub(crate) const UPPER_HALF: &str = "upper_block_bit";
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;
const NEAR_DISTANCE: f32 = 1.5;
const STANDING_MARGIN: f32 = 1e-3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placing {
    pub face: u8,
    pub clicked: [f32; 3],
    pub feet: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub sneaking: bool,
    pub target: [i32; 3],
}

impl Placing {
    fn direction(&self) -> Direction {
        Direction::from_yaw(self.yaw)
    }

    fn is_upper(&self) -> bool {
        self.face == FACE_DOWN || (self.clicked[1] > 0.5 && self.face != FACE_UP)
    }

    fn wall_side(&self) -> Option<Direction> {
        Direction::from_face(self.face)
    }

    #[allow(clippy::cast_precision_loss)]
    fn face_to_player(&self) -> u8 {
        let [x, y, z] = self.target.map(|axis| axis as f32);
        let [feet_x, feet_y, feet_z] = self.feet;
        let is_near =
            (feet_x - x - 0.5).abs() < NEAR_DISTANCE && (feet_z - z - 0.5).abs() < NEAR_DISTANCE;
        if is_near && feet_y - y > STANDING_MARGIN {
            FACE_UP
        } else if is_near && feet_y + PLAYER_EYE_HEIGHT < y {
            FACE_DOWN
        } else {
            self.direction().opposite().face()
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Direction {
    North,
    South,
    West,
    East,
}

impl Direction {
    pub(crate) fn from_yaw(yaw: f32) -> Self {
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

    pub(crate) fn from_face(face: u8) -> Option<Self> {
        match face {
            2 => Some(Self::North),
            3 => Some(Self::South),
            4 => Some(Self::West),
            5 => Some(Self::East),
            _ => None,
        }
    }

    pub(crate) fn face(self) -> u8 {
        match self {
            Self::North => 2,
            Self::South => 3,
            Self::West => 4,
            Self::East => 5,
        }
    }

    pub(crate) fn clockwise(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
        }
    }

    pub(crate) fn quarter(self) -> i32 {
        match self {
            Self::South => 0,
            Self::West => 1,
            Self::North => 2,
            Self::East => 3,
        }
    }

    pub(crate) fn from_quarter(quarter: i32) -> Option<Self> {
        match quarter {
            0 => Some(Self::South),
            1 => Some(Self::West),
            2 => Some(Self::North),
            3 => Some(Self::East),
            _ => None,
        }
    }

    pub(crate) fn step(self) -> (i32, i32) {
        match self {
            Self::North => (0, -1),
            Self::South => (0, 1),
            Self::West => (-1, 0),
            Self::East => (1, 0),
        }
    }

    fn is_east_west(self) -> bool {
        matches!(self, Self::East | Self::West)
    }

    pub(crate) fn opposite(self) -> Self {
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

    pub(crate) fn name(self) -> &'static str {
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
            || (state.name == SNOW_LAYER
                && state.states.get(SNOW_HEIGHT).and_then(integer) == Some(0))
    })
}

#[must_use]
pub fn oriented_block(palette: &BlockPalette, block: u32, placing: &Placing) -> u32 {
    let Some(state) = palette.state(block) else {
        return block;
    };
    let name = state.name.strip_prefix("minecraft:").unwrap_or_default();
    let face = placing.face;
    let top = placing.is_upper();
    let direction = placing.direction();
    let is_trapdoor = name.ends_with("trapdoor");
    let mut states = state.states.clone();
    for (key, value) in &mut states {
        let replacement = match key.as_str() {
            PILLAR_AXIS => face_axis(face).map(text),
            CARDINAL_DIRECTION => Some(text(cardinal_direction(name, direction).name())),
            STAIRS_DIRECTION => Some(retyped(value, 3 - direction.index())),
            UPSIDE_DOWN if is_trapdoor || state.states.contains_key(STAIRS_DIRECTION) => {
                Some(retyped(value, i32::from(top)))
            }
            VERTICAL_HALF if is_half_slab(state) => Some(text(if top { "top" } else { "bottom" })),
            BLOCK_FACE => face_name(face).map(text),
            FACING => facing(name, placing).map(|facing| retyped(value, i32::from(facing))),
            NAMED_FACING => face_name(opposite_face(placing.face_to_player())).map(text),
            DIRECTION if is_trapdoor => Some(retyped(value, 3 - direction.opposite().index())),
            DIRECTION => {
                horizontal_facing(name, placing).map(|facing| retyped(value, facing.quarter()))
            }
            LEVER_DIRECTION => lever_direction(placing).map(text),
            RAIL_DIRECTION => Some(retyped(value, i32::from(direction.is_east_west()))),
            PERSISTENT => Some(retyped(value, 1)),
            ATTACHMENT => Some(text(match face {
                FACE_UP => "standing",
                FACE_DOWN => "hanging",
                _ => "side",
            })),
            _ => None,
        };
        if let Some(replacement) = replacement {
            *value = replacement;
        }
    }
    palette.hash(&state.name, &states).unwrap_or(block)
}

#[must_use]
pub fn upper_half(palette: &BlockPalette, block: u32) -> Option<u32> {
    let state = palette.state(block)?;
    if !is_two_high(state.name.strip_prefix("minecraft:")?) {
        return None;
    }
    let mut states = state.states.clone();
    states.insert(UPPER_HALF.to_owned(), NbtTag::Byte(1));
    palette.hash(&state.name, &states)
}

#[must_use]
pub fn hinged_door(
    palette: &BlockPalette,
    shapes: &CollisionShapes,
    door: u32,
    placing: &Placing,
    block_at: &dyn Fn([i32; 3]) -> Option<u32>,
) -> Option<u32> {
    let state = palette.state(door)?;
    let direction = placing.direction();
    let beside = |side: Direction| {
        let (step_x, step_z) = side.step();
        let [x, y, z] = placing.target;
        let column = [0, 1].map(|rise| {
            block_at([
                x.checked_add(step_x)?,
                y.checked_add(rise)?,
                z.checked_add(step_z)?,
            ])
        });
        let walls = column
            .iter()
            .flatten()
            .filter(|block| shapes.boxes(**block) == [CollisionBox::CUBE])
            .count();
        let has_door = column[0]
            .and_then(|block| palette.state(block))
            .is_some_and(|state| is_door(&state.name));
        (walls, has_door)
    };
    let (left_walls, left_door) = beside(direction.clockwise().opposite());
    let (right_walls, right_door) = beside(direction.clockwise());
    let hinge_right = if (left_door && !right_door) || right_walls > left_walls {
        true
    } else if (right_door && !left_door) || left_walls > right_walls {
        false
    } else {
        let [x, _, z] = placing.clicked;
        match direction {
            Direction::North => x > 0.5,
            Direction::South => x < 0.5,
            Direction::West => z < 0.5,
            Direction::East => z > 0.5,
        }
    };
    let mut states = state.states.clone();
    states.insert(DOOR_HINGE.to_owned(), NbtTag::Byte(i8::from(hinge_right)));
    palette.hash(&state.name, &states)
}

pub(crate) fn is_water(palette: &BlockPalette, block: u32) -> bool {
    let name = palette.state(block).map(|state| state.name.as_str());
    matches!(name, Some("minecraft:water" | "minecraft:flowing_water"))
}

pub(crate) fn is_skull(name: &str) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    matches!(
        name,
        "skeleton_skull"
            | "wither_skeleton_skull"
            | "zombie_head"
            | "player_head"
            | "creeper_head"
            | "dragon_head"
            | "piglin_head"
    )
}

pub(crate) fn is_door(name: &str) -> bool {
    name.ends_with("_door")
}

pub(crate) fn are_halves(palette: &BlockPalette, one: u32, other: u32) -> bool {
    let half = |block| {
        let state = palette.state(block)?;
        let is_upper = state.states.get(UPPER_HALF)?.as_i8()?;
        Some((state.name.as_str(), is_upper))
    };
    match (half(one), half(other)) {
        (Some((one, is_upper)), Some((other, is_other_upper))) => {
            one == other && is_upper != is_other_upper
        }
        _ => false,
    }
}

pub(crate) fn other_half_of_bed(
    palette: &BlockPalette,
    world: &World,
    position: [i32; 3],
) -> Option<[i32; 3]> {
    let half = |position| {
        let state = palette.state(world.block(position)?)?;
        let is_head = state.states.get("head_piece_bit")?.as_i8()? != 0;
        Some((state.states.get("direction")?.as_i32()?, is_head))
    };
    let (direction, is_head) = half(position)?;
    let foot_to_head = [3, 4, 2, 5].get(usize::try_from(direction).ok()?)?;
    let face = if is_head {
        opposite_face(*foot_to_head)
    } else {
        *foot_to_head
    };
    let other = neighbour(position, face)?;
    (half(other)? == (direction, !is_head)).then_some(other)
}

pub(crate) fn is_two_high(name: &str) -> bool {
    is_door(name)
        || matches!(
            name,
            "tall_grass"
                | "large_fern"
                | "sunflower"
                | "lilac"
                | "rose_bush"
                | "peony"
                | "pitcher_plant"
                | "small_dripleaf_block"
        )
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

#[must_use]
pub fn stacked_snow(palette: &BlockPalette, existing: u32, placed: u32) -> Option<u32> {
    let (existing, placed) = (palette.state(existing)?, palette.state(placed)?);
    if existing.name != SNOW_LAYER || placed.name != SNOW_LAYER {
        return None;
    }
    let height = existing.states.get(SNOW_HEIGHT).and_then(integer)?;
    let mut states = existing.states.clone();
    states.insert(SNOW_HEIGHT.to_owned(), NbtTag::Int(height + 1));
    palette.hash(SNOW_LAYER, &states)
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

fn cardinal_direction(name: &str, direction: Direction) -> Direction {
    if name.ends_with("anvil") || is_door(name) {
        direction.clockwise()
    } else if name.ends_with("fence_gate") {
        direction
    } else {
        direction.opposite()
    }
}

fn facing(name: &str, placing: &Placing) -> Option<u8> {
    let face = placing.face;
    if name.ends_with("_glazed_terracotta") {
        return Some(placing.direction().opposite().face());
    }
    if name.ends_with("_button") || name.ends_with("lightning_rod") {
        return (face <= 5).then_some(face);
    }
    if is_skull(name) {
        return (FACE_UP..=5).contains(&face).then_some(face);
    }
    match name {
        "frame" | "glow_frame" => (face <= 5).then_some(face),
        "ladder" => placing.wall_side().map(Direction::face),
        "end_rod" => (face <= 5).then(|| sideways_flipped(face)),
        "hopper" => Some(
            placing
                .wall_side()
                .map_or(FACE_DOWN, |side| side.opposite().face()),
        ),
        "piston" | "sticky_piston" => Some(sideways_flipped(placing.face_to_player())),
        "barrel"
        | "dispenser"
        | "dropper"
        | "command_block"
        | "chain_command_block"
        | "repeating_command_block" => Some(placing.face_to_player()),
        _ => None,
    }
}

fn horizontal_facing(name: &str, placing: &Placing) -> Option<Direction> {
    let to_player = placing.direction().opposite();
    match name {
        "bed" => Some(placing.direction()),
        "bell" | "grindstone" => Some(placing.wall_side().unwrap_or(to_player)),
        "loom" | "decorated_pot" | "chiseled_bookshelf" | "bee_nest" | "beehive" => Some(to_player),
        _ => None,
    }
}

fn lever_direction(placing: &Placing) -> Option<&'static str> {
    match (placing.face, placing.direction().is_east_west()) {
        (FACE_DOWN, true) => Some("down_east_west"),
        (FACE_DOWN, false) => Some("down_north_south"),
        (FACE_UP, true) => Some("up_east_west"),
        (FACE_UP, false) => Some("up_north_south"),
        (face, _) => face_name(face),
    }
}

fn sideways_flipped(face: u8) -> u8 {
    if face > FACE_UP {
        opposite_face(face)
    } else {
        face
    }
}

pub(crate) fn opposite_face(face: u8) -> u8 {
    face ^ 1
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

pub(crate) fn text(value: &str) -> NbtTag {
    NbtTag::String(value.to_owned())
}

pub(crate) fn retyped(original: &NbtTag, value: i32) -> NbtTag {
    match original {
        NbtTag::Byte(_) => NbtTag::Byte(i8::try_from(value).unwrap_or_default()),
        NbtTag::Short(_) => NbtTag::Short(i16::try_from(value).unwrap_or_default()),
        _ => NbtTag::Int(value),
    }
}

pub(crate) fn integer(tag: &NbtTag) -> Option<i32> {
    match tag {
        NbtTag::Byte(value) => Some(i32::from(*value)),
        NbtTag::Short(value) => Some(i32::from(*value)),
        NbtTag::Int(value) => Some(*value),
        _ => None,
    }
}
