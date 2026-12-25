use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, CollisionShapes};
use xo_world::World;

use crate::level::PlayerId;
use crate::placement::{Direction, integer, other_half_of_bed};
use crate::session::neighbour;

pub(crate) const BED: &str = "minecraft:bed";
pub(crate) const SLEEPING_HEIGHT: f32 = 0.5625;

const HEAD_PIECE: &str = "head_piece_bit";
const DIRECTION: &str = "direction";
const FACE_DOWN: u8 = 0;
const FACE_UP: u8 = 1;
const HARMFUL_BLOCKS: [&str; 6] = [
    "minecraft:lava",
    "minecraft:flowing_lava",
    "minecraft:fire",
    "minecraft:soul_fire",
    "minecraft:powder_snow",
    "minecraft:sweet_berry_bush",
];
const HARMFUL_FLOORS: [&str; 4] = [
    "minecraft:magma",
    "minecraft:cactus",
    "minecraft:campfire",
    "minecraft:soul_campfire",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bed {
    pub head: [i32; 3],
    pub foot: [i32; 3],
    pub is_blocked: bool,
    pub sleeper: Option<PlayerId>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Bedroom<'a> {
    pub(crate) world: &'a World,
    pub(crate) palette: &'a BlockPalette,
    pub(crate) shapes: &'a CollisionShapes,
}

impl Bedroom<'_> {
    pub(crate) fn bed(&self, position: [i32; 3]) -> Option<Bed> {
        let state = self.palette.state(self.world.block(position)?)?;
        if state.name != BED {
            return None;
        }
        let other = other_half_of_bed(self.palette, self.world, position)?;
        let is_head = state.states.get(HEAD_PIECE).and_then(integer) == Some(1);
        let (head, foot) = if is_head {
            (position, other)
        } else {
            (other, position)
        };
        Some(Bed {
            head,
            foot,
            is_blocked: [head, foot]
                .into_iter()
                .any(|half| !self.is_free_above(half)),
            sleeper: None,
        })
    }

    pub(crate) fn place_beside(&self, bed: Bed) -> Option<[f32; 3]> {
        let on_top = || (!bed.is_blocked).then(|| lying_on(bed.head));
        [0, -1, 1]
            .into_iter()
            .flat_map(|rise| [bed.head, bed.foot].map(|half| (half, rise)))
            .flat_map(|(half, rise)| around(half).map(move |[x, z]| [x, half[1] + rise, z]))
            .find_map(|cell| self.standing_place(cell))
            .or_else(on_top)
    }

    #[allow(clippy::cast_precision_loss)]
    fn standing_place(&self, cell: [i32; 3]) -> Option<[f32; 3]> {
        if !self.is_free(cell) || !self.is_free_above(cell) {
            return None;
        }
        let below = neighbour(cell, FACE_DOWN)?;
        let floor = self.world.block(below)?;
        if HARMFUL_FLOORS.contains(&self.name(floor)?) {
            return None;
        }
        let boxes = self.shapes.boxes(floor).iter();
        let top = boxes.map(|shape| shape.max[1]).fold(0.0, f32::max);
        let [x, y, z] = cell.map(|axis| axis as f32);
        (top > 0.0 && top <= 1.0).then_some([x + 0.5, y - 1.0 + top, z + 0.5])
    }

    fn is_free_above(&self, position: [i32; 3]) -> bool {
        neighbour(position, FACE_UP).is_some_and(|above| self.is_free(above))
    }

    fn is_free(&self, position: [i32; 3]) -> bool {
        self.world.block(position).is_some_and(|block| {
            self.shapes.boxes(block).is_empty()
                && self
                    .name(block)
                    .is_some_and(|name| !HARMFUL_BLOCKS.contains(&name))
        })
    }

    fn name(&self, block: u32) -> Option<&str> {
        self.palette.state(block).map(|state| state.name.as_str())
    }
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn lying_on(head: [i32; 3]) -> [f32; 3] {
    let [x, y, z] = head.map(|axis| axis as f32);
    [x + 0.5, y + SLEEPING_HEIGHT, z + 0.5]
}

pub(crate) fn bed_data(colour: u32) -> NbtTag {
    let colour = i8::try_from(colour).ok().filter(|colour| *colour < 16);
    NbtTag::Compound(
        [
            ("id".to_owned(), NbtTag::String("Bed".to_owned())),
            ("color".to_owned(), NbtTag::Byte(colour.unwrap_or_default())),
        ]
        .into(),
    )
}

pub(crate) fn head_of_bed(palette: &BlockPalette, foot: u32) -> Option<(u8, u32)> {
    let state = palette.state(foot).filter(|state| state.name == BED)?;
    let side = Direction::from_quarter(state.states.get(DIRECTION).and_then(integer)?)?;
    let mut states = state.states.clone();
    states.insert(HEAD_PIECE.to_owned(), NbtTag::Byte(1));
    Some((side.face(), palette.hash(BED, &states)?))
}

fn around([x, _, z]: [i32; 3]) -> impl Iterator<Item = [i32; 2]> {
    let sides = [
        [0, 1],
        [0, -1],
        [1, 0],
        [-1, 0],
        [1, 1],
        [1, -1],
        [-1, 1],
        [-1, -1],
    ];
    sides
        .into_iter()
        .filter_map(move |[dx, dz]| Some([x.checked_add(dx)?, z.checked_add(dz)?]))
}
