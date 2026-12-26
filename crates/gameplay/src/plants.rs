use xo_player::{Click, Control, Level, Module, PlayerId, Sound, Weather};
use xo_protocol::GameMode;
use xo_world::BlockSet;

use crate::bone_meal::{BONE_MEAL, fertilize, pick};
use crate::leaves::{is_leaves, loosen_around, wither};
use crate::light::{is_bright, sees_sky};
use crate::trees::{self, is_sapling, tree};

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
pub(crate) const TALLEST_STALK: i32 = 3;
const WART_CHANCE: f64 = 0.1;
const BUSH: &str = "minecraft:sweet_berry_bush";
const RIPE_BUSH: i32 = 3;
const BUSH_CHANCE: f64 = 1.0 / 3.0;
const SAPLING_CHANCE: f64 = 1.0 / 7.0;
const SLOWNESS: f64 = 25.0;
const FACING: &str = "facing_direction";
const FRUIT_SIDES: [(i32, i32, i32); 4] = [(2, 0, -1), (3, 0, 1), (4, -1, 0), (5, 1, 0)];
const FRUIT_GROUND: [&str; 9] = [
    "minecraft:dirt",
    "minecraft:coarse_dirt",
    "minecraft:dirt_with_roots",
    "minecraft:farmland",
    "minecraft:grass_block",
    "minecraft:moss_block",
    "minecraft:mud",
    "minecraft:mycelium",
    "minecraft:podzol",
];
pub(crate) const DIRT: &str = "minecraft:dirt";
const WET: i32 = 7;
const FEET: f32 = 0.1;
const SAFE_LANDING: f64 = 0.5;
const WATER_REACH: i32 = 4;
const FACE_DOWN: u8 = 0;
const GRASS_PATH: &str = "minecraft:grass_path";
const TILLING_SOUND: &str = "use.gravel";
const PATH_SOUND: &str = "use.grass";
const STRIPPING_SOUND: &str = "use.wood";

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
        self.growing = level.blocks_named(|name| {
            CROPS.contains(&name)
                || STALKS.contains(&name)
                || is_stem(name)
                || is_sapling(name)
                || is_leaves(name)
                || [WART, BUSH, FARMLAND].contains(&name)
        });
    }

    fn clicked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, click: Click) {
        if let Some(position) = click.block {
            work(level, id, position, click.face);
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn landed(&mut self, level: &mut Control<'_, Self>, id: PlayerId, blocks: f32) {
        let Some([x, y, z]) = level.position(id) else {
            return;
        };
        let ground = [x, y - FEET, z].map(|axis| axis.floor() as i32);
        let is_farmland = level.terrain().name_at(ground) == Some(FARMLAND);
        if !is_farmland || level.roll() >= f64::from(blocks) - SAFE_LANDING {
            return;
        }
        let dirt = level.block(DIRT);
        let is_allowed = level
            .player(id)
            .is_some_and(|mut player| player.may_break(ground));
        if let Some(dirt) = dirt.filter(|_| is_allowed) {
            let _ = level.set_block(ground, dirt);
        }
    }

    fn settled(&mut self, level: &mut Control<'_, Self>, changed: &[[i32; 3]]) {
        for [x, y, z] in changed.iter().copied() {
            free_stems(level, [x, y, z]);
            loosen_around(level, [x, y, z]);
            let ground = [x, y - 1, z];
            let above = level.world().block([x, y, z]);
            let is_covered = above.is_some_and(|above| level.is_full_block(above));
            let is_soft = matches!(level.terrain().name_at(ground), Some(FARMLAND | GRASS_PATH));
            if is_covered
                && is_soft
                && let Some(dirt) = level.block(DIRT)
            {
                let _ = level.set_block(ground, dirt);
            }
        }
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        for (position, block) in level.random_blocks(PICKS_PER_SUB_CHUNK, &self.growing) {
            let Some(name) = level.terrain().name_of(block) else {
                continue;
            };
            if is_leaves(name) {
                wither(level, position, block);
                continue;
            }
            if name == FARMLAND {
                dampen(level, position, block);
                continue;
            }
            let name = name.to_owned();
            if STALKS.contains(&name.as_str()) {
                grow_stalk(level, position, block, &name);
                continue;
            }
            if is_sapling(&name) {
                if level.roll() < SAPLING_CHANCE && is_bright(level, position) {
                    grow_sapling(level, position, block);
                }
                continue;
            }
            let (property, ripe, chance) = match name.as_str() {
                WART => (AGE, RIPE_WART, WART_CHANCE),
                BUSH => (GROWTH, RIPE_BUSH, BUSH_CHANCE),
                _ => (GROWTH, FULLY_GROWN, growth_chance(level, position, &name)),
            };
            if is_stem(&name) && level.block_property(block, GROWTH) == Some(FULLY_GROWN) {
                if level.roll() < chance && is_bright(level, position) {
                    bear_fruit(level, position, block);
                }
                continue;
            }
            let grown = level
                .block_property(block, property)
                .filter(|stage| *stage < ripe)
                .and_then(|stage| level.with_block_property(block, property, stage + 1));
            if let Some(grown) = grown
                && level.roll() < chance
                && (name == WART || is_bright(level, position))
            {
                let _ = level.set_block(position, grown);
            }
        }
    }
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn center(position: [i32; 3]) -> [f32; 3] {
    position.map(|axis| axis as f32 + 0.5)
}

fn work(level: &mut Control<'_, Plants>, id: PlayerId, position: [i32; 3], face: u8) {
    let shared: &Level = level;
    let Some(tool) = shared.player(id).and_then(|session| {
        let is_able = matches!(session.game_mode(), GameMode::Survival | GameMode::Creative)
            && session.is_alive();
        let held = session.inventory().held().filter(|_| is_able)?;
        shared.item_name(held)
    }) else {
        return;
    };
    if tool == BONE_MEAL {
        fertilize(level, id, position);
        return;
    }
    let kind = tool.rsplit_once('_').map_or(tool, |(_, kind)| kind);
    let Some((worked, sound)) = worked(shared, position, face, kind) else {
        return;
    };
    let is_allowed = level
        .player(id)
        .is_some_and(|mut player| player.may_break(position) && player.may_place(position, worked));
    if is_allowed && level.set_block(position, worked).is_ok() {
        level.play_sound(&Sound::new(sound), center(position));
        if let Some(mut player) = level.player(id) {
            player.damage_held(1);
        }
    }
}

fn worked(level: &Level, position: [i32; 3], face: u8, tool: &str) -> Option<(u32, &'static str)> {
    let block = level.world().block(position)?;
    let name = level.terrain().name_of(block)?.strip_prefix("minecraft:")?;
    if tool == "axe" {
        let stripped = level.with_name(block, &format!("minecraft:stripped_{name}"))?;
        return Some((stripped, STRIPPING_SOUND));
    }
    let (worked, sound) = match (tool, name) {
        ("hoe", "dirt" | "grass_block" | "grass_path") => (FARMLAND, TILLING_SOUND),
        ("hoe", "coarse_dirt") => (DIRT, TILLING_SOUND),
        ("shovel", "dirt" | "grass_block" | "coarse_dirt" | "podzol" | "mycelium") => {
            (GRASS_PATH, PATH_SOUND)
        }
        _ => return None,
    };
    let [x, y, z] = position;
    let is_open = level.world().block([x, y + 1, z]) == Some(level.world().air());
    let worked = level.block(worked)?;
    (is_open && face != FACE_DOWN).then_some((worked, sound))
}

fn dampen(level: &mut Control<'_, Plants>, position: [i32; 3], block: u32) {
    let Some(moisture) = level.block_property(block, MOISTURE) else {
        return;
    };
    let is_rained_on = level.weather() != Weather::Clear && sees_sky(level, position);
    let is_wet = if is_rained_on {
        Some(true)
    } else {
        finds_water(level, position)
    };
    let next = match is_wet {
        Some(true) => WET,
        Some(false) => moisture - 1,
        None => return,
    };
    let [x, y, z] = position;
    let above = level.terrain().name_at([x, y + 1, z]);
    let has_crop = above.is_some_and(|above| CROPS.contains(&above) || is_stem(above));
    let changed = if next >= 0 {
        level.with_block_property(block, MOISTURE, next)
    } else {
        level.block(DIRT).filter(|_| !has_crop)
    };
    if let Some(changed) = changed.filter(|changed| *changed != block) {
        let _ = level.set_block(position, changed);
    }
}

fn is_stem(name: &str) -> bool {
    fruit_of(name).is_some()
}

fn fruit_of(name: &str) -> Option<&'static str> {
    match name {
        "minecraft:melon_stem" => Some("minecraft:melon_block"),
        "minecraft:pumpkin_stem" => Some("minecraft:pumpkin"),
        _ => None,
    }
}

fn bear_fruit(level: &mut Control<'_, Plants>, [x, y, z]: [i32; 3], stem: u32) {
    let side = pick(level, FRUIT_SIDES.len());
    let terrain = level.terrain();
    let Some(fruit) = terrain.name_of(stem).and_then(fruit_of) else {
        return;
    };
    let beside = |(_, side_x, side_z): (i32, i32, i32)| [x + side_x, y, z + side_z];
    let has_fruit = |side: &(i32, i32, i32)| terrain.name_at(beside(*side)) == Some(fruit);
    if FRUIT_SIDES.iter().any(has_fruit) {
        return;
    }
    let (face, ..) = FRUIT_SIDES[side];
    let place = beside(FRUIT_SIDES[side]);
    let is_free = level.world().block(place) == Some(level.world().air());
    let ground = terrain.name_at([place[0], y - 1, place[2]]);
    let is_soil = ground.is_some_and(|ground| FRUIT_GROUND.contains(&ground));
    let turned = level.with_block_property(stem, FACING, face);
    if let Some((fruit, turned)) = level.block(fruit).zip(turned)
        && is_free
        && is_soil
    {
        let _ = level.set_blocks(&[(place, fruit), ([x, y, z], turned)]);
    }
}

fn free_stems(level: &mut Control<'_, Plants>, [x, y, z]: [i32; 3]) {
    for (face, side_x, side_z) in FRUIT_SIDES {
        let place = [x - side_x, y, z - side_z];
        let terrain = level.terrain();
        let Some(stem) = terrain.block(place) else {
            continue;
        };
        let fruit = terrain.name_of(stem).and_then(fruit_of);
        let is_picked = fruit.is_some() && terrain.name_at([x, y, z]) != fruit;
        if is_picked
            && level.block_property(stem, FACING) == Some(face)
            && let Some(freed) = level.with_block_property(stem, FACING, 0)
        {
            let _ = level.set_block(place, freed);
        }
    }
}

fn finds_water(level: &Level, [x, y, z]: [i32; 3]) -> Option<bool> {
    let (world, terrain) = (level.world(), level.terrain());
    let mut is_known = true;
    for height in [y, y + 1] {
        for side_x in -WATER_REACH..=WATER_REACH {
            for side_z in -WATER_REACH..=WATER_REACH {
                let place = [x + side_x, height, z + side_z];
                let block = world.block(place);
                is_known &= block.is_some();
                let layers = [block, world.second_layer(place)];
                let mut names = layers
                    .into_iter()
                    .flatten()
                    .filter_map(|block| terrain.name_of(block));
                if names.any(|name| matches!(name, "minecraft:water" | "minecraft:flowing_water")) {
                    return Some(true);
                }
            }
        }
    }
    is_known.then_some(false)
}

fn grow_sapling(level: &mut Control<'_, Plants>, position: [i32; 3], sapling: u32) {
    let is_young = level.block_property(sapling, trees::AGE) == Some(0);
    let older = level.with_block_property(sapling, trees::AGE, 1);
    let changes = if is_young {
        older.map(|older| vec![(position, older)])
    } else {
        tree(level, position)
    };
    if let Some(changes) = changes {
        let _ = level.set_blocks(&changes);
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
