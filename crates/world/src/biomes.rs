use std::sync::LazyLock;

use bytes::{Bytes, BytesMut};
use xo_binary::{Reader, Writer};
use xo_protocol::{PLAINS_BIOME, SUB_CHUNKS_PER_COLUMN};

use crate::disk::{DiskError, read_storage};

const HEIGHTMAP_BYTES: usize = 512;
const REPEAT_PREVIOUS: u8 = 0xff;
const NETWORK_FLAG: u8 = 1;

static PLAINS: LazyLock<Biomes> = LazyLock::new(|| {
    let repeated = [REPEAT_PREVIOUS; SUB_CHUNKS_PER_COLUMN - 1];
    let mut stored = BytesMut::zeroed(HEIGHTMAP_BYTES);
    let mut writer = Writer::new(&mut stored);
    writer.write_u8(0);
    writer.write_i32_le(PLAINS_BIOME);
    writer.write_slice(&repeated);
    let mut encoded = BytesMut::new();
    let mut writer = Writer::new(&mut encoded);
    writer.write_u8(NETWORK_FLAG);
    writer.write_var_i32(PLAINS_BIOME);
    writer.write_slice(&repeated);
    Biomes {
        stored: stored.freeze(),
        encoded: encoded.freeze(),
    }
});

#[derive(Clone, Debug)]
pub(crate) struct Biomes {
    stored: Bytes,
    encoded: Bytes,
}

impl Biomes {
    pub(crate) fn plains() -> Self {
        PLAINS.clone()
    }

    pub(crate) fn from_disk(bytes: &[u8]) -> Result<Self, DiskError> {
        let mut reader = Reader::new(bytes);
        reader.skip(HEIGHTMAP_BYTES)?;
        let mut encoded = BytesMut::new();
        let mut writer = Writer::new(&mut encoded);
        for index in 0..SUB_CHUNKS_PER_COLUMN {
            let header = reader.read_u8()?;
            if header == REPEAT_PREVIOUS {
                if index == 0 {
                    return Err(DiskError::MissingBiomes);
                }
                writer.write_u8(REPEAT_PREVIOUS);
                continue;
            }
            read_storage(&mut reader, header, |reader| {
                let biome = reader.read_i32_le()?;
                u32::try_from(biome).map_err(|_| DiskError::InvalidBiome(biome))
            })?
            .write(&mut writer);
        }
        let read = bytes.len() - reader.remaining();
        Ok(Self {
            stored: Bytes::copy_from_slice(bytes.get(..read).unwrap_or_default()),
            encoded: encoded.freeze(),
        })
    }

    pub(crate) fn stored(&self) -> Bytes {
        self.stored.clone()
    }

    pub(crate) fn encoded(&self) -> &[u8] {
        &self.encoded
    }
}
