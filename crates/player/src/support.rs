use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, BlockState, CollisionBox, CollisionShapes};

use crate::placement::{
    Direction, Placing, UPPER_HALF, integer, is_door, is_two_high, opposite_face, retyped, text,
};
use crate::sign::{ATTACHED, FACING, HANGING, hanging_sign, holds_edges, is_hanging_sign};

const VANILLA_PREFIX: &str = "minecraft:";
const TORCH_DIRECTION: &str = "torch_facing_direction";
const LEVER_DIRECTION: &str = "lever_direction";
const ATTACHMENT: &str = "attachment";
const DIRECTION: &str = "direction";
const FULL_SNOW_HEIGHT: NbtTag = NbtTag::Int(7);
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;
const FACE_NORTH: u8 = 2;
const FACE_SOUTH: u8 = 3;
const FACE_WEST: u8 = 4;
const FACE_EAST: u8 = 5;
const TORCH_FALLBACK: [u8; 5] = [FACE_SOUTH, FACE_WEST, FACE_NORTH, FACE_EAST, FACE_DOWN];
const FACE_MARGIN: f32 = 1e-4;

pub(crate) type Area = ([f32; 2], [f32; 2]);

const WHOLE: [Area; 1] = [([0.0, 0.0], [1.0, 1.0])];
const CENTER: [Area; 1] = [([0.4375, 0.4375], [0.5625, 0.5625])];
const RIM: [Area; 4] = [
    ([0.0, 0.0], [1.0, 0.125]),
    ([0.0, 0.875], [1.0, 1.0]),
    ([0.0, 0.0], [0.125, 1.0]),
    ([0.875, 0.0], [1.0, 1.0]),
];

#[derive(Clone, Copy)]
enum Need {
    Anything,
    Solid,
    Soil(fn(&str) -> bool),
    SoilOrSame(fn(&str) -> bool),
    Cactus,
    Center,
    Rim,
    RimOrCenter,
    Whole,
    Snow,
    HangingSign(Option<i32>),
}

pub(crate) struct Base<'a> {
    pub(crate) name: &'a str,
    pub(crate) states: &'a BTreeMap<String, NbtTag>,
    pub(crate) boxes: &'a [CollisionBox],
}

impl<'a> Base<'a> {
    pub(crate) fn of(
        palette: &'a BlockPalette,
        shapes: &'a CollisionShapes,
        block: u32,
    ) -> Option<Self> {
        let state = palette.state(block)?;
        Some(Self {
            name: vanilla_name(&state.name)?,
            states: &state.states,
            boxes: shapes.boxes(block),
        })
    }

    pub(crate) fn is_whole(&self, face: u8) -> bool {
        self.holds(face, &WHOLE)
    }

    fn holds(&self, face: u8, areas: &[Area]) -> bool {
        if self.name.contains("leaves") || (face == FACE_DOWN && self.name.ends_with("fence_gate"))
        {
            return false;
        }
        (face == FACE_UP && self.is_flat_on_top()) || covers(self.boxes, face, areas)
    }

    fn is_flat_on_top(&self) -> bool {
        matches!(
            self.name,
            "farmland" | "grass_path" | "hopper" | "mud" | "scaffolding" | "soul_sand"
        ) || self.is_full_snow()
    }

    fn is_full_snow(&self) -> bool {
        self.name == "snow_layer" && self.states.get("height") == Some(&FULL_SNOW_HEIGHT)
    }

    fn holds_snow(&self) -> bool {
        match self.name {
            "ice" | "barrier" => false,
            "honey_block" | "soul_sand" | "mud" => true,
            _ => self.is_full_snow() || covers(self.boxes, FACE_UP, &WHOLE),
        }
    }
}

pub(crate) fn holds_bed(palette: &BlockPalette, shapes: &CollisionShapes, floor: u32) -> bool {
    Base::of(palette, shapes, floor).is_none_or(|base| base.is_whole(FACE_UP))
}

