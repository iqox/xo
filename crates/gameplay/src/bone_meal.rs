use xo_player::{Control, Level, Particle, PlayerId, Sound};
use xo_protocol::{GameMode, SOUND_BERRIES_PICKED};

use crate::plants::{Plants, TALLEST_STALK, center};
use crate::trees::tree;

pub(crate) const BONE_MEAL: &str = "minecraft:bone_meal";
const USING_SOUND: &str = "item.bone_meal.use";
const CROPS: [&str; 6] = [
    "minecraft:wheat",
    "minecraft:carrots",
    "minecraft:potatoes",
    "minecraft:beetroot",
    "minecraft:melon_stem",
    "minecraft:pumpkin_stem",
];
const GROWTH: &str = "growth";
const RIPE_CROP: i32 = 7;
const RIPE_BERRIES: i32 = 3;
const TREE_CHANCE: f64 = 0.45;
const SPROUTS: usize = 14;
const SPROUT_SIDES: [i32; 7] = [-3, -2, -1, 0, 1, 2, 3];
const SPROUTING: [&str; 6] = [
    "minecraft:short_grass",
    "minecraft:short_grass",
    "minecraft:short_grass",
    "minecraft:fern",
    "minecraft:dandelion",
    "minecraft:poppy",
];

pub(crate) type Change = ([i32; 3], u32);

pub(crate) fn fertilize(level: &mut Control<'_, Plants>, id: PlayerId, position: [i32; 3]) {
    if let Some((bush, picked)) = ripe_bush(level, position) {
        if plant(level, id, &[(position, picked)]) {
            for berries in level.block_drops(bush) {
                level.drop_item(position, berries);
            }
            level.play_sound(&Sound::new(SOUND_BERRIES_PICKED), center(position));
        }
        return;
    }
    let is_meadow = level.terrain().name_at(position) == Some("minecraft:grass_block");
    let has_grown = if is_meadow {
        sprout(level, id, position)
    } else if let Some(tree) = tree(level, position) {
        if level.roll() < TREE_CHANCE {
            plant(level, id, &tree)
        } else {
            let mut player = level.player(id);
            let mut parts = tree.iter();
            parts.all(|(place, block)| {
                let player = player.as_mut();
                player.is_some_and(|player| player.may_place(*place, *block))
            })
        }
    } else {
        let step = pick(level, 4);
        let changes = grown(level, position, step);
        plant(level, id, &changes)
    };
    if !has_grown {
        return;
    }
    if let Some(mut player) = level.player(id) {
        let mode = player.session().map(|session| session.game_mode());
        if mode == Some(GameMode::Survival) {
            player.take_item(BONE_MEAL, 1);
        }
    }
    let center = center(position);
    level.play_sound(&Sound::new(USING_SOUND), center);
    level.show_effect(&Particle::growth(is_meadow), center);
}

fn ripe_bush(level: &Level, position: [i32; 3]) -> Option<(u32, u32)> {
    let bush = level.world().block(position)?;
    let is_ripe = level.terrain().name_of(bush) == Some("minecraft:sweet_berry_bush")
        && level.block_property(bush, GROWTH) == Some(RIPE_BERRIES);
    let picked = level.with_block_property(bush, GROWTH, 1)?;
    is_ripe.then_some((bush, picked))
}

fn grown(level: &Level, position: [i32; 3], step: usize) -> Vec<Change> {
    let changes = || {
        let block = level.world().block(position)?;
        let name = level.terrain().name_of(block)?;
        let taller = |ripe: i32, step: i32| {
            let stage = level.block_property(block, GROWTH)?;
            let stage = (stage < ripe).then(|| (stage + step).min(ripe))?;
            Some(vec![(
                position,
                level.with_block_property(block, GROWTH, stage)?,
            )])
        };
        match name {
            "minecraft:sweet_berry_bush" => taller(RIPE_BERRIES, 1),
            "minecraft:short_grass" => double(level, position, "minecraft:tall_grass"),
            "minecraft:fern" => double(level, position, "minecraft:large_fern"),
            "minecraft:reeds" => Some(cane(level, position, name)),
            name if CROPS.contains(&name) => taller(RIPE_CROP, i32::try_from(step + 2).ok()?),
            _ => None,
        }
    };
    changes().unwrap_or_default()
}

fn double(level: &Level, [x, y, z]: [i32; 3], name: &str) -> Option<Vec<Change>> {
    let lower = level.block(name)?;
    let upper = level.with_block_property(lower, "upper_block_bit", 1)?;
    let above = [x, y + 1, z];
    is_air(level, above).then(|| vec![([x, y, z], lower), (above, upper)])
}

fn cane(level: &Level, [x, y, z]: [i32; 3], name: &str) -> Vec<Change> {
    let is_cane = |height: &i32| level.terrain().name_at([x, *height, z]) == Some(name);
    let root = (y - TALLEST_STALK..y).rev().take_while(is_cane).last();
    let root = root.unwrap_or(y);
    let Some(cane) = level.block(name) else {
        return Vec::new();
    };
    (root..root + TALLEST_STALK)
        .skip_while(is_cane)
        .map(|height| [x, height, z])
        .take_while(|place| is_air(level, *place))
        .map(|place| (place, cane))
        .collect()
}

fn sprout(level: &mut Control<'_, Plants>, id: PlayerId, [x, y, z]: [i32; 3]) -> bool {
    if !is_air(level, [x, y + 1, z]) {
        return false;
    }
    let mut has_sprouted = false;
    for _ in 0..SPROUTS {
        let [side_x, side_z] = [(); 2].map(|()| SPROUT_SIDES[pick(level, SPROUT_SIDES.len())]);
        let plant_name = SPROUTING[pick(level, SPROUTING.len())];
        let [x, z] = [x + side_x, z + side_z];
        let place = [x, y + 1, z];
        let is_meadow = level.terrain().name_at([x, y, z]) == Some("minecraft:grass_block");
        if let Some(block) = level.block(plant_name)
            && is_meadow
            && is_air(level, place)
        {
            has_sprouted |= plant(level, id, &[(place, block)]);
        }
    }
    has_sprouted
}

fn plant(level: &mut Control<'_, Plants>, id: PlayerId, changes: &[Change]) -> bool {
    let is_allowed = level.player(id).is_some_and(|mut player| {
        let mut changes = changes.iter();
        changes.all(|(place, block)| player.may_place(*place, *block))
    });
    !changes.is_empty() && is_allowed && level.set_blocks(changes).is_ok()
}

fn is_air(level: &Level, position: [i32; 3]) -> bool {
    level.world().block(position) == Some(level.world().air())
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
pub(crate) fn pick(level: &mut Control<'_, Plants>, choices: usize) -> usize {
    ((level.roll() * choices as f64) as usize).min(choices - 1)
}
