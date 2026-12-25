use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{AddPainting, GamePacket};
use xo_world::{World, column_position};

use crate::level::{Moving, chunk_of};
use crate::placement::{Direction, integer, opposite_face};
use crate::session::neighbour;

pub const FIRST_PAINTING_ID: u64 = 1 << 45;
pub const MAX_PAINTINGS_PER_CHUNK: usize = 64;

const KIND: &str = "minecraft:painting";
const IDENTIFIER: &str = "identifier";
const MOTIVE: &str = "Motive";
const DIRECTION: &str = "Direction";
const POSITION: &str = "Pos";
const TILE: [&str; 3] = ["TileX", "TileY", "TileZ"];
const HALF_THICKNESS: f32 = 1.0 / 32.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Motive {
    pub name: &'static str,
    pub width: u8,
    pub height: u8,
}

pub const MOTIVES: [Motive; 51] = [
    motive("Alban", 1, 1),
    motive("Aztec", 1, 1),
    motive("Aztec2", 1, 1),
    motive("Bomb", 1, 1),
    motive("Kebab", 1, 1),
    motive("meditative", 1, 1),
    motive("Plant", 1, 1),
    motive("Wasteland", 1, 1),
    motive("Graham", 1, 2),
    motive("prairie_ride", 1, 2),
    motive("Wanderer", 1, 2),
    motive("Courbet", 2, 1),
    motive("Creebet", 2, 1),
    motive("Pool", 2, 1),
    motive("Sea", 2, 1),
    motive("Sunset", 2, 1),
    motive("baroque", 2, 2),
    motive("Bust", 2, 2),
    motive("Earth", 2, 2),
    motive("Fire", 2, 2),
    motive("humble", 2, 2),
    motive("Match", 2, 2),
    motive("SkullAndRoses", 2, 2),
    motive("Stage", 2, 2),
    motive("Void", 2, 2),
    motive("Water", 2, 2),
    motive("Wind", 2, 2),
    motive("Wither", 2, 2),
    motive("bouquet", 3, 3),
    motive("cavebird", 3, 3),
    motive("cotan", 3, 3),
    motive("dennis", 3, 3),
    motive("endboss", 3, 3),
    motive("fern", 3, 3),
    motive("owlemons", 3, 3),
    motive("sunflowers", 3, 3),
    motive("tides", 3, 3),
    motive("backyard", 3, 4),
    motive("pond", 3, 4),
    motive("changing", 4, 2),
    motive("Fighters", 4, 2),
    motive("finding", 4, 2),
    motive("lowmist", 4, 2),
    motive("passage", 4, 2),
    motive("DonkeyKong", 4, 3),
    motive("Skeleton", 4, 3),
    motive("BurningSkull", 4, 4),
    motive("orb", 4, 4),
    motive("Pigscene", 4, 4),
    motive("Pointer", 4, 4),
    motive("unpacked", 4, 4),
];

