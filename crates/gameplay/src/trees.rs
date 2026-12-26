use xo_player::{Control, Level};

use crate::bone_meal::{Change, pick};
use crate::plants::{DIRT, Plants};
use crate::terrain::Tree;

pub(crate) const AGE: &str = "age_bit";
const POPLAR_COLOURS: [&str; 3] = ["orange_", "red_", "yellow_"];
const CANOPY_REACH: i32 = 3;
const SIDES: [[i32; 2]; 4] = [[0, -1], [0, 1], [-1, 0], [1, 0]];
const SQUARE: [[i32; 2]; 4] = [[0, 0], [1, 0], [0, 1], [1, 1]];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Shape {
    Round(i32),
    Cone,
    Flat,
    Thick,
}

#[derive(Default)]
struct Form {
    logs: Vec<[i32; 3]>,
    leaves: Vec<[i32; 3]>,
}

pub(crate) fn is_sapling(name: &str) -> bool {
    wood_of(name).is_some()
}

fn wood_of(name: &str) -> Option<(&str, Shape)> {
    let wood = name.strip_prefix("minecraft:")?.strip_suffix("_sapling")?;
    let shape = match wood {
        "oak" | "jungle" | "cherry" => Shape::Round(4),
        "birch" => Shape::Round(5),
        "poplar" => Shape::Round(6),
        "spruce" => Shape::Cone,
        "acacia" => Shape::Flat,
        "dark_oak" | "pale_oak" => Shape::Thick,
        _ => return None,
    };
    Some((wood, shape))
}

pub(crate) fn tree(level: &mut Control<'_, Plants>, position: [i32; 3]) -> Option<Vec<Change>> {
    let name = level.terrain().name_at(position)?.to_owned();
    let (wood, shape) = wood_of(&name)?;
    let root = if shape == Shape::Thick {
        corner(level, position, &name)?
    } else {
        position
    };
    let taller = i32::try_from(pick(level, 3)).ok()?;
    let form = match shape {
        Shape::Round(shortest) => straight(root, shortest + taller, false),
        Shape::Cone => straight(root, 6 + taller, true),
        Shape::Flat => bent(root, 3 + taller, SIDES[pick(level, SIDES.len())]),
        Shape::Thick => thick(root, 6 + taller),
    };
    let log = level.block(&format!("{wood}_log"))?;
    let colour = match wood {
        "poplar" => POPLAR_COLOURS[pick(level, POPLAR_COLOURS.len())],
        _ => "",
    };
    let leaves = level.block(&format!("{colour}{wood}_leaves"))?;
    raise(level, &form, [log, leaves], &name)
}

fn raise(
    level: &Level,
    form: &Form,
    [log, leaves]: [u32; 2],
    sapling: &str,
) -> Option<Vec<Change>> {
    let (terrain, air) = (level.terrain(), level.world().air());
    let has_room = form.logs.iter().all(|place| {
        let name = terrain.name_at(*place);
        name == Some(sapling)
            || name.is_some_and(|name| name.ends_with("_leaves"))
            || terrain.is_replaceable(*place)
    });
    let lowest = form.logs.iter().map(|[_, y, _]| *y).min()?;
    let roots = form.logs.iter().filter(|[_, y, _]| *y == lowest);
    let ground = roots.map(|[x, y, z]| [*x, y - 1, *z]);
    let turf = ground.filter(|place| terrain.name_at(*place) == Some("minecraft:grass_block"));
    let dirt = level.block(DIRT)?;
    let logs = form.logs.iter().map(|place| (*place, log));
    let is_open = |place: &&[i32; 3]| level.world().block(**place) == Some(air);
    let is_crown = |place: &&[i32; 3]| is_open(place) && !form.logs.contains(*place);
    let crown = form.leaves.iter().filter(is_crown);
    let changes = turf
        .map(|place| (place, dirt))
        .chain(logs)
        .chain(crown.map(|place| (*place, leaves)));
    has_room.then(|| changes.collect())
}

fn corner(level: &Level, [x, y, z]: [i32; 3], name: &str) -> Option<[i32; 3]> {
    let corners = SQUARE.map(|[side_x, side_z]| [x - side_x, y, z - side_z]);
    corners.into_iter().find(|[x, y, z]| {
        SQUARE.iter().all(|[side_x, side_z]| {
            level.terrain().name_at([x + side_x, *y, z + side_z]) == Some(name)
        })
    })
}

fn straight([x, y, z]: [i32; 3], trunk: i32, is_spruce: bool) -> Form {
    let shape = Tree {
        place: [x.into(), z.into()],
        ground: y - 1,
        trunk,
        is_spruce,
    };
    let around = -CANOPY_REACH..=CANOPY_REACH;
    let cells = (1..=trunk + 1).flat_map(|height| {
        let row = around.clone();
        row.flat_map({
            let around = around.clone();
            move |side_x| around.clone().map(move |side_z| [side_x, height, side_z])
        })
    });
    let has_leaf = |[side_x, height, side_z]: &[i32; 3]| {
        shape.has_leaf([(x + side_x).into(), (z + side_z).into()], *height)
    };
    Form {
        logs: (0..trunk).map(|height| [x, y + height, z]).collect(),
        leaves: cells
            .filter(has_leaf)
            .map(|[side_x, height, side_z]| [x + side_x, y - 1 + height, z + side_z])
            .collect(),
    }
}

fn bent([x, y, z]: [i32; 3], trunk: i32, [side_x, side_z]: [i32; 2]) -> Form {
    let upright = (0..trunk).map(|height| [x, y + height, z]);
    let branch = [1, 2].map(|step| [x + side_x * step, y + trunk + step - 1, z + side_z * step]);
    let [_, tip] = branch;
    let mut leaves = layer(tip, 1, CANOPY_REACH, 5);
    leaves.extend(layer([tip[0], tip[1] + 1, tip[2]], 1, 2, 2));
    Form {
        logs: upright.chain(branch).collect(),
        leaves,
    }
}

fn thick([x, y, z]: [i32; 3], trunk: i32) -> Form {
    let logs = (0..trunk)
        .flat_map(|height| SQUARE.map(|[side_x, side_z]| [x + side_x, y + height, z + side_z]));
    let layers = [(trunk - 2, 2, 4), (trunk - 1, 3, 5), (trunk, 2, 3)];
    let crown = layers
        .into_iter()
        .flat_map(|(height, reach, limit)| layer([x, y + height, z], 2, reach, limit));
    Form {
        logs: logs.collect(),
        leaves: crown.collect(),
    }
}

fn layer([x, y, z]: [i32; 3], width: i32, reach: i32, limit: i32) -> Vec<[i32; 3]> {
    let away = move |side: i32| (-side).max(side - width + 1).max(0);
    let sides = -reach..width + reach;
    sides
        .clone()
        .flat_map(|side_x| sides.clone().map(move |side_z| [side_x, side_z]))
        .filter(|[side_x, side_z]| away(*side_x) + away(*side_z) <= limit)
        .map(|[side_x, side_z]| [x + side_x, y, z + side_z])
        .collect()
}
