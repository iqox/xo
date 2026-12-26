use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use xo_binary::{DecodeError, Reader, Writer};
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_protocol::{BlockPalette, SUB_CHUNKS_PER_COLUMN};

use crate::biomes::Biomes;
use crate::block_data::BlockData;
use crate::column::Column;
use crate::sub_chunk::{
    BLOCKS_PER_SUB_CHUNK, PlacedBlock, SUB_CHUNK_VERSION, SubChunk, UnknownState, word_count,
};
use crate::upgrade::BlockUpgrades;
use crate::world::{MAX_Y, MIN_Y, column_position};

pub const CHUNK_VERSION: u8 = 42;
pub const OLDEST_CHUNK_VERSION: u8 = 39;
pub const BLOCK_STATE_VERSION: i32 = 18_168_865;
pub const MAX_PENDING_BLOCKS: usize = 4_096;
pub const MAX_UNKNOWN_STATE_BYTES: usize = 1024 * 1024;

const KEY_BIOMES: u8 = 0x2b;
const KEY_VERSION: u8 = 0x2c;
const KEY_SUB_CHUNK: u8 = 0x2f;
const KEY_BLOCK_DATA: u8 = 0x31;
const KEY_ENTITIES: u8 = 0x32;
const KEY_PENDING: u8 = 0x33;
const KEY_FINALISATION: u8 = 0x36;
const KEY_OLD_VERSION: u8 = 0x76;
const FINALISATION_DONE: i32 = 2;
const MAX_LAYERS: u8 = 2;
const RUNTIME_PALETTE_FLAG: u8 = 1;
const UNKNOWN_BLOCK: &str = "minecraft:unknown";

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DiskError {
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error(transparent)]
    Nbt(#[from] NbtError),
    #[error("the block palette has no block {0:#010x}")]
    UnknownBlock(u32),
    #[error("the block palette has no state of {0} with the stored properties")]
    UnknownState(String),
    #[error(
        "the unknown block states of the column take more than {MAX_UNKNOWN_STATE_BYTES} bytes"
    )]
    TooManyUnknownStates,
    #[error("a stored block state has no name or properties")]
    InvalidState,
    #[error("the column has sub-chunks but no version")]
    MissingVersion,
    #[error("unsupported chunk version {0:?}")]
    UnsupportedChunkVersion(Vec<u8>),
    #[error("unsupported sub-chunk version {0}")]
    UnsupportedSubChunkVersion(u8),
    #[error("unsupported number of block layers {0}")]
    UnsupportedLayers(u8),
    #[error("unsupported palette header {0:#04x}")]
    UnsupportedPalette(u8),
    #[error("palette length {0} does not fit the sub-chunk")]
    InvalidPaletteLength(i32),
    #[error("sub-chunk {0} is stored under another index or outside the world")]
    InvalidSubChunkIndex(i8),
    #[error("a block points outside the palette")]
    InvalidPaletteIndex,
    #[error("the biomes repeat a sub-chunk that does not exist")]
    MissingBiomes,
    #[error("invalid biome {0}")]
    InvalidBiome(i32),
    #[error("{0} bytes after the sub-chunk")]
    TrailingBytes(usize),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiskRecord {
    pub key: Vec<u8>,
    pub value: Option<Bytes>,
}

#[must_use]
pub fn column_prefix([x, z]: [i32; 2]) -> [u8; 8] {
    let [a, b, c, d] = x.to_le_bytes();
    let [e, f, g, h] = z.to_le_bytes();
    [a, b, c, d, e, f, g, h]
}

