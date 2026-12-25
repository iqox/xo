#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use xo_server::api::{BlockSet, Control, Level, Module};

const PICKS_PER_SUB_CHUNK: u8 = 3;
const CROPS: [&str; 4] = [
    "minecraft:wheat",
    "minecraft:carrots",
    "minecraft:potatoes",
    "minecraft:beetroot",
];
const WART: &str = "minecraft:nether_wart";
const STALKS: [&str; 2] = ["minecraft:reeds", "minecraft:cactus"];
const FARMLAND: &str = "minecraft:farmland";
const GROWTH: &str = "growth";
const AGE: &str = "age";
const MOISTURE: &str = "moisturized_amount";
const FULLY_GROWN: i32 = 7;
const RIPE_WART: i32 = 3;
const OLD_STALK: i32 = 15;
const TALLEST_STALK: i32 = 3;
const WART_CHANCE: f64 = 0.1;
const SLOWNESS: f64 = 25.0;

#[derive(Default)]
pub struct Plants {
    growing: BlockSet,
}

#[must_use]
pub fn module() -> Plants {
    Plants::default()
}

impl Module for Plants {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.growing = level
            .blocks_named(|name| CROPS.contains(&name) || STALKS.contains(&name) || name == WART);
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        for (position, block) in level.random_blocks(PICKS_PER_SUB_CHUNK, &self.growing) {
            let Some(name) = level.terrain().name_of(block).map(str::to_owned) else {
                continue;
            };
            if STALKS.contains(&name.as_str()) {
                grow_stalk(level, position, block, &name);
                continue;
            }
            let (property, ripe, chance) = if name == WART {
                (AGE, RIPE_WART, WART_CHANCE)
            } else {
                (GROWTH, FULLY_GROWN, growth_chance(level, position, &name))
            };
            let grown = level
                .block_property(block, property)
                .filter(|stage| *stage < ripe)
                .and_then(|stage| level.with_block_property(block, property, stage + 1));
            if let Some(grown) = grown
                && level.roll() < chance
            {
                let _ = level.set_block(position, grown);
            }
        }
    }
}

fn grow_stalk(level: &mut Control<'_, Plants>, position: [i32; 3], block: u32, name: &str) {
    let [x, y, z] = position;
    let above = [x, y + 1, z];
    let is_top = level.world().block(above) == Some(level.world().air());
    let height = (0..TALLEST_STALK)
        .take_while(|below| level.terrain().name_at([x, y - below, z]) == Some(name))
        .count();
    let has_room = i32::try_from(height).is_ok_and(|height| height < TALLEST_STALK);
    if !is_top || !has_room {
        return;
    }
    let age = level.block_property(block, AGE).unwrap_or_default();
    let next = if age < OLD_STALK { age + 1 } else { 0 };
    let Some(older) = level.with_block_property(block, AGE, next) else {
        return;
    };
    let top = (next == 0).then_some((above, older));
    let changes: Vec<_> = [(position, older)].into_iter().chain(top).collect();
    let _ = level.set_blocks(&changes);
}

fn growth_chance(level: &Level, [x, y, z]: [i32; 3], name: &str) -> f64 {
    let terrain = level.terrain();
    let mut points = 0.0;
    for (side_x, side_z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
        let ground = terrain.block([x + side_x, y - 1, z + side_z]);
        let Some(ground) = ground.filter(|ground| terrain.name_of(*ground) == Some(FARMLAND))
        else {
            continue;
        };
        let is_moist = level
            .block_property(ground, MOISTURE)
            .is_some_and(|moisture| moisture > 0);
        let worth = if is_moist { 3.0 } else { 1.0 };
        points += if (side_x, side_z) == (0, 0) {
            worth + 1.0
        } else {
            worth / 4.0
        };
    }
    let is_same = |side_x, side_z| terrain.name_at([x + side_x, y, z + side_z]) == Some(name);
    let is_in_row = is_same(-1, 0) || is_same(1, 0);
    let is_in_line = is_same(0, -1) || is_same(0, 1);
    let is_at_corner = [(-1, -1), (-1, 1), (1, -1), (1, 1)]
        .into_iter()
        .any(|(side_x, side_z)| is_same(side_x, side_z));
    if is_in_row && is_in_line || is_at_corner {
        points /= 2.0;
    }
    points / (points + SLOWNESS)
}
