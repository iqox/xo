use std::io::{self, Read};
use std::path::Path;

use serde_json::Value;
use xo_binary::{DecodeError, Reader};
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_world::{MAX_Y, MIN_Y};

pub const MAX_LEVEL_DATA_BYTES: u64 = 4 * 1024 * 1024;

const FLAT_GENERATOR: i32 = 2;
const CURRENT_HEIGHTS: &str = "version.post_1_18";

#[derive(Debug, thiserror::Error)]
pub enum LevelDataError {
    #[error("cannot read level.dat: {0}")]
    File(#[from] io::Error),
    #[error("level.dat is larger than the limit")]
    TooLarge,
    #[error("level.dat is damaged: {0}")]
    Truncated(#[from] DecodeError),
    #[error("level.dat is damaged: {0}")]
    Nbt(#[from] NbtError),
    #[error("level.dat has no field `{0}` of the expected type")]
    MissingField(&'static str),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LevelData {
    pub name: String,
    pub spawn: [i32; 3],
    pub layers: Vec<String>,
    pub time: i64,
    pub daylight_cycle: bool,
}

impl LevelData {
    pub fn decode(bytes: &[u8]) -> Result<Self, LevelDataError> {
        let mut reader = Reader::new(bytes);
        let _storage_version = reader.read_i32_le()?;
        let _length = reader.read_i32_le()?;
        let (_, root) = xo_nbt::decode(&mut reader, NbtEncoding::LittleEndian)?;
        let int = |field| {
            root.get(field)
                .and_then(NbtTag::as_i32)
                .ok_or(LevelDataError::MissingField(field))
        };
        let text = |field| root.get(field).and_then(NbtTag::as_str);
        let layers = text("FlatWorldLayers")
            .filter(|_| int("Generator").is_ok_and(|generator| generator == FLAT_GENERATOR))
            .and_then(flat_layers);
        Ok(Self {
            name: text("LevelName")
                .ok_or(LevelDataError::MissingField("LevelName"))?
                .to_owned(),
            spawn: [int("SpawnX")?, int("SpawnY")?, int("SpawnZ")?],
            layers: layers.unwrap_or_default(),
            time: root.get("Time").and_then(NbtTag::as_i64).unwrap_or(0),
            daylight_cycle: root.get("dodaylightcycle").and_then(NbtTag::as_i8) != Some(0),
        })
    }
}

pub(crate) fn read_level_data(world: &Path) -> Result<Vec<u8>, LevelDataError> {
    let mut bytes = Vec::new();
    std::fs::File::open(world.join("level.dat"))?
        .take(MAX_LEVEL_DATA_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_LEVEL_DATA_BYTES {
        return Err(LevelDataError::TooLarge);
    }
    Ok(bytes)
}

fn flat_layers(json: &str) -> Option<Vec<String>> {
    let settings: Value = serde_json::from_str(json).ok()?;
    if settings.get("world_version")?.as_str()? != CURRENT_HEIGHTS {
        return None;
    }
    let height = usize::try_from(MAX_Y - MIN_Y + 1).ok()?;
    let mut layers = Vec::new();
    for layer in settings.get("block_layers")?.as_array()? {
        let name = layer.get("block_name")?.as_str()?;
        let count = usize::try_from(layer.get("count")?.as_u64()?).ok()?;
        if count > height - layers.len() {
            return None;
        }
        layers.extend(std::iter::repeat_n(name.to_owned(), count));
    }
    Some(layers)
}
