use std::collections::BTreeSet;

use xo_player::Level;
use xo_world::MAX_Y;

use crate::hazards::SEE_THROUGH;
use crate::leaves::{SIDES, beside};

const FULL_LIGHT: u8 = 15;
const LIGHT_TO_GROW: u8 = 9;

pub(crate) fn is_bright(level: &Level, position: [i32; 3]) -> bool {
    let mut seen = BTreeSet::from([position]);
    let mut edge = vec![position];
    for needed in LIGHT_TO_GROW..=FULL_LIGHT {
        let mut next = Vec::new();
        for place in edge {
            let Some(name) = level.terrain().name_at(place) else {
                return true;
            };
            if glow(name) >= needed || sees_sky(level, place) {
                return true;
            }
            if !is_opaque(level, place) {
                let around = SIDES.map(|side| beside(place, side));
                next.extend(around.into_iter().filter(|place| seen.insert(*place)));
            }
        }
        edge = next;
    }
    false
}

pub(crate) fn sees_sky(level: &Level, [x, y, z]: [i32; 3]) -> bool {
    (y..=MAX_Y).all(|height| !is_opaque(level, [x, height, z]))
}

fn is_opaque(level: &Level, position: [i32; 3]) -> bool {
    let Some(block) = level.world().block(position) else {
        return false;
    };
    let name = level.terrain().name_of(block).unwrap_or_default();
    level.is_full_block(block) && !SEE_THROUGH.iter().any(|clear| name.contains(clear))
}

fn glow(name: &str) -> u8 {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    match name {
        "torch" | "end_rod" => 14,
        "soul_torch" | "soul_lantern" | "soul_fire" | "soul_campfire" | "crying_obsidian" => 10,
        "beacon" | "campfire" | "conduit" | "fire" | "flowing_lava" | "glowstone" | "lantern"
        | "lava" | "lit_pumpkin" | "lit_redstone_lamp" | "sea_lantern" | "shroomlight" => {
            FULL_LIGHT
        }
        _ if name.ends_with("froglight") => FULL_LIGHT,
        _ if name.ends_with("copper_lantern") => FULL_LIGHT,
        _ if name.starts_with("light_block_") => {
            name.trim_start_matches("light_block_").parse().unwrap_or(0)
        }
        _ => 0,
    }
}