#[must_use]
pub fn is_supported(
    palette: &BlockPalette,
    shapes: &CollisionShapes,
    block: u32,
    neighbour: &dyn Fn(u8) -> Option<u32>,
) -> bool {
    let Some(state) = palette.state(block) else {
        return true;
    };
    let Some(name) = vanilla_name(&state.name) else {
        return true;
    };
    let Some((side, need)) = need_of(name, &state.states) else {
        return true;
    };
    let Some(base) = neighbour(side).and_then(|block| Base::of(palette, shapes, block)) else {
        return true;
    };
    let touching = opposite_face(side);
    let is_two_high = is_two_high(name);
    if is_set(&state.states, UPPER_HALF) {
        return base.name == name && !(is_two_high && is_set(base.states, UPPER_HALF));
    }
    if is_two_high
        && neighbour(FACE_UP)
            .and_then(|above| palette.state(above))
            .is_some_and(|above| above.name != state.name || !is_set(&above.states, UPPER_HALF))
    {
        return false;
    }
    match need {
        Need::Anything => base.name != "air",
        Need::Solid => !base.boxes.is_empty(),
        Need::Soil(accepts) => accepts(base.name),
        Need::SoilOrSame(accepts) => base.name == name || accepts(base.name),
        Need::Cactus => {
            (base.name == name || is_sand(base.name))
                && (FACE_NORTH..=FACE_EAST)
                    .filter_map(neighbour)
                    .all(|block| shapes.boxes(block).is_empty())
        }
        Need::Center => base.holds(touching, &CENTER),
        Need::Rim => base.holds(touching, &RIM),
        Need::RimOrCenter => base.holds(touching, &RIM) || base.holds(touching, &CENTER),
        Need::Whole => base.is_whole(touching),
        Need::Snow => base.holds_snow(),
        Need::HangingSign(Some(facing)) => holds_edges(&base, side, facing),
        Need::HangingSign(None) => is_hanging_sign(base.name) || base.holds(touching, &CENTER),
    }
}

#[must_use]
pub fn attached_block(
    palette: &BlockPalette,
    shapes: &CollisionShapes,
    block: u32,
    placing: &Placing,
    neighbour: &dyn Fn(u8) -> Option<u32>,
) -> Option<u32> {
    let Some(state) = palette.state(block) else {
        return Some(block);
    };
    let name = vanilla_name(&state.name).unwrap_or_default();
    let base = |side: u8| neighbour(side).and_then(|block| Base::of(palette, shapes, block));
    let is_whole = |side: u8| base(side).is_some_and(|base| base.is_whole(opposite_face(side)));
    let (key, value) = if is_hanging_sign(name) {
        return hanging_sign(palette, shapes, block, placing, neighbour)
            .filter(|block| is_supported(palette, shapes, *block, neighbour));
    } else if state.states.contains_key(TORCH_DIRECTION) {
        let clicked = (placing.face != FACE_DOWN).then(|| opposite_face(placing.face));
        let side = clicked
            .into_iter()
            .chain(TORCH_FALLBACK)
            .find(|side| base(*side).is_some_and(|base| holds_torch(&base, *side)))?;
        (TORCH_DIRECTION, text(torch_direction(side)))
    } else if name.ends_with("lantern") && state.states.contains_key(HANGING) {
        let prefers_ceiling = match placing.face {
            FACE_DOWN => true,
            FACE_UP => false,
            _ => placing.pitch < 0.0,
        };
        let holds =
            |side: u8| base(side).is_some_and(|base| base.holds(opposite_face(side), &CENTER));
        let hangs = [prefers_ceiling, !prefers_ceiling]
            .into_iter()
            .find(|hangs| holds(if *hangs { FACE_UP } else { FACE_DOWN }))?;
        (HANGING, NbtTag::Byte(i8::from(hangs)))
    } else if name == "ladder" {
        let facing = Direction::from_face(placing.face)
            .into_iter()
            .chain([Direction::from_yaw(placing.yaw).opposite()])
            .chain([
                Direction::North,
                Direction::East,
                Direction::South,
                Direction::West,
            ])
            .find(|facing| is_whole(facing.opposite().face()))?;
        let value = retyped(state.states.get(FACING)?, i32::from(facing.face()));
        (FACING, value)
    } else if name == "end_rod"
        && joins_rod_tip(
            state,
            placing.face,
            base(opposite_face(placing.face)).as_ref(),
        )
    {
        let facing = state.states.get(FACING).and_then(integer)?;
        (FACING, retyped(state.states.get(FACING)?, facing ^ 1))
    } else if name == "bell" && placing.face > FACE_UP && is_whole(placing.face) {
        (ATTACHMENT, text("multiple"))
    } else {
        return is_supported(palette, shapes, block, neighbour).then_some(block);
    };
    let mut states = state.states.clone();
    states.insert(key.to_owned(), value);
    palette
        .hash(&state.name, &states)
        .filter(|block| is_supported(palette, shapes, *block, neighbour))
}

fn joins_rod_tip(rod: &BlockState, face: u8, behind: Option<&Base<'_>>) -> bool {
    face <= FACE_EAST
        && behind.is_some_and(|behind| {
            behind.name == "end_rod" && behind.states.get(FACING) == rod.states.get(FACING)
        })
}

