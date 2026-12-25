use super::noise::{Noise, ease, scramble};

pub(crate) const SEA_LEVEL: i32 = 62;
const BEACH_TOP: i32 = SEA_LEVEL + 2;
const HILLS_FROM: i32 = 104;
const BARE_ROCK_FROM: f64 = 124.0;
const SNOW_FROM: f64 = 150.0;

const CONTINENTS: Noise = noise(1, 640, 5);
const RANGES: Noise = noise(2, 560, 2);
const RIDGES: Noise = noise(3, 192, 5);
const BUMPS: Noise = noise(4, 48, 2);
const WARMTH: Noise = noise(5, 800, 3);
const RAIN: Noise = noise(6, 600, 3);
const TREES: u64 = 7;

pub(crate) const TREE_REACH: i64 = 2;
const TREE_CELL: i64 = 7;
const PERCENT: u64 = 100;

const SPAWN_STEP: i64 = 8;
const SPAWN_RINGS: i64 = 48;
const SPAWN_CLEARING: i64 = 3;
const SPAWN_TOP: i32 = 100;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Biome {
    Ocean,
    Beach,
    Plains,
    Forest,
    Desert,
    Taiga,
    SnowyPlains,
    Mountains,
}

impl Biome {
    pub(crate) const fn id(self) -> u32 {
        match self {
            Self::Ocean => 0,
            Self::Plains => 1,
            Self::Desert => 2,
            Self::Mountains => 3,
            Self::Forest => 4,
            Self::Taiga => 5,
            Self::SnowyPlains => 12,
            Self::Beach => 16,
        }
    }

