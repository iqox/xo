use std::collections::BTreeSet;

use xo_player::{Control, Level};

use crate::plants::Plants;

const LONGEST_BRANCH: usize = 5;
const IS_LOOSE: &str = "update_bit";
const IS_PLACED: &str = "persistent_bit";
pub(crate) const SIDES: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

pub(crate) fn is_leaves(name: &str) -> bool {
    name.contains("leaves")
}

fn is_wood(name: &str) -> bool {
    name.ends_with("_log") || name.ends_with("_wood")
}

pub(crate) fn loosen_around(level: &mut Control<'_, Plants>, position: [i32; 3]) {
    let is_tree = |name| is_leaves(name) || is_wood(name);
    if level.terrain().name_at(position).is_none_or(is_tree) {
        return;
    }
    for place in SIDES.map(|side| beside(position, side)) {
        let Some(leaves) = level.world().block(place) else {
            continue;
        };
        let is_wild = level.terrain().name_of(leaves).is_some_and(is_leaves)
            && level.block_property(leaves, IS_PLACED) == Some(0)
            && level.block_property(leaves, IS_LOOSE) == Some(0);
        let loose = level.with_block_property(leaves, IS_LOOSE, 1);
        if let Some(loose) = loose.filter(|_| is_wild) {
            let _ = level.set_block(place, loose);
        }
    }
}

pub(crate) fn wither(level: &mut Control<'_, Plants>, position: [i32; 3], leaves: u32) {
    let is_loose = level.block_property(leaves, IS_LOOSE) == Some(1)
        && level.block_property(leaves, IS_PLACED) == Some(0);
    let Some(hangs) = is_loose.then(|| hangs_from_wood(level, position)).flatten() else {
        return;
    };
    if hangs {
        if let Some(firm) = level.with_block_property(leaves, IS_LOOSE, 0) {
            let _ = level.set_block(position, firm);
        }
        return;
    }
    let air = level.world().air();
    if level.set_block(position, air).is_ok() {
        for stack in level.block_drops(leaves) {
            level.drop_item(position, stack);
        }
    }
}

fn hangs_from_wood(level: &Level, position: [i32; 3]) -> Option<bool> {
    let mut seen = BTreeSet::from([position]);
    let mut edge = vec![position];
    for _ in 0..LONGEST_BRANCH {
        let mut next = Vec::new();
        for place in edge {
            for place in SIDES.map(|side| beside(place, side)) {
                if !seen.insert(place) {
                    continue;
                }
                let name = level.terrain().name_at(place)?;
                if is_wood(name) {
                    return Some(true);
                }
                if is_leaves(name) {
                    next.push(place);
                }
            }
        }
        edge = next;
    }
    Some(false)
}

pub(crate) fn beside([x, y, z]: [i32; 3], [side_x, side_y, side_z]: [i32; 3]) -> [i32; 3] {
    [x + side_x, y + side_y, z + side_z]
}