impl Column {
    pub fn to_disk(
        &self,
        position: [i32; 2],
        blocks: &BlockPalette,
    ) -> Result<Vec<DiskRecord>, DiskError> {
        let prefix = column_prefix(position);
        let record = |suffix: &[u8], value| DiskRecord {
            key: [&prefix, suffix].concat(),
            value,
        };
        let mut records = vec![
            record(&[KEY_VERSION], Some(Bytes::from_static(&[CHUNK_VERSION]))),
            record(&[KEY_BIOMES], Some(self.biomes.stored())),
            record(&[KEY_BLOCK_DATA], self.block_data.to_disk()?),
            record(&[KEY_ENTITIES], write_entities(&self.entities)?),
            record(&[KEY_PENDING], self.write_pending(blocks)?),
            record(
                &[KEY_FINALISATION],
                Some(Bytes::copy_from_slice(&FINALISATION_DONE.to_le_bytes())),
            ),
        ];
        let empty = SubChunk::filled(self.air);
        let layers = self.sub_chunks.iter().zip(&self.second_layer);
        for ((first, second), index) in layers.zip(first_index()..) {
            let second = second
                .as_deref()
                .filter(|layer| !layer.is_filled_with(self.air));
            let layers: Vec<&SubChunk> = match (first.as_deref(), second) {
                (None, None) => Vec::new(),
                (first, second) => [first.unwrap_or(&empty)]
                    .into_iter()
                    .chain(second)
                    .collect(),
            };
            let value = if layers.is_empty() {
                None
            } else {
                Some(write_sub_chunk(&layers, index, self.air, blocks)?)
            };
            let [suffix] = index.to_le_bytes();
            records.push(record(&[KEY_SUB_CHUNK, suffix], value));
        }
        Ok(records)
    }

    pub fn from_disk<'a>(
        position: [i32; 2],
        air: u32,
        blocks: &BlockPalette,
        upgrades: &BlockUpgrades,
        records: impl IntoIterator<Item = (&'a [u8], &'a [u8])>,
    ) -> Result<Option<Self>, DiskError> {
        let prefix = column_prefix(position);
        let mut column = Self::empty(air);
        let mut states = StateReader {
            blocks,
            upgrades,
            unknown_block: blocks.default_state(UNKNOWN_BLOCK),
            unknown_bytes_left: MAX_UNKNOWN_STATE_BYTES,
        };
        let mut version = None;
        let mut old_version = None;
        let mut stored = false;
        for (key, value) in records {
            match key.strip_prefix(prefix.as_slice()) {
                Some([KEY_VERSION]) => version = Some(value),
                Some([KEY_OLD_VERSION]) => old_version = Some(value),
                Some([KEY_BIOMES]) => column.biomes = Biomes::from_disk(value)?,
                Some([KEY_BLOCK_DATA]) => {
                    column.block_data = BlockData::from_disk(value, position)?;
                }
                Some([KEY_ENTITIES]) => column.entities = read_entities(value)?,
                Some([KEY_PENDING]) => column.pending = read_pending(value, position),
                Some([KEY_SUB_CHUNK, index]) => {
                    let index = i8::from_le_bytes([*index]);
                    let slot = usize::try_from(i32::from(index) - i32::from(first_index()))
                        .ok()
                        .filter(|slot| *slot < SUB_CHUNKS_PER_COLUMN)
                        .ok_or(DiskError::InvalidSubChunkIndex(index))?;
                    let mut completed = Vec::new();
                    let layers = read_sub_chunk(value, index, &mut states, &mut completed)?;
                    if let Some(first) = &layers[0] {
                        column.add_unconnected(first, i32::from(index) << 4, &completed);
                    }
                    let layers =
                        layers.map(|layer| layer.filter(|layer| !layer.is_filled_with(air)));
                    let [first, second] = layers.map(|layer| layer.map(Arc::new));
                    column.sub_chunks[slot] = first;
                    column.second_layer[slot] = second;
                    stored = true;
                }
                _ => {}
            }
        }
        let version = version.or(old_version);
        if let Some(version) = version
            && !matches!(version, [OLDEST_CHUNK_VERSION..=CHUNK_VERSION])
        {
            return Err(DiskError::UnsupportedChunkVersion(version.to_vec()));
        }
        if stored && version.is_none() {
            return Err(DiskError::MissingVersion);
        }
        let mut block_data = std::mem::take(&mut column.block_data);
        block_data.retain(|position| column.block(position) != air);
        column.block_data = block_data;
        Ok(version.is_some().then_some(column))
    }

    fn write_pending(&self, blocks: &BlockPalette) -> Result<Option<Bytes>, DiskError> {
        let mut ticks = Vec::new();
        for position in self.pending.iter().take(MAX_PENDING_BLOCKS) {
            let [x, y, z] = position.map(NbtTag::Int);
            ticks.push(NbtTag::Compound(BTreeMap::from([
                ("x".to_owned(), x),
                ("y".to_owned(), y),
                ("z".to_owned(), z),
                ("time".to_owned(), NbtTag::Long(0)),
                (
                    "blockState".to_owned(),
                    stored_state(blocks, self.block(*position))?,
                ),
            ])));
        }
        if ticks.is_empty() {
            return Ok(None);
        }
        let root = NbtTag::Compound(BTreeMap::from([
            ("currentTick".to_owned(), NbtTag::Int(0)),
            ("tickList".to_owned(), NbtTag::List(ticks)),
        ]));
        let mut bytes = BytesMut::new();
        let mut writer = Writer::new(&mut bytes);
        xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", &root)?;
        Ok(Some(bytes.freeze()))
    }
}