fn need_of(name: &str, states: &BTreeMap<String, NbtTag>) -> Option<(u8, Need)> {
    if states.contains_key(TORCH_DIRECTION) {
        let side = torch_side(states);
        return Some((
            side,
            if side == FACE_DOWN {
                Need::Center
            } else {
                Need::Whole
            },
        ));
    }
    if name == "ladder" || name.ends_with("_button") {
        let facing = u8::try_from(states.get(FACING).and_then(integer)?).ok()?;
        return Some((opposite_face(facing), Need::Whole));
    }
    if matches!(name, "frame" | "glow_frame") {
        let facing = u8::try_from(states.get(FACING).and_then(integer)?).ok()?;
        return Some((opposite_face(facing), Need::Solid));
    }
    if name == "lever" {
        return Some((lever_side(states)?, Need::Whole));
    }
    if name.ends_with("lantern") && states.contains_key(HANGING) {
        let side = if is_set(states, HANGING) {
            FACE_UP
        } else {
            FACE_DOWN
        };
        return Some((side, Need::Center));
    }
    if matches!(name, "bell" | "grindstone") {
        let side = match states.get(ATTACHMENT).and_then(NbtTag::as_str) {
            Some("standing") => FACE_DOWN,
            Some("hanging") => FACE_UP,
            _ => opposite_face(quarter_face(states.get(DIRECTION).and_then(integer)?)?),
        };
        let need = match (name, side) {
            ("grindstone", _) => Need::Solid,
            (_, FACE_UP) => Need::Center,
            _ => Need::Whole,
        };
        return Some((side, need));
    }
    if is_hanging_sign(name) {
        let facing = states.get(FACING).and_then(integer);
        let facing = facing.filter(|_| !is_set(states, ATTACHED));
        return is_set(states, HANGING).then_some((FACE_UP, Need::HangingSign(facing)));
    }
    if name.ends_with("wall_sign") {
        let facing = u8::try_from(states.get(FACING).and_then(integer)?).ok()?;
        return Some((opposite_face(facing), Need::Anything));
    }
    if is_set(states, HANGING) {
        return None;
    }
    if is_door(name) {
        return Some((FACE_DOWN, Need::Whole));
    }
    floor_need(name).map(|need| (FACE_DOWN, need))
}

fn lever_side(states: &BTreeMap<String, NbtTag>) -> Option<u8> {
    match states.get(LEVER_DIRECTION)?.as_str()? {
        "north" => Some(FACE_SOUTH),
        "south" => Some(FACE_NORTH),
        "west" => Some(FACE_EAST),
        "east" => Some(FACE_WEST),
        direction if direction.starts_with("down") => Some(FACE_UP),
        _ => Some(FACE_DOWN),
    }
}

fn quarter_face(quarter: i32) -> Option<u8> {
    match quarter {
        0 => Some(FACE_SOUTH),
        1 => Some(FACE_WEST),
        2 => Some(FACE_NORTH),
        3 => Some(FACE_EAST),
        _ => None,
    }
}

fn floor_need(name: &str) -> Option<Need> {
    Some(match name {
        "short_grass" | "fern" | "bush" | "firefly_bush" | "red_shrub" | "dandelion"
        | "golden_dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip"
        | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower"
        | "lily_of_the_valley" | "torchflower" | "open_eyeblossom" | "closed_eyeblossom"
        | "pink_petals" | "wildflowers" | "sweet_berry_bush" | "tall_grass" | "large_fern"
        | "sunflower" | "lilac" | "rose_bush" | "peony" | "pitcher_plant" => Need::Soil(is_soil),
        "azalea" | "flowering_azalea" | "mangrove_propagule" | "small_dripleaf_block" => {
            Need::Soil(|base| base == "clay" || is_soil(base))
        }
        "bamboo" | "bamboo_sapling" => Need::Soil(|base| {
            matches!(
                base,
                "bamboo" | "bamboo_sapling" | "gravel" | "suspicious_gravel"
            ) || is_soil(base)
                || is_sand(base)
        }),
        "deadbush" | "short_dry_grass" | "tall_dry_grass" => Need::Soil(is_dry_soil),
        "wither_rose" => Need::Soil(|base| {
            matches!(base, "netherrack" | "soul_sand" | "soul_soil") || is_soil(base)
        }),
        "crimson_fungus" | "warped_fungus" | "crimson_roots" | "warped_roots"
        | "nether_sprouts" => Need::Soil(|base| {
            matches!(base, "crimson_nylium" | "warped_nylium" | "soul_soil") || is_soil(base)
        }),
        "wheat" | "carrots" | "potatoes" | "beetroot" | "torchflower_crop" | "pitcher_crop"
        | "melon_stem" | "pumpkin_stem" => Need::Soil(|base| base == "farmland"),
        "nether_wart" => Need::Soil(|base| base == "soul_sand"),
        "reeds" => Need::SoilOrSame(|base| base != "farmland" && (is_soil(base) || is_sand(base))),
        "cactus" => Need::Cactus,
        "brown_mushroom" | "red_mushroom" | "redstone_wire" | "cactus_flower" | "candle"
        | "flower_pot" => Need::Center,
        "rail"
        | "golden_rail"
        | "detector_rail"
        | "activator_rail"
        | "unpowered_repeater"
        | "powered_repeater"
        | "unpowered_comparator"
        | "powered_comparator" => Need::Rim,
        "leaf_litter" => Need::Whole,
        "waterlily" => Need::Soil(|base| matches!(base, "water" | "flowing_water")),
        "cake" => Need::Anything,
        "snow_layer" => Need::Snow,
        _ if name.ends_with("candle_cake") => Need::Anything,
        _ if name.ends_with("_candle") => Need::Center,
        _ if name.ends_with("_sapling") => Need::Soil(is_soil),
        _ if name.ends_with("_carpet") || name.ends_with("standing_sign") => Need::Anything,
        _ if name.ends_with("_pressure_plate") => Need::RimOrCenter,
        _ => return None,
    })
}