const fn motive(name: &'static str, width: u8, height: u8) -> Motive {
    Motive {
        name,
        width,
        height,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Painting {
    pub motive: Motive,
    pub corner: [i32; 3],
    pub face: u8,
}

impl Painting {
    pub(crate) fn around(position: [i32; 3], face: u8, motive: Motive) -> Option<Self> {
        let left = Direction::from_face(face)?.clockwise().opposite();
        let (step_x, step_z) = left.step();
        let is_backwards = step_x + step_z < 0;
        let width = i32::from(motive.width);
        let before = (width - 1) / 2;
        let ahead = width - 1 - before;
        let to_low = if is_backwards { ahead } else { before };
        let [x, y, z] = position;
        let corner = [
            x.checked_sub(to_low * step_x.abs())?,
            y.checked_sub((i32::from(motive.height) - 1) / 2)?,
            z.checked_sub(to_low * step_z.abs())?,
        ];
        let farthest = i32::MAX - i32::from(u8::MAX);
        let is_inside = corner.iter().all(|axis| axis.abs() < farthest);
        is_inside.then_some(Self {
            motive,
            corner,
            face,
        })
    }

    pub fn cells(&self) -> impl Iterator<Item = [i32; 3]> + use<> {
        let [x, y, z] = self.corner;
        let runs_along_x = matches!(self.face, 2 | 3);
        let (width, height) = (i32::from(self.motive.width), i32::from(self.motive.height));
        (0..width).flat_map(move |along| {
            (0..height).map(move |rise| {
                if runs_along_x {
                    [x + along, y + rise, z]
                } else {
                    [x, y + rise, z + along]
                }
            })
        })
    }

    pub(crate) fn wall(&self) -> impl Iterator<Item = [i32; 3]> + use<> {
        let behind = opposite_face(self.face);
        self.cells().filter_map(move |cell| neighbour(cell, behind))
    }

    #[allow(clippy::cast_precision_loss)]
    fn centre(&self) -> [f32; 3] {
        let [x, y, z] = self.corner.map(|axis| axis as f32);
        let half_width = f32::from(self.motive.width) / 2.0;
        let height = y + f32::from(self.motive.height) / 2.0;
        let near = HALF_THICKNESS;
        let far = 1.0 - HALF_THICKNESS;
        match self.face {
            2 => [x + half_width, height, z + far],
            3 => [x + half_width, height, z + near],
            4 => [x + far, height, z + half_width],
            _ => [x + near, height, z + half_width],
        }
    }

    pub(crate) fn distance_from(&self, place: [f32; 3]) -> f32 {
        let centre = self.centre();
        let half_width = f32::from(self.motive.width) / 2.0;
        let half = match self.face {
            2 | 3 => [half_width, HALF_THICKNESS],
            _ => [HALF_THICKNESS, half_width],
        };
        let half = [half[0], f32::from(self.motive.height) / 2.0, half[1]];
        let gaps = (0..3).map(|axis| ((place[axis] - centre[axis]).abs() - half[axis]).max(0.0));
        gaps.map(|gap| gap * gap).sum::<f32>().sqrt()
    }

    pub(crate) fn chunk(&self) -> [i32; 2] {
        chunk_of(self.centre())
    }

    fn chunks(&self) -> BTreeSet<[i32; 2]> {
        self.cells()
            .chain(self.wall())
            .map(column_position)
            .collect()
    }

    fn quarter(&self) -> i32 {
        Direction::from_face(self.face).map_or(0, Direction::quarter)
    }

    fn to_entity(self) -> NbtTag {
        let position = self.centre().map(NbtTag::Float).to_vec();
        let direction = i8::try_from(self.quarter()).unwrap_or_default();
        let fields = [
            (IDENTIFIER, NbtTag::String(KIND.to_owned())),
            (MOTIVE, NbtTag::String(self.motive.name.to_owned())),
            (DIRECTION, NbtTag::Byte(direction)),
            (POSITION, NbtTag::List(position)),
        ];
        let tile = TILE.into_iter().zip(self.corner.map(NbtTag::Int));
        let fields = fields.into_iter().chain(tile);
        NbtTag::Compound(
            fields
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        )
    }

    #[allow(clippy::cast_possible_truncation)]
    fn from_entity(entity: &NbtTag) -> Option<Self> {
        if entity.get(IDENTIFIER).and_then(NbtTag::as_str) != Some(KIND) {
            return None;
        }
        let name = entity.get(MOTIVE).and_then(NbtTag::as_str)?;
        let mut motives = MOTIVES.into_iter();
        let motive = motives.find(|motive| motive.name.eq_ignore_ascii_case(name))?;
        let quarter = entity.get(DIRECTION).and_then(integer)?;
        let face = Direction::from_quarter(quarter)?.face();
        let mut centre = [0.0; 3];
        let stored = entity.get(POSITION).and_then(NbtTag::as_list)?;
        if stored.len() != centre.len() {
            return None;
        }
        for (axis, stored) in centre.iter_mut().zip(stored) {
            let NbtTag::Float(value) = stored else {
                return None;
            };
            *axis = Some(*value).filter(|value| value.abs() < 1e9)?;
        }
        let [x, y, z] = centre;
        let half_width = f32::from(motive.width) / 2.0;
        let along = |axis: f32| (axis - half_width).round() as i32;
        let height = (y - f32::from(motive.height) / 2.0).round() as i32;
        let corner = match face {
            2 | 3 => [along(x), height, z.floor() as i32],
            _ => [x.floor() as i32, height, along(z)],
        };
        Some(Self {
            motive,
            corner,
            face,
        })
    }
}

impl Moving for Hung {
    fn position(&self) -> [f32; 3] {
        self.painting.centre()
    }

    fn appearance(&self, id: u64) -> GamePacket {
        GamePacket::AddPainting(AddPainting {
            runtime_id: id,
            position: self.painting.centre(),
            direction: self.painting.quarter(),
            motive: self.painting.motive.name.to_owned(),
        })
    }

    fn movement(&self, _: u64) -> Option<GamePacket> {
        None
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Hung {
    pub(crate) painting: Painting,
    pub(crate) entity: Arc<NbtTag>,
    chunk: [i32; 2],
}

#[derive(Debug, Default)]
pub(crate) struct Paintings {
    all: BTreeMap<u64, Hung>,
    near: BTreeMap<[i32; 2], BTreeSet<u64>>,
    stirred: BTreeSet<u64>,
    gone: Vec<u64>,
    has_new: bool,
    last: u64,
}

impl Paintings {
    pub(crate) fn get(&self, id: u64) -> Option<&Painting> {
        self.all.get(&id).map(|hung| &hung.painting)
    }

    pub(crate) fn all(&self) -> &BTreeMap<u64, Hung> {
        &self.all
    }

    pub(crate) fn load(&mut self, world: &World, chunk: [i32; 2]) {
        if !world.is_editable(chunk) {
            return;
        }
        for entity in world.entities(chunk) {
            let painting = Painting::from_entity(entity);
            if let Some(painting) = painting.filter(|painting| painting.chunk() == chunk) {
                self.add(painting, Arc::clone(entity));
            }
        }
    }

    pub(crate) fn hang(&mut self, painting: Painting) -> (u64, Arc<NbtTag>) {
        let entity = Arc::new(painting.to_entity());
        (self.add(painting, Arc::clone(&entity)), entity)
    }

    fn add(&mut self, painting: Painting, entity: Arc<NbtTag>) -> u64 {
        let id = FIRST_PAINTING_ID + self.last;
        self.last += 1;
        self.has_new = true;
        for chunk in painting.chunks() {
            self.near.entry(chunk).or_default().insert(id);
        }
        let hung = Hung {
            painting,
            entity,
            chunk: painting.chunk(),
        };
        self.all.insert(id, hung);
        id
    }

    pub(crate) fn remove(&mut self, id: u64) -> Option<Hung> {
        let hung = self.all.remove(&id)?;
        for chunk in hung.painting.chunks() {
            if let Some(near) = self.near.get_mut(&chunk) {
                near.remove(&id);
                if near.is_empty() {
                    self.near.remove(&chunk);
                }
            }
        }
        self.stirred.remove(&id);
        self.gone.push(id);
        Some(hung)
    }

    pub(crate) fn has_room(&self, chunk: [i32; 2]) -> bool {
        self.near_to(chunk)
            .filter(|(_, hung)| hung.chunk == chunk)
            .count()
            < MAX_PAINTINGS_PER_CHUNK
    }

    pub(crate) fn covers(&self, cell: [i32; 3]) -> bool {
        self.near_to(column_position(cell))
            .any(|(_, hung)| hung.painting.cells().any(|covered| covered == cell))
    }

    fn near_to(&self, chunk: [i32; 2]) -> impl Iterator<Item = (u64, &Hung)> {
        let ids = self.near.get(&chunk).into_iter().flatten();
        ids.filter_map(|id| Some((*id, self.all.get(id)?)))
    }

    pub(crate) fn stir(&mut self, position: [i32; 3]) {
        if self.all.is_empty() {
            return;
        }
        let touched: Vec<u64> = self
            .near_to(column_position(position))
            .filter(|(_, hung)| {
                let mut places = hung.painting.cells().chain(hung.painting.wall());
                places.any(|place| place == position)
            })
            .map(|(id, _)| id)
            .collect();
        self.stirred.extend(touched);
    }

    pub(crate) fn take_stirred(&mut self) -> BTreeSet<u64> {
        std::mem::take(&mut self.stirred)
    }

    pub(crate) fn has_changed(&self) -> bool {
        self.has_new || !self.gone.is_empty()
    }

    pub(crate) fn take_gone(&mut self) -> Vec<u64> {
        self.has_new = false;
        std::mem::take(&mut self.gone)
    }

    pub(crate) fn forget_unloaded(&mut self, world: &World) {
        let all = self.all.iter();
        let unloaded: Vec<u64> = all
            .filter(|(_, hung)| !world.is_loaded(hung.chunk))
            .map(|(id, _)| *id)
            .collect();
        for id in unloaded {
            self.remove(id);
        }
    }
}
