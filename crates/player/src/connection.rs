use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, CollisionShapes};

use crate::placement::{Direction, integer, text};
use crate::support::{Area, Base, covers, is_set};

const CARDINAL_DIRECTION: &str = "minecraft:cardinal_direction";
const STAIRS_DIRECTION: &str = "weirdo_direction";
const STAIRS_CORNER: &str = "minecraft:corner";
const UPSIDE_DOWN: &str = "upside_down_bit";
const WALL_POST: &str = "wall_post_bit";
const IN_WALL: &str = "in_wall_bit";
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;
const POST: [Area; 1] = [([0.4375, 0.4375], [0.5625, 0.5625])];
const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

type States = BTreeMap<String, NbtTag>;

struct Surroundings<'a> {
    palette: &'a BlockPalette,
    shapes: &'a CollisionShapes,
    neighbour: &'a dyn Fn(u8) -> Option<u32>,
}

impl<'a> Surroundings<'a> {
    fn at(&self, face: u8) -> Option<Base<'a>> {
        Base::of(self.palette, self.shapes, (self.neighbour)(face)?)
    }
}

#[must_use]
pub fn connected_block(
    palette: &BlockPalette,
    shapes: &CollisionShapes,
    block: u32,
    neighbour: &dyn Fn(u8) -> Option<u32>,
) -> u32 {
    let Some((state, shaped)) = palette
        .state(block)
        .and_then(|state| Some((state, Base::of(palette, shapes, block)?)))
    else {
        return block;
    };
    let around = Surroundings {
        palette,
        shapes,
        neighbour,
    };
    let mut states = state.states.clone();
    if is_wall(&shaped) {
        connect_wall(&around, &mut states);
    } else if is_fence(&shaped) || is_pane(&shaped) {
        connect_sides(&shaped, &around, &mut states);
    } else if shaped.states.contains_key(STAIRS_CORNER) {
        turn_corner(&shaped, &around, &mut states);
    } else if is_gate(&shaped) {
        lower_gate(&shaped, &around, &mut states);
    } else {
        return block;
    }
    if states == state.states {
        return block;
    }
    palette.hash(&state.name, &states).unwrap_or(block)
}

fn connect_sides(block: &Base<'_>, around: &Surroundings<'_>, states: &mut States) {
    for side in SIDES {
        let Some(beside) = around.at(side.face()) else {
            continue;
        };
        let is_kin = if is_fence(block) {
            (is_fence(&beside) && is_wooden(block) == is_wooden(&beside))
                || is_aligned_gate(&beside, side)
        } else {
            is_pane(&beside) || is_wall(&beside)
        };
        states.insert(
            format!("minecraft:connection_{}", side.name()),
            NbtTag::Byte(i8::from(is_kin || holds_connection(&beside, side))),
        );
    }
}

fn connect_wall(around: &Surroundings<'_>, states: &mut States) {
    let above = around.at(FACE_UP);
    let is_covered = |area: Area| {
        above
            .as_ref()
            .is_some_and(|above| covers(above.boxes, FACE_DOWN, &[area]))
    };
    let heights = SIDES.map(|side| {
        let key = format!("wall_connection_type_{}", side.name());
        if let Some(beside) = around.at(side.face()) {
            let connects = is_wall(&beside)
                || is_pane(&beside)
                || is_aligned_gate(&beside, side)
                || holds_connection(&beside, side);
            let height = match (connects, is_covered(arm(side))) {
                (false, _) => "none",
                (true, false) => "short",
                (true, true) => "tall",
            };
            states.insert(key.clone(), text(height));
        }
        match states.get(&key).and_then(NbtTag::as_str) {
            Some("tall") => 2,
            Some("short") => 1,
            _ => 0,
        }
    });
    let [north, east, south, west] = heights;
    let is_straight = (north == 0) == (south == 0) && (east == 0) == (west == 0);
    let is_alone = heights == [0; 4];
    let is_tall_line = (north == 2 && south == 2) || (east == 2 && west == 2);
    let has_post = !is_straight
        || is_alone
        || above
            .as_ref()
            .is_some_and(|above| is_wall(above) && is_set(above.states, WALL_POST))
        || (!is_tall_line && (above.as_ref().is_some_and(raises_post) || is_covered(POST[0])));
    states.insert(WALL_POST.to_owned(), NbtTag::Byte(i8::from(has_post)));
}

