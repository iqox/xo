use std::collections::BTreeMap;

use bytes::BytesMut;
use thiserror::Error;
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_world::BLOCK_STATE_VERSION;

use crate::level::{EditError, MAX_FILLED_BLOCKS};
use crate::turning::{Turning, turned_states};

pub const MAX_STRUCTURE_PALETTE: usize = 32_768;
pub const MAX_STRUCTURE_BYTES: usize = 32 * 1024 * 1024;

const FORMAT_VERSION: i32 = 1;
const VOID: i32 = -1;
const AXES: [&str; 3] = ["x", "y", "z"];
const PAIR: [&str; 2] = ["pairx", "pairz"];
const PAIR_FIELDS: [&str; 3] = ["pairx", "pairz", "pairlead"];
const SKULL_ROTATION: &str = "Rotation";
const SHULKER_BOX: &str = "ShulkerBox";
const BOX_FACING: &str = "facing";

pub(crate) type States = BTreeMap<String, NbtTag>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NamedBlock {
    pub(crate) name: String,
    pub(crate) states: States,
    pub(crate) version: i32,
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum StructureError {
    #[error(transparent)]
    Nbt(#[from] NbtError),
    #[error("the file is larger than {MAX_STRUCTURE_BYTES} bytes")]
    TooLarge,
    #[error("the structure has no valid {0}")]
    Invalid(&'static str),
    #[error("the structure has {0} blocks, more than {MAX_FILLED_BLOCKS}")]
    TooManyBlocks(u64),
    #[error("{0} is not a block of the game")]
    UnknownBlock(String),
    #[error(transparent)]
    Edit(#[from] EditError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mirror {
    EastWest,
    NorthSouth,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Structure {
    pub(crate) size: [i32; 3],
    pub(crate) palette: Vec<NamedBlock>,
    pub(crate) layers: [Vec<i32>; 2],
    pub(crate) data: BTreeMap<usize, NbtTag>,
}

impl Structure {
    #[must_use]
    pub fn size(&self) -> [i32; 3] {
        self.size
    }

    pub fn read(source: &[u8]) -> Result<Self, StructureError> {
        if source.len() > MAX_STRUCTURE_BYTES {
            return Err(StructureError::TooLarge);
        }
        let mut reader = Reader::new(source);
        let (_, root) = xo_nbt::decode_stored(&mut reader, NbtEncoding::LittleEndian)?;
        let invalid = StructureError::Invalid;
        if root.get("format_version").and_then(NbtTag::as_i32) != Some(FORMAT_VERSION) {
            return Err(invalid("format version"));
        }
        let size = numbers(root.get("size")).ok_or(invalid("size"))?;
        let volume = volume(size).ok_or(invalid("size"))?;
        if volume > MAX_FILLED_BLOCKS {
            return Err(StructureError::TooManyBlocks(volume));
        }
        let content = root.get("structure").ok_or(invalid("content"))?;
        let named = content.get("palette").and_then(|all| all.get("default"));
        let blocks = named
            .and_then(|named| named.get("block_palette"))
            .and_then(NbtTag::as_list)
            .filter(|blocks| blocks.len() <= MAX_STRUCTURE_PALETTE)
            .ok_or(invalid("palette"))?;
        let palette: Option<Vec<NamedBlock>> = blocks.iter().map(named_block).collect();
        let palette = palette.ok_or(invalid("palette"))?;
        let layers = content
            .get("block_indices")
            .and_then(NbtTag::as_list)
            .filter(|layers| layers.len() == 2)
            .ok_or(invalid("list of blocks"))?;
        let layer = |index: usize| {
            let places = layers.get(index)?.as_list()?;
            let is_whole = u64::try_from(places.len()) == Ok(volume);
            let places = places.iter().map(|place| {
                let place = place.as_i32()?;
                let is_known = usize::try_from(place).is_ok_and(|place| place < palette.len());
                (is_known || place == VOID).then_some(place)
            });
            is_whole.then(|| places.collect::<Option<Vec<i32>>>())?
        };
        let layers = [
            layer(0).ok_or(invalid("list of blocks"))?,
            layer(1).ok_or(invalid("list of blocks"))?,
        ];
        let origin = numbers(root.get("structure_world_origin")).unwrap_or_default();
        let entries = match named.and_then(|named| named.get("block_position_data")) {
            Some(entries) => Some(entries.as_compound().ok_or(invalid("block data"))?),
            None => None,
        };
        let mut data = BTreeMap::new();
        for (key, entry) in entries.into_iter().flatten() {
            let index = key.parse().ok().filter(|index| *index < layers[0].len());
            let index = index.ok_or(invalid("block data"))?;
            let entry = entry.as_compound().ok_or(invalid("block data"))?;
            if let Some(entity) = entry.get("block_entity_data") {
                if !matches!(entity, NbtTag::Compound(_)) {
                    return Err(invalid("block data"));
                }
                data.insert(index, relative_to(entity.clone(), origin, size));
            }
        }
        Ok(Self {
            size,
            palette,
            layers,
            data,
        })
    }

    pub fn write(&self) -> Result<Vec<u8>, StructureError> {
        let layers = self.layers.iter().map(|layer| {
            let places = layer.iter().map(|place| NbtTag::Int(*place));
            NbtTag::List(places.collect())
        });
        let palette = self.palette.iter().map(|block| {
            compound([
                ("name", NbtTag::String(block.name.clone())),
                ("states", NbtTag::Compound(block.states.clone())),
                ("version", NbtTag::Int(block.version)),
            ])
        });
        let data = self.data.iter().map(|(index, entity)| {
            let entity = located(entity.clone(), self.position_of(*index));
            let entry = compound([("block_entity_data", entity)]);
            (index.to_string(), entry)
        });
        let palette = compound([
            ("block_palette", NbtTag::List(palette.collect())),
            ("block_position_data", NbtTag::Compound(data.collect())),
        ]);
        let integers = |values: [i32; 3]| NbtTag::List(values.map(NbtTag::Int).to_vec());
        let content = compound([
            ("block_indices", NbtTag::List(layers.collect())),
            ("entities", NbtTag::List(Vec::new())),
            ("palette", compound([("default", palette)])),
        ]);
        let root = compound([
            ("format_version", NbtTag::Int(FORMAT_VERSION)),
            ("size", integers(self.size)),
            ("structure", content),
            ("structure_world_origin", integers([0; 3])),
        ]);
        let mut bytes = BytesMut::new();
        xo_nbt::encode(
            &mut Writer::new(&mut bytes),
            NbtEncoding::LittleEndian,
            "",
            &root,
        )?;
        Ok(bytes.into())
    }

    #[must_use]
    pub fn turned(&self, quarters: u8) -> Self {
        self.changed(Turning {
            mirror: None,
            quarters: quarters % 4,
        })
    }

    #[must_use]
    pub fn mirrored(&self, mirror: Mirror) -> Self {
        self.changed(Turning {
            mirror: Some(mirror),
            quarters: 0,
        })
    }

    fn changed(&self, turning: Turning) -> Self {
        let size = turning.size(self.size);
        let mut layers = [const { Vec::new() }; 2];
        for (new, old) in layers.iter_mut().zip(&self.layers) {
            *new = vec![VOID; old.len()];
            for (index, place) in old.iter().enumerate() {
                let position = turning.position(position_of(self.size, index), self.size);
                if let Some(slot) = index_of(size, position).and_then(|index| new.get_mut(index)) {
                    *slot = *place;
                }
            }
        }
        let data = self.data.iter().filter_map(|(index, entity)| {
            let position = turning.position(position_of(self.size, *index), self.size);
            let entity = self.turned_data(entity.clone(), turning);
            Some((index_of(size, position)?, entity))
        });
        Self {
            size,
            palette: self
                .palette
                .iter()
                .map(|block| NamedBlock {
                    states: turned_states(&block.name, &block.states, turning),
                    ..block.clone()
                })
                .collect(),
            data: data.collect(),
            layers,
        }
    }

    fn turned_data(&self, mut entity: NbtTag, turning: Turning) -> NbtTag {
        if let NbtTag::Compound(fields) = &mut entity {
            if let [Some(NbtTag::Int(x)), Some(NbtTag::Int(z))] = PAIR.map(|key| fields.get(key)) {
                let [x, _, z] = turning.position([*x, 0, *z], self.size);
                fields.insert(PAIR[0].to_owned(), NbtTag::Int(x));
                fields.insert(PAIR[1].to_owned(), NbtTag::Int(z));
            }
            if let Some(NbtTag::Float(angle)) = fields.get_mut(SKULL_ROTATION) {
                *angle = turning.angle(*angle);
            }
            let is_box = fields.get("id").and_then(NbtTag::as_str) == Some(SHULKER_BOX);
            if is_box && let Some(NbtTag::Byte(face)) = fields.get_mut(BOX_FACING) {
                *face = turning.face(*face);
            }
        }
        entity
    }

    pub(crate) fn position_of(&self, index: usize) -> [i32; 3] {
        position_of(self.size, index)
    }
}

pub(crate) struct StructureBuilder {
    size: [i32; 3],
    origin: [i32; 3],
    known: BTreeMap<u32, i32>,
    built: Structure,
}

impl StructureBuilder {
    pub(crate) fn new(origin: [i32; 3], size: [i32; 3]) -> Self {
        Self {
            size,
            origin,
            known: BTreeMap::new(),
            built: Structure {
                size,
                palette: Vec::new(),
                layers: [const { Vec::new() }; 2],
                data: BTreeMap::new(),
            },
        }
    }

    pub(crate) fn positions(&self) -> impl Iterator<Item = [i32; 3]> + use<> {
        let ([x, y, z], [width, height, length]) = (self.origin, self.size);
        (0..width).flat_map(move |east| {
            (0..height)
                .flat_map(move |up| (0..length).map(move |south| [x + east, y + up, z + south]))
        })
    }

    pub(crate) fn add<'a>(
        &mut self,
        blocks: [Option<u32>; 2],
        named: impl Fn(u32) -> Option<(&'a str, &'a States)>,
        data: Option<&NbtTag>,
    ) {
        if let Some(data) = data {
            let entity = relative_to(data.clone(), self.origin, self.size);
            self.built.data.insert(self.built.layers[0].len(), entity);
        }
        for (layer, block) in self.built.layers.iter_mut().zip(blocks) {
            let place = block.and_then(|block| {
                if let Some(place) = self.known.get(&block) {
                    return Some(*place);
                }
                let (name, states) = named(block)?;
                let place = i32::try_from(self.built.palette.len()).ok()?;
                self.built.palette.push(NamedBlock {
                    name: name.to_owned(),
                    states: states.clone(),
                    version: BLOCK_STATE_VERSION,
                });
                self.known.insert(block, place);
                Some(place)
            });
            layer.push(place.unwrap_or(VOID));
        }
    }

    pub(crate) fn finish(self) -> Structure {
        self.built
    }
}

pub(crate) fn placed_from(mut entity: NbtTag, [x, _, z]: [i32; 3]) -> NbtTag {
    shift_pair(&mut entity, [x, z], None, i32::checked_add);
    entity
}

fn relative_to(mut entity: NbtTag, [x, _, z]: [i32; 3], [width, _, length]: [i32; 3]) -> NbtTag {
    shift_pair(&mut entity, [x, z], Some([width, length]), i32::checked_sub);
    if let NbtTag::Compound(fields) = &mut entity {
        for key in AXES {
            fields.remove(key);
        }
    }
    entity
}

fn located(mut entity: NbtTag, position: [i32; 3]) -> NbtTag {
    if let NbtTag::Compound(fields) = &mut entity {
        let axes = AXES.into_iter().zip(position);
        fields.extend(axes.map(|(key, value)| (key.to_owned(), NbtTag::Int(value))));
    }
    entity
}

fn shift_pair(
    entity: &mut NbtTag,
    by: [i32; 2],
    bounds: Option<[i32; 2]>,
    shift: fn(i32, i32) -> Option<i32>,
) {
    let NbtTag::Compound(fields) = entity else {
        return;
    };
    let pair = PAIR.map(|key| fields.get(key).and_then(NbtTag::as_i32));
    let [Some(x), Some(z)] = pair else {
        return;
    };
    let moved = match (shift(x, by[0]), shift(z, by[1])) {
        (Some(x), Some(z))
            if bounds.is_none_or(|[width, length]| {
                (0..width).contains(&x) && (0..length).contains(&z)
            }) =>
        {
            Some([x, z])
        }
        _ => None,
    };
    match moved {
        Some(moved) => {
            for (key, value) in PAIR.into_iter().zip(moved) {
                fields.insert(key.to_owned(), NbtTag::Int(value));
            }
        }
        None => {
            for key in PAIR_FIELDS {
                fields.remove(key);
            }
        }
    }
}

fn named_block(entry: &NbtTag) -> Option<NamedBlock> {
    let states = match entry.get("states") {
        Some(states) => states.as_compound()?.clone(),
        None => States::new(),
    };
    Some(NamedBlock {
        name: entry.get("name")?.as_str()?.to_owned(),
        states,
        version: entry.get("version").and_then(NbtTag::as_i32).unwrap_or(0),
    })
}

fn numbers(tag: Option<&NbtTag>) -> Option<[i32; 3]> {
    let list = tag?.as_list()?;
    let numbers: Option<Vec<i32>> = list.iter().take(4).map(NbtTag::as_i32).collect();
    numbers?.try_into().ok()
}

fn volume(size: [i32; 3]) -> Option<u64> {
    let sides = size.map(|side| u64::try_from(side).ok().filter(|side| *side > 0));
    let [Some(x), Some(y), Some(z)] = sides else {
        return None;
    };
    Some(x.saturating_mul(y).saturating_mul(z))
}

fn index_of([width, height, length]: [i32; 3], [x, y, z]: [i32; 3]) -> Option<usize> {
    let is_inside = (0..width).contains(&x) && (0..height).contains(&y) && (0..length).contains(&z);
    let index = is_inside.then(|| (x * height + y) * length + z)?;
    usize::try_from(index).ok()
}

fn position_of([_, height, length]: [i32; 3], index: usize) -> [i32; 3] {
    let index = i32::try_from(index).unwrap_or(i32::MAX);
    let (rest, z) = (index / length, index % length);
    [rest / height, rest % height, z]
}

fn compound<const N: usize>(fields: [(&str, NbtTag); N]) -> NbtTag {
    let fields = fields.map(|(name, value)| (name.to_owned(), value));
    NbtTag::Compound(BTreeMap::from(fields))
}
