use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, CollisionBox, CollisionShapes};

const VANILLA_PREFIX: &str = "minecraft:";
const TORCH_DIRECTION: &str = "torch_facing_direction";
const UPPER_HALF: &str = "upper_block_bit";
const HANGING: &str = "hanging";
const FULL_SNOW_HEIGHT: NbtTag = NbtTag::Int(7);
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;
const FACE_NORTH: u8 = 2;
const FACE_SOUTH: u8 = 3;
const FACE_WEST: u8 = 4;
const FACE_EAST: u8 = 5;
const TORCH_FALLBACK: [u8; 5] = [FACE_SOUTH, FACE_WEST, FACE_NORTH, FACE_EAST, FACE_DOWN];
const FACE_MARGIN: f32 = 1e-4;

type Area = ([f32; 2], [f32; 2]);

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
    Torch,
    Anything,
    Soil(fn(&str) -> bool),
    SoilOrSame(fn(&str) -> bool),
    Center,
    Rim,
    RimOrCenter,
    Whole,
    Snow,
}

struct Base<'a> {
    name: &'a str,
    states: &'a BTreeMap<String, NbtTag>,
    boxes: &'a [CollisionBox],
}

impl<'a> Base<'a> {
    fn of(palette: &'a BlockPalette, shapes: &'a CollisionShapes, block: u32) -> Option<Self> {
        let state = palette.state(block)?;
        Some(Self {
            name: vanilla_name(&state.name)?,
            states: &state.states,
            boxes: shapes.boxes(block),
        })
    }

    fn holds(&self, face: u8, areas: &[Area]) -> bool {
        if self.name.contains("leaves") {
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
    let Some(need) = need_of(name) else {
        return true;
    };
    if is_set(&state.states, HANGING) {
        return true;
    }
    let side = match need {
        Need::Torch => torch_side(&state.states),
        _ => FACE_DOWN,
    };
    let Some(base) = neighbour(side).and_then(|block| Base::of(palette, shapes, block)) else {
        return true;
    };
    if is_set(&state.states, UPPER_HALF) {
        return base.name == name;
    }
    match need {
        Need::Torch => holds_torch(&base, side),
        Need::Anything => base.name != "air",
        Need::Soil(accepts) => accepts(base.name),
        Need::SoilOrSame(accepts) => base.name == name || accepts(base.name),
        Need::Center => base.holds(FACE_UP, &CENTER),
        Need::Rim => base.holds(FACE_UP, &RIM),
        Need::RimOrCenter => base.holds(FACE_UP, &RIM) || base.holds(FACE_UP, &CENTER),
        Need::Whole => base.holds(FACE_UP, &WHOLE),
        Need::Snow => base.holds_snow(),
    }
}

#[must_use]
pub fn attached_torch(
    palette: &BlockPalette,
    shapes: &CollisionShapes,
    torch: u32,
    face: u8,
    neighbour: &dyn Fn(u8) -> Option<u32>,
) -> Option<u32> {
    let state = palette.state(torch)?;
    let clicked = (face != FACE_DOWN).then(|| opposite(face));
    let side = clicked.into_iter().chain(TORCH_FALLBACK).find(|side| {
        neighbour(*side)
            .and_then(|block| Base::of(palette, shapes, block))
            .is_some_and(|base| holds_torch(&base, *side))
    })?;
    let mut states = state.states.clone();
    states.insert(
        TORCH_DIRECTION.to_owned(),
        NbtTag::String(torch_direction(side).to_owned()),
    );
    palette.hash(&state.name, &states)
}

#[must_use]
pub fn is_torch(palette: &BlockPalette, block: u32) -> bool {
    palette
        .state(block)
        .is_some_and(|state| state.states.contains_key(TORCH_DIRECTION))
}

fn need_of(name: &str) -> Option<Need> {
    Some(match name {
        "torch"
        | "soul_torch"
        | "copper_torch"
        | "redstone_torch"
        | "unlit_redstone_torch"
        | "underwater_torch"
        | "colored_torch_red"
        | "colored_torch_green"
        | "colored_torch_blue"
        | "colored_torch_purple" => Need::Torch,
        "short_grass" | "fern" | "bush" | "firefly_bush" | "red_shrub" | "dandelion"
        | "golden_dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip"
        | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower"
        | "lily_of_the_valley" | "torchflower" | "open_eyeblossom" | "closed_eyeblossom"
        | "pink_petals" | "wildflowers" | "sweet_berry_bush" | "tall_grass" | "large_fern"
        | "sunflower" | "lilac" | "rose_bush" | "peony" | "pitcher_plant" => Need::Soil(is_soil),
        "azalea" | "flowering_azalea" | "mangrove_propagule" => {
            Need::Soil(|base| base == "clay" || is_soil(base))
        }
        "bamboo_sapling" => return None,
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
        "cactus" => Need::SoilOrSame(is_sand),
        "brown_mushroom" | "red_mushroom" | "redstone_wire" | "cactus_flower" => Need::Center,
        "rail"
        | "golden_rail"
        | "detector_rail"
        | "activator_rail"
        | "unpowered_repeater"
        | "powered_repeater"
        | "unpowered_comparator"
        | "powered_comparator" => Need::Rim,
        "leaf_litter" => Need::Whole,
        "snow_layer" => Need::Snow,
        _ if name.ends_with("_sapling") => Need::Soil(is_soil),
        _ if name.ends_with("_carpet") => Need::Anything,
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
    base.holds(opposite(side), areas)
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

fn opposite(face: u8) -> u8 {
    face ^ 1
}

fn vanilla_name(name: &str) -> Option<&str> {
    name.strip_prefix(VANILLA_PREFIX)
}

fn is_set(states: &BTreeMap<String, NbtTag>, key: &str) -> bool {
    matches!(states.get(key), Some(NbtTag::Byte(value)) if *value != 0)
}

fn covers(boxes: &[CollisionBox], face: u8, areas: &[Area]) -> bool {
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