    const fn tree_percent(self) -> u64 {
        match self {
            Self::Forest => 75,
            Self::Taiga => 60,
            Self::Mountains => 20,
            Self::Plains => 5,
            Self::SnowyPlains => 3,
            Self::Ocean | Self::Beach | Self::Desert => 0,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Cover {
    Grass,
    SnowyGrass,
    Sand,
    Gravel,
    Rock,
    Snow,
}

#[derive(Clone, Copy)]
pub(crate) struct Ground {
    pub(crate) height: i32,
    pub(crate) biome: Biome,
    pub(crate) cover: Cover,
}

#[derive(Clone, Copy)]
pub(crate) struct Tree {
    pub(crate) place: [i64; 2],
    pub(crate) ground: i32,
    pub(crate) trunk: i32,
    pub(crate) is_spruce: bool,
}

impl Tree {
    pub(crate) fn leaf_reach(&self, above_ground: i32) -> i64 {
        let below_top = self.trunk + 1 - above_ground;
        match (self.is_spruce, below_top) {
            (false, 0 | 1) => 1,
            (false, 2 | 3) => 2,
            (true, 0) => 0,
            (true, _) if above_ground > 2 => 1 + i64::from((below_top + 1) % 2),
            _ => -1,
        }
    }

    pub(crate) fn has_leaf(&self, [x, z]: [i64; 2], above_ground: i32) -> bool {
        let reach = self.leaf_reach(above_ground);
        let [x, z] = [(x - self.place[0]).abs(), (z - self.place[1]).abs()];
        let is_corner = reach > 0 && x == reach && z == reach;
        x <= reach && z <= reach && !is_corner
    }
}

const fn noise(layer: u64, size: i64, octaves: u32) -> Noise {
    Noise {
        layer,
        size,
        octaves,
    }
}

pub(crate) fn ground(seed: u64, place: [i64; 2]) -> Ground {
    let continent = CONTINENTS.at(seed, place);
    let bumps = BUMPS.at(seed, place);
    let range = ease(RANGES.at(seed, place) * 3.0 + 0.5) * ease(continent * 5.0 + 0.6);
    let ridge = 1.0 - RIDGES.at(seed, place).abs();
    let peaks = range * ridge * ridge * 120.0;
    let level = 68.0 + continent * 44.0 + bumps * 4.0 + peaks;
    let height = level.floor() as i32;
    let biome = biome(seed, place, height);
    let cover = match biome {
        Biome::Ocean if height < SEA_LEVEL - 12 => Cover::Gravel,
        Biome::Ocean | Biome::Beach | Biome::Desert => Cover::Sand,
        Biome::Mountains if level > SNOW_FROM + bumps * 16.0 => Cover::Snow,
        Biome::Mountains if level > BARE_ROCK_FROM + bumps * 24.0 => Cover::Rock,
        Biome::SnowyPlains => Cover::SnowyGrass,
        _ => Cover::Grass,
    };
    Ground {
        height,
        biome,
        cover,
    }
}

fn biome(seed: u64, place: [i64; 2], height: i32) -> Biome {
    if height < SEA_LEVEL {
        return Biome::Ocean;
    }
    if height <= BEACH_TOP {
        return Biome::Beach;
    }
    if height >= HILLS_FROM {
        return Biome::Mountains;
    }
    let warmth = WARMTH.at(seed, place);
    let rain = RAIN.at(seed, place);
    if warmth < -0.15 {
        return if rain > 0.0 {
            Biome::Taiga
        } else {
            Biome::SnowyPlains
        };
    }
    if warmth > 0.15 && rain < 0.05 {
        return Biome::Desert;
    }
    if rain > 0.05 {
        Biome::Forest
    } else {
        Biome::Plains
    }
}

pub(crate) fn trees_near(
    seed: u64,
    [from_x, from_z]: [i64; 2],
    [to_x, to_z]: [i64; 2],
) -> impl Iterator<Item = Tree> {
    let cells = |from: i64, to: i64| {
        (from - TREE_REACH).div_euclid(TREE_CELL)..=(to + TREE_REACH).div_euclid(TREE_CELL)
    };
    cells(from_x, to_x)
        .flat_map(move |x| cells(from_z, to_z).map(move |z| [x, z]))
        .filter_map(move |cell| tree_of(seed, cell))
}

fn tree_of(seed: u64, cell: [i64; 2]) -> Option<Tree> {
    let mut dice = scramble(seed, TREES, cell);
    let mut roll = |sides: u64| {
        let rolled = dice % sides;
        dice /= sides;
        rolled
    };
    let side = TREE_CELL.cast_unsigned();
    let inside = [roll(side), roll(side)].map(u64::cast_signed);
    let chance = roll(PERCENT);
    let place = [
        cell[0] * TREE_CELL + inside[0],
        cell[1] * TREE_CELL + inside[1],
    ];
    let ground = ground(seed, place);
    let has_soil = matches!(ground.cover, Cover::Grass | Cover::SnowyGrass);
    if !has_soil || chance >= ground.biome.tree_percent() {
        return None;
    }
    let is_spruce = matches!(
        ground.biome,
        Biome::Taiga | Biome::SnowyPlains | Biome::Mountains
    );
    let shortest = if is_spruce { 6 } else { 4 };
    Some(Tree {
        place,
        ground: ground.height,
        trunk: shortest + roll(3) as i32,
        is_spruce,
    })
}

pub(crate) fn spawn(seed: u64) -> Option<[i64; 3]> {
    (0..=SPAWN_RINGS)
        .flat_map(ring)
        .map(|place| place.map(|axis| axis * SPAWN_STEP))
        .find_map(|place| {
            let height = ground(seed, place).height;
            is_clearing(seed, place, height).then_some([place[0], height.into(), place[1]])
        })
}

fn ring(distance: i64) -> impl Iterator<Item = [i64; 2]> {
    (-distance..=distance).flat_map(move |x| {
        let is_side = x.abs() == distance;
        let step = if is_side { 1 } else { (2 * distance).max(1) };
        (-distance..=distance)
            .step_by(step.unsigned_abs() as usize)
            .map(move |z| [x, z])
    })
}

fn is_clearing(seed: u64, [x, z]: [i64; 2], height: i32) -> bool {
    if !(BEACH_TOP + 1..=SPAWN_TOP).contains(&height) {
        return false;
    }
    let around = [[1, 0], [-1, 0], [0, 1], [0, -1]];
    let is_level = around.iter().all(|[dx, dz]| {
        let beside = ground(seed, [x + dx, z + dz]).height;
        beside.abs_diff(height) <= 1
    });
    let from = [x - SPAWN_CLEARING, z - SPAWN_CLEARING];
    let to = [x + SPAWN_CLEARING, z + SPAWN_CLEARING];
    is_level
        && trees_near(seed, from, to).all(|tree| {
            let [away_x, away_z] = [tree.place[0] - x, tree.place[1] - z].map(i64::abs);
            away_x.max(away_z) > SPAWN_CLEARING
        })
}
