use xo_player::{Click, Control, Level, Module, PlayerId, Sound};
use xo_protocol::GameMode;
use xo_world::BlockSet;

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
const DIRT: &str = "minecraft:dirt";
const WET: i32 = 7;
const WATER_REACH: i32 = 4;
const FACE_DOWN: u8 = 0;
const TILLING_SOUND: &str = "use.gravel";

#[derive(Default)]
pub struct Plants {
    growing: BlockSet,
    farmland: BlockSet,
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
        self.farmland = level.blocks_named(|name| name == FARMLAND);
    }

    fn clicked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, click: Click) {
        if let Some(position) = click.block.filter(|_| click.face != FACE_DOWN) {
            till(level, id, position);
        }
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        for (position, block) in level.random_blocks(PICKS_PER_SUB_CHUNK, &self.farmland) {
            dampen(level, position, block);
        }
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

#[allow(clippy::cast_precision_loss)]
fn till(level: &mut Control<'_, Plants>, id: PlayerId, position: [i32; 3]) {
    let shared: &Level = level;
    let has_hoe = shared.player(id).is_some_and(|session| {
        let held = session.inventory().held();
        let name = held.and_then(|held| shared.item_name(held));
        matches!(session.game_mode(), GameMode::Survival | GameMode::Creative)
            && session.is_alive()
            && name.is_some_and(|name| name.ends_with("_hoe"))
    });
    let tilled = match level.terrain().name_at(position) {
        Some(DIRT | "minecraft:grass_block" | "minecraft:grass_path") => FARMLAND,
        Some("minecraft:coarse_dirt") => DIRT,
        _ => return,
    };
    let [x, y, z] = position;
    let is_open = level.world().block([x, y + 1, z]) == Some(level.world().air());
    let Some(tilled) = level.block(tilled).filter(|_| has_hoe && is_open) else {
        return;
    };
    let is_allowed = level
        .player(id)
        .is_some_and(|mut player| player.may_break(position) && player.may_place(position, tilled));
    if is_allowed && level.set_block(position, tilled).is_ok() {
        level.play_sound(
            &Sound::new(TILLING_SOUND),
            position.map(|axis| axis as f32 + 0.5),
        );
        if let Some(mut player) = level.player(id) {
            player.damage_held(1);
        }
    }
}

fn dampen(level: &mut Control<'_, Plants>, position: [i32; 3], block: u32) {
    let Some(moisture) = level.block_property(block, MOISTURE) else {
        return;
    };
    let next = match finds_water(level, position) {
        Some(true) => WET,
        Some(false) => moisture - 1,
        None => return,
    };
    let [x, y, z] = position;
    let above = level.terrain().name_at([x, y + 1, z]);
    let has_crop = above.is_some_and(|above| CROPS.contains(&above) || above.ends_with("_stem"));
    let changed = if next >= 0 {
        level.with_block_property(block, MOISTURE, next)
    } else {
        level.block(DIRT).filter(|_| !has_crop)
    };
    if let Some(changed) = changed.filter(|changed| *changed != block) {
        let _ = level.set_block(position, changed);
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