fn turn_corner(stairs: &Base<'_>, around: &Surroundings<'_>, states: &mut States) {
    let Some(facing) = stairs_facing(stairs) else {
        return;
    };
    let sides = [
        facing,
        facing.opposite(),
        facing.clockwise(),
        facing.clockwise().opposite(),
    ];
    if sides
        .iter()
        .any(|side| (around.neighbour)(side.face()).is_none())
    {
        return;
    }
    let stairs_at = |side: Direction| {
        around
            .at(side.face())
            .filter(|beside| {
                is_set(beside.states, UPSIDE_DOWN) == is_set(stairs.states, UPSIDE_DOWN)
            })
            .and_then(|beside| stairs_facing(&beside))
    };
    let turns = |other: Direction, open: Direction| {
        other != facing && other != facing.opposite() && stairs_at(open) != Some(facing)
    };
    let left = facing.clockwise().opposite();
    let corner = match (stairs_at(facing), stairs_at(facing.opposite())) {
        (Some(front), _) if turns(front, front.opposite()) => {
            if front == left {
                "outer_left"
            } else {
                "outer_right"
            }
        }
        (_, Some(back)) if turns(back, back) => {
            if back == left {
                "inner_left"
            } else {
                "inner_right"
            }
        }
        _ => "none",
    };
    states.insert(STAIRS_CORNER.to_owned(), text(corner));
}

fn lower_gate(gate: &Base<'_>, around: &Surroundings<'_>, states: &mut States) {
    let Some(facing) = gate_facing(gate) else {
        return;
    };
    let side = facing.clockwise();
    let (Some(right), Some(left)) = (around.at(side.face()), around.at(side.opposite().face()))
    else {
        return;
    };
    states.insert(
        IN_WALL.to_owned(),
        NbtTag::Byte(i8::from(is_wall(&left) || is_wall(&right))),
    );
}

fn arm(side: Direction) -> Area {
    match side {
        Direction::North => ([0.4375, 0.0], [0.5625, 0.5625]),
        Direction::South => ([0.4375, 0.4375], [0.5625, 1.0]),
        Direction::West => ([0.0, 0.4375], [0.5625, 0.5625]),
        Direction::East => ([0.4375, 0.4375], [1.0, 0.5625]),
    }
}

fn holds_connection(beside: &Base<'_>, side: Direction) -> bool {
    let refuses = matches!(
        beside.name,
        "barrier" | "pumpkin" | "carved_pumpkin" | "lit_pumpkin" | "melon_block"
    ) || beside.name.ends_with("shulker_box");
    !refuses && beside.is_whole(side.opposite().face())
}

fn raises_post(above: &Base<'_>) -> bool {
    above.name == "cactus_flower"
        || above.name == "trip_wire"
        || above.name.ends_with("_pressure_plate")
        || above.states.contains_key("torch_facing_direction")
        || (above.name.ends_with("sign") && !above.name.ends_with("hanging_sign"))
        || above.name.ends_with("_banner")
}

fn is_wall(block: &Base<'_>) -> bool {
    block.states.contains_key(WALL_POST)
}

fn is_fence(block: &Base<'_>) -> bool {
    block.name.ends_with("_fence")
}

fn is_wooden(fence: &Base<'_>) -> bool {
    fence.name != "nether_brick_fence"
}

fn is_pane(block: &Base<'_>) -> bool {
    block.name.ends_with("glass_pane") || block.name.ends_with("_bars")
}

fn is_gate(block: &Base<'_>) -> bool {
    block.states.contains_key(IN_WALL)
}

fn gate_facing(gate: &Base<'_>) -> Option<Direction> {
    let name = gate.states.get(CARDINAL_DIRECTION)?.as_str()?;
    SIDES.into_iter().find(|side| side.name() == name)
}

fn is_aligned_gate(block: &Base<'_>, side: Direction) -> bool {
    is_gate(block)
        && gate_facing(block).is_some_and(|facing| {
            facing == side.clockwise() || facing == side.clockwise().opposite()
        })
}

fn stairs_facing(block: &Base<'_>) -> Option<Direction> {
    match block.states.get(STAIRS_DIRECTION).and_then(integer)? {
        0 => Some(Direction::East),
        1 => Some(Direction::West),
        2 => Some(Direction::South),
        3 => Some(Direction::North),
        _ => None,
    }
}