fn is_soil(base: &str) -> bool {
    matches!(
        base,
        "dirt"
            | "coarse_dirt"
            | "dirt_with_roots"
            | "farmland"
            | "grass_block"
            | "moss_block"
            | "pale_moss_block"
            | "mud"
            | "muddy_mangrove_roots"
            | "mycelium"
            | "podzol"
    )
}

fn is_sand(base: &str) -> bool {
    matches!(base, "sand" | "red_sand" | "suspicious_sand")
}

fn is_dry_soil(base: &str) -> bool {
    is_soil(base)
        || is_sand(base)
        || base == "hardened_clay"
        || (base.ends_with("_terracotta") && !base.ends_with("_glazed_terracotta"))
}

fn holds_torch(base: &Base<'_>, side: u8) -> bool {
    let areas: &[Area] = if side == FACE_DOWN { &CENTER } else { &WHOLE };
    base.holds(opposite_face(side), areas)
}

fn torch_side(states: &BTreeMap<String, NbtTag>) -> u8 {
    match states.get(TORCH_DIRECTION).and_then(NbtTag::as_str) {
        Some("north") => FACE_NORTH,
        Some("south") => FACE_SOUTH,
        Some("west") => FACE_WEST,
        Some("east") => FACE_EAST,
        _ => FACE_DOWN,
    }
}

fn torch_direction(side: u8) -> &'static str {
    match side {
        FACE_NORTH => "north",
        FACE_SOUTH => "south",
        FACE_WEST => "west",
        FACE_EAST => "east",
        _ => "top",
    }
}

fn vanilla_name(name: &str) -> Option<&str> {
    name.strip_prefix(VANILLA_PREFIX)
}

pub(crate) fn is_set(states: &BTreeMap<String, NbtTag>, key: &str) -> bool {
    matches!(states.get(key), Some(NbtTag::Byte(value)) if *value != 0)
}

pub(crate) fn covers(boxes: &[CollisionBox], face: u8, areas: &[Area]) -> bool {
    let surface: Vec<Area> = boxes
        .iter()
        .filter_map(|shape| area_on_face(shape, face))
        .collect();
    areas.iter().all(|area| is_covered(*area, &surface))
}

fn area_on_face(shape: &CollisionBox, face: u8) -> Option<Area> {
    let (axis, first, second) = match face {
        FACE_DOWN | FACE_UP => (1, 0, 2),
        FACE_NORTH | FACE_SOUTH => (2, 0, 1),
        _ => (0, 1, 2),
    };
    let reaches = if face.is_multiple_of(2) {
        shape.min[axis] <= FACE_MARGIN
    } else {
        shape.max[axis] >= 1.0 - FACE_MARGIN
    };
    reaches.then_some((
        [shape.min[first], shape.min[second]],
        [shape.max[first], shape.max[second]],
    ))
}

fn is_covered((min, max): Area, surface: &[Area]) -> bool {
    let cuts = |axis: usize| {
        let mut cuts: Vec<f32> = surface
            .iter()
            .flat_map(|(low, high)| [low[axis], high[axis]])
            .filter(|cut| *cut > min[axis] && *cut < max[axis])
            .chain([min[axis], max[axis]])
            .collect();
        cuts.sort_by(f32::total_cmp);
        cuts
    };
    let columns = cuts(0);
    let rows = cuts(1);
    let is_filled = |x: f32, z: f32| {
        surface
            .iter()
            .any(|(low, high)| low[0] <= x && x <= high[0] && low[1] <= z && z <= high[1])
    };
    columns.windows(2).all(|column| {
        rows.windows(2).all(|row| {
            let [left, right] = [column[0], column[1]];
            let [near, far] = [row[0], row[1]];
            right - left <= FACE_MARGIN
                || far - near <= FACE_MARGIN
                || is_filled(f32::midpoint(left, right), f32::midpoint(near, far))
        })
    })
}