fn read_pending(bytes: &[u8], column: [i32; 2]) -> BTreeSet<[i32; 3]> {
    let mut reader = Reader::new(bytes);
    let Ok((_, NbtTag::Compound(mut root))) =
        xo_nbt::decode_stored(&mut reader, NbtEncoding::LittleEndian)
    else {
        return BTreeSet::new();
    };
    let Some(NbtTag::List(ticks)) = root.remove("tickList") else {
        return BTreeSet::new();
    };
    let position = |tick: &NbtTag| {
        let NbtTag::Compound(tick) = tick else {
            return None;
        };
        let axis = |name| match tick.get(name) {
            Some(NbtTag::Int(axis)) => Some(*axis),
            _ => None,
        };
        Some([axis("x")?, axis("y")?, axis("z")?])
    };
    ticks
        .iter()
        .filter_map(position)
        .filter(|place| column_position(*place) == column && (MIN_Y..=MAX_Y).contains(&place[1]))
        .take(MAX_PENDING_BLOCKS)
        .collect()
}

fn stored_state(blocks: &BlockPalette, block: u32) -> Result<NbtTag, DiskError> {
    let state = blocks.state(block).ok_or(DiskError::UnknownBlock(block))?;
    Ok(NbtTag::Compound(BTreeMap::from([
        ("name".to_owned(), NbtTag::String(state.name.clone())),
        ("states".to_owned(), NbtTag::Compound(state.states.clone())),
        ("version".to_owned(), NbtTag::Int(BLOCK_STATE_VERSION)),
    ])))
}

fn write_entities(entities: &[Arc<NbtTag>]) -> Result<Option<Bytes>, DiskError> {
    let mut bytes = BytesMut::new();
    for entity in entities {
        let mut writer = Writer::new(&mut bytes);
        xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", entity)?;
    }
    Ok((!bytes.is_empty()).then(|| bytes.freeze()))
}

fn read_entities(bytes: &[u8]) -> Result<Vec<Arc<NbtTag>>, DiskError> {
    let mut reader = Reader::new(bytes);
    let mut entities = Vec::new();
    while reader.remaining() != 0 {
        let (_, entity) = xo_nbt::decode_stored(&mut reader, NbtEncoding::LittleEndian)?;
        entities.push(Arc::new(entity));
    }
    Ok(entities)
}

fn first_index() -> i8 {
    i8::try_from(MIN_Y >> 4).unwrap_or(0)
}

fn write_sub_chunk(
    layers: &[&SubChunk],
    index: i8,
    air: u32,
    blocks: &BlockPalette,
) -> Result<Bytes, DiskError> {
    let mut bytes = BytesMut::new();
    let mut writer = Writer::new(&mut bytes);
    writer.write_u8(SUB_CHUNK_VERSION);
    writer.write_u8(u8::try_from(layers.len()).unwrap_or(0));
    writer.write_i8(index);
    for layer in layers {
        write_layer(&mut writer, layer, air, blocks)?;
    }
    Ok(bytes.freeze())
}

fn write_layer(
    writer: &mut Writer<'_>,
    sub_chunk: &SubChunk,
    air: u32,
    blocks: &BlockPalette,
) -> Result<(), DiskError> {
    writer.write_u8(u8::try_from(sub_chunk.width()).unwrap_or(0) << 1);
    for word in sub_chunk.words() {
        writer.write_u32_le(*word);
    }
    let palette = sub_chunk.palette();
    if sub_chunk.width() != 0 {
        writer.write_i32_le(i32::try_from(palette.len()).unwrap_or(i32::MAX));
    }
    for placed in palette {
        if let Some(unknown) = placed.and_then(|placed| placed.unknown.as_ref()) {
            writer.write_slice(&unknown.stored);
            continue;
        }
        let block = placed.map_or(air, |placed| placed.block);
        let root = stored_state(blocks, block)?;
        xo_nbt::encode(writer, NbtEncoding::LittleEndian, "", &root)?;
    }
    Ok(())
}

