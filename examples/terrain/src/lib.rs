#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod land;
mod noise;

use land::{Cover, Ground, SEA_LEVEL, Tree};
use xo_server::api::{Column, Generator, GeneratorBlocks, MAX_Y, MIN_Y, Module, Setup, SetupError};

const NAME: &str = "terrain";
const VERSION: u32 = 1;
const SIDE: i64 = 16;
const SOIL_DEPTH: i32 = 3;
const DEEP_STONE_BELOW: i32 = 0;

pub struct Terrain {
    air: u32,
    bedrock: u32,
    deepslate: u32,
    stone: u32,
    dirt: u32,
    grass: u32,
    sand: u32,
    sandstone: u32,
    gravel: u32,
    water: u32,
    snow: u32,
    snow_layer: u32,
    oak: Wood,
    spruce: Wood,
}

struct Wood {
    log: u32,
    leaves: u32,
}

impl Terrain {
    fn new(blocks: &GeneratorBlocks<'_>) -> Result<Self, SetupError> {
        let wood = |log, leaves| {
            Ok::<Wood, SetupError>(Wood {
                log: blocks.block(log)?,
                leaves: blocks.block(leaves)?,
            })
        };
        Ok(Self {
            air: blocks.air(),
            bedrock: blocks.block("bedrock")?,
            deepslate: blocks.block("deepslate")?,
            stone: blocks.block("stone")?,
            dirt: blocks.block("dirt")?,
            grass: blocks.block("grass_block")?,
            sand: blocks.block("sand")?,
            sandstone: blocks.block("sandstone")?,
            gravel: blocks.block("gravel")?,
            water: blocks.block("water")?,
            snow: blocks.block("snow")?,
            snow_layer: blocks.block("snow_layer")?,
            oak: wood("oak_log", "oak_leaves")?,
            spruce: wood("spruce_log", "spruce_leaves")?,
        })
    }

    fn block_at(&self, y: i32, ground: Ground) -> u32 {
        let depth = ground.height - y;
        let (top, below) = match ground.cover {
            Cover::Grass | Cover::SnowyGrass => (self.grass, self.dirt),
            Cover::Sand => (self.sand, self.sandstone),
            Cover::Gravel => (self.gravel, self.gravel),
            Cover::Snow => (self.snow, self.stone),
            Cover::Rock => (self.stone, self.stone),
        };
        match depth {
            _ if y == MIN_Y => self.bedrock,
            0 => top,
            1..=SOIL_DEPTH => below,
            _ if y < DEEP_STONE_BELOW => self.deepslate,
            _ => self.stone,
        }
    }

    fn raise_ground(&self, column: &mut Column, [x, z]: [i32; 2], ground: Ground) {
        for y in MIN_Y..=ground.height {
            column.set([x, y, z], self.block_at(y, ground));
        }
        for y in ground.height + 1..=SEA_LEVEL {
            column.set([x, y, z], self.water);
        }
    }

    fn wood_of(&self, tree: &Tree) -> &Wood {
        if tree.is_spruce {
            &self.spruce
        } else {
            &self.oak
        }
    }

    fn grow_leaves(&self, column: &mut Column, corner: [i64; 2], tree: &Tree) {
        let leaves = self.wood_of(tree).leaves;
        for [x, z] in squares() {
            let place = [corner[0] + i64::from(x), corner[1] + i64::from(z)];
            for above_ground in 1..=tree.trunk + 1 {
                let position = [x, tree.ground + above_ground, z];
                if tree.has_leaf(place, above_ground) && column.block(position) == self.air {
                    column.set(position, leaves);
                }
            }
        }
    }

    fn grow_trunk(&self, column: &mut Column, corner: [i64; 2], tree: &Tree) {
        let inside = [tree.place[0] - corner[0], tree.place[1] - corner[1]];
        let [Ok(x), Ok(z)] = inside.map(u8::try_from) else {
            return;
        };
        if x > 15 || z > 15 {
            return;
        }
        let [x, z] = [x, z].map(i32::from);
        column.set([x, tree.ground, z], self.dirt);
        for above_ground in 1..=tree.trunk {
            let log = self.wood_of(tree).log;
            column.set([x, tree.ground + above_ground, z], log);
        }
    }
}

impl Generator for Terrain {
    fn column(&self, seed: u64, position: [i32; 2]) -> Column {
        let corner = position.map(|axis| i64::from(axis) * SIDE);
        let grounds: Vec<Ground> = squares()
            .map(|[x, z]| land::ground(seed, [corner[0] + i64::from(x), corner[1] + i64::from(z)]))
            .collect();
        let mut column = Column::empty(self.air);
        for (place, ground) in squares().zip(&grounds) {
            self.raise_ground(&mut column, place, *ground);
        }
        let far = corner.map(|axis| axis + SIDE - 1);
        let trees: Vec<Tree> = land::trees_near(seed, corner, far).collect();
        for tree in &trees {
            self.grow_leaves(&mut column, corner, tree);
        }
        for tree in &trees {
            self.grow_trunk(&mut column, corner, tree);
        }
        for ([x, z], ground) in squares().zip(&grounds) {
            let above = [x, ground.height + 1, z];
            if ground.cover == Cover::SnowyGrass && column.block(above) == self.air {
                column.set(above, self.snow_layer);
            }
        }
        column.paint_biomes(|[x, z]| {
            let ground = usize::try_from(x * 16 + z).ok();
            let ground = ground.and_then(|index| grounds.get(index));
            ground
                .map_or(land::Biome::Plains, |ground| ground.biome)
                .id()
        });
        column
    }

    fn spawn(&self, seed: u64) -> [i32; 3] {
        let chosen = land::spawn(seed).map(|place| place.map(i32::try_from));
        match chosen {
            Some([Ok(x), Ok(height), Ok(z)]) => [x, height + 1, z],
            _ => [0, MAX_Y + 1, 0],
        }
    }

    fn version(&self) -> u32 {
        VERSION
    }
}

fn squares() -> impl Iterator<Item = [i32; 2]> {
    (0..16).flat_map(|x| (0..16).map(move |z| [x, z]))
}

struct Installed;

impl Module for Installed {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.generator(NAME, Terrain::new)
    }
}

#[must_use]
pub fn module() -> impl Module {
    Installed
}
