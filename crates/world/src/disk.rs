use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use xo_binary::{DecodeError, Reader, Writer};
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_protocol::{BlockPalette, PLAINS_BIOME, SUB_CHUNKS_PER_COLUMN};

use crate::column::{Column, REPEAT_PREVIOUS_BIOMES};
use crate::sub_chunk::{BLOCKS_PER_SUB_CHUNK, SUB_CHUNK_VERSION, SubChunk, word_count};
use crate::world::MIN_Y;

pub const CHUNK_VERSION: u8 = 42;
pub const BLOCK_STATE_VERSION: i32 = 18_168_865;

const KEY_BIOMES: u8 = 0x2b;
const KEY_VERSION: u8 = 0x2c;
const KEY_SUB_CHUNK: u8 = 0x2f;
const KEY_FINALISATION: u8 = 0x36;
const FINALISATION_DONE: i32 = 2;
const HEIGHTMAP_BYTES: usize = 512;
const RUNTIME_PALETTE_FLAG: u8 = 1;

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
            record(&[KEY_BIOMES], Some(biomes())),
            record(
                &[KEY_FINALISATION],
                Some(Bytes::copy_from_slice(&FINALISATION_DONE.to_le_bytes())),
            ),
        ];
        for (sub_chunk, index) in self.sub_chunks.iter().zip(first_index()..) {
            let value = match sub_chunk {
                Some(sub_chunk) => Some(write_sub_chunk(sub_chunk, index, self.air, blocks)?),
                None => None,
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
        records: impl IntoIterator<Item = (&'a [u8], &'a [u8])>,
    ) -> Result<Option<Self>, DiskError> {
        let prefix = column_prefix(position);
        let mut column = Self::empty(air);
        let mut versioned = false;
        let mut stored = false;
        for (key, value) in records {
            match key.strip_prefix(prefix.as_slice()) {
                Some([KEY_VERSION]) => {
                    if value != [CHUNK_VERSION] {
                        return Err(DiskError::UnsupportedChunkVersion(value.to_vec()));
                    }
                    versioned = true;
                }
                Some([KEY_SUB_CHUNK, index]) => {
                    let index = i8::from_le_bytes([*index]);
                    let sub_chunk = read_sub_chunk(value, index, blocks)?;
                    let slot = usize::try_from(i32::from(index) - i32::from(first_index()))
                        .ok()
                        .and_then(|slot| column.sub_chunks.get_mut(slot))
                        .ok_or(DiskError::InvalidSubChunkIndex(index))?;
                    *slot = (!sub_chunk.is_filled_with(air)).then(|| Arc::new(sub_chunk));
                    stored = true;
                }
                _ => {}
            }
        }
        if stored && !versioned {
            return Err(DiskError::MissingVersion);
        }
        Ok(versioned.then_some(column))
    }
}

fn first_index() -> i8 {
    i8::try_from(MIN_Y >> 4).unwrap_or(0)
}

fn biomes() -> Bytes {
    let mut bytes = BytesMut::zeroed(HEIGHTMAP_BYTES);
    let mut writer = Writer::new(&mut bytes);
    writer.write_u8(0);
    writer.write_i32_le(PLAINS_BIOME);
    for _ in 1..SUB_CHUNKS_PER_COLUMN {
        writer.write_u8(REPEAT_PREVIOUS_BIOMES);
    }
    bytes.freeze()
}

fn write_sub_chunk(
    sub_chunk: &SubChunk,
    index: i8,
    air: u32,
    blocks: &BlockPalette,
) -> Result<Bytes, DiskError> {
    let mut bytes = BytesMut::new();
    let mut writer = Writer::new(&mut bytes);
    writer.write_u8(SUB_CHUNK_VERSION);
    writer.write_u8(1);
    writer.write_i8(index);
    writer.write_u8(u8::try_from(sub_chunk.width()).unwrap_or(0) << 1);
    for word in sub_chunk.words() {
        writer.write_u32_le(*word);
    }
    let palette = sub_chunk.palette(air);
    if sub_chunk.width() != 0 {
        writer.write_i32_le(i32::try_from(palette.len()).unwrap_or(i32::MAX));
    }
    for block in palette {
        let state = blocks.state(block).ok_or(DiskError::UnknownBlock(block))?;
        let root = NbtTag::Compound(BTreeMap::from([
            ("name".to_owned(), NbtTag::String(state.name.clone())),
            ("states".to_owned(), NbtTag::Compound(state.states.clone())),
            ("version".to_owned(), NbtTag::Int(BLOCK_STATE_VERSION)),
        ]));
        xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", &root)?;
    }
    Ok(bytes.freeze())
}

fn read_sub_chunk(bytes: &[u8], index: i8, blocks: &BlockPalette) -> Result<SubChunk, DiskError> {
    let mut reader = Reader::new(bytes);
    let version = reader.read_u8()?;
    if version != SUB_CHUNK_VERSION {
        return Err(DiskError::UnsupportedSubChunkVersion(version));
    }
    let layers = reader.read_u8()?;
    if layers != 1 {
        return Err(DiskError::UnsupportedLayers(layers));
    }
    if reader.read_i8()? != index {
        return Err(DiskError::InvalidSubChunkIndex(index));
    }
    let header = reader.read_u8()?;
    let width = u32::from(header >> 1);
    let words = word_count(width)
        .filter(|_| header & RUNTIME_PALETTE_FLAG == 0)
        .ok_or(DiskError::UnsupportedPalette(header))?;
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
        .map(|_| read_state(&mut reader, blocks))
        .collect::<Result<Vec<u32>, DiskError>>()?;
    if reader.remaining() != 0 {
        return Err(DiskError::TrailingBytes(reader.remaining()));
    }
    SubChunk::from_indices(width, palette, words).ok_or(DiskError::InvalidPaletteIndex)
}

fn read_state(reader: &mut Reader<'_>, blocks: &BlockPalette) -> Result<u32, DiskError> {
    let (_, state) = xo_nbt::decode(reader, NbtEncoding::LittleEndian)?;
    let name = state.get("name").and_then(NbtTag::as_str);
    let states = state.get("states").and_then(NbtTag::as_compound);
    let (Some(name), Some(states)) = (name, states) else {
        return Err(DiskError::InvalidState);
    };
    blocks
        .hash(name, states)
        .ok_or_else(|| DiskError::UnknownState(name.to_owned()))
}