fn read_sub_chunk(
    bytes: &[u8],
    index: i8,
    states: &mut StateReader<'_>,
    completed: &mut Vec<bool>,
) -> Result<[Option<SubChunk>; 2], DiskError> {
    let mut reader = Reader::new(bytes);
    let version = reader.read_u8()?;
    if version != SUB_CHUNK_VERSION {
        return Err(DiskError::UnsupportedSubChunkVersion(version));
    }
    let layers = reader.read_u8()?;
    if layers > MAX_LAYERS {
        return Err(DiskError::UnsupportedLayers(layers));
    }
    if reader.read_i8()? != index {
        return Err(DiskError::InvalidSubChunkIndex(index));
    }
    let mut read = |present: bool, completed: &mut Vec<bool>| {
        present
            .then(|| read_layer(&mut reader, states, completed))
            .transpose()
    };
    let layers = [
        read(layers > 0, completed)?,
        read(layers > 1, &mut Vec::new())?,
    ];
    if reader.remaining() != 0 {
        return Err(DiskError::TrailingBytes(reader.remaining()));
    }
    Ok(layers)
}

fn read_layer(
    reader: &mut Reader<'_>,
    states: &mut StateReader<'_>,
    completed: &mut Vec<bool>,
) -> Result<SubChunk, DiskError> {
    let header = reader.read_u8()?;
    if header & RUNTIME_PALETTE_FLAG != 0 {
        return Err(DiskError::UnsupportedPalette(header));
    }
    read_storage(reader, header, |reader| {
        let (placed, is_completed) = states.read(reader)?;
        completed.push(is_completed);
        Ok(placed)
    })
}

pub(crate) fn read_storage<T: Into<PlacedBlock>>(
    reader: &mut Reader<'_>,
    header: u8,
    mut read_entry: impl FnMut(&mut Reader<'_>) -> Result<T, DiskError>,
) -> Result<SubChunk, DiskError> {
    let width = u32::from(header >> 1);
    let words = word_count(width).ok_or(DiskError::UnsupportedPalette(header))?;
    let words = (0..words)
        .map(|_| reader.read_u32_le())
        .collect::<Result<Vec<u32>, DecodeError>>()?;
    let length = if width == 0 { 1 } else { reader.read_i32_le()? };
    let limit = BLOCKS_PER_SUB_CHUNK.min(1 << width);
    let length = usize::try_from(length)
        .ok()
        .filter(|length| (1..=limit).contains(length))
        .ok_or(DiskError::InvalidPaletteLength(length))?;
    let palette = (0..length)
        .map(|_| read_entry(reader))
        .collect::<Result<Vec<T>, DiskError>>()?;
    SubChunk::from_indices(width, palette, words).ok_or(DiskError::InvalidPaletteIndex)
}

struct StateReader<'a> {
    blocks: &'a BlockPalette,
    upgrades: &'a BlockUpgrades,
    unknown_block: Option<u32>,
    unknown_bytes_left: usize,
}

impl StateReader<'_> {
    fn read(&mut self, reader: &mut Reader<'_>) -> Result<(PlacedBlock, bool), DiskError> {
        let mut start = reader.clone();
        let (_, state) = xo_nbt::decode(reader, NbtEncoding::LittleEndian)?;
        let name = state.get("name").and_then(NbtTag::as_str);
        let states = state.get("states").and_then(NbtTag::as_compound);
        let (Some(name), Some(states)) = (name, states) else {
            return Err(DiskError::InvalidState);
        };
        let version = state.get("version").and_then(NbtTag::as_i32).unwrap_or(0);
        let resolved = self.upgrades.resolve(self.blocks, name, states, version);
        let unknown_name = match resolved {
            Ok(resolved) => return Ok((resolved.block.into(), resolved.is_completed)),
            Err(name) => name,
        };
        let Some(block) = self.unknown_block else {
            return Err(DiskError::UnknownState(unknown_name));
        };
        let stored = start.read_slice(start.remaining() - reader.remaining())?;
        self.unknown_bytes_left = self
            .unknown_bytes_left
            .checked_sub(stored.len())
            .ok_or(DiskError::TooManyUnknownStates)?;
        let unknown = UnknownState {
            name: name.to_owned(),
            stored: stored.into(),
        };
        let placed = PlacedBlock {
            block,
            unknown: Some(Arc::new(unknown)),
        };
        Ok((placed, false))
    }
}
