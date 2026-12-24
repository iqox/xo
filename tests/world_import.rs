use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use bytes::BytesMut;
use xo_binary::Writer;
use xo_nbt::{NbtEncoding, NbtTag};
use xo_protocol::BlockPalette;
use xo_storage::{ImportError, ImportReport, LevelData, Storage, import};
use xo_world::{BlockUpgrades, Column, MIN_Y, UnsavedColumn};

static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
    Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
});

const FLAT: &str = r#"{"block_layers":[{"block_name":"minecraft:bedrock","count":1},
    {"block_name":"minecraft:dirt","count":2}],"world_version":"version.post_1_18"}"#;
const LOG_BLOCK_BYTES: usize = 32 * 1024;

type Records = BTreeMap<Vec<u8>, Vec<u8>>;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, level: &[u8], records: &Records) -> Self {
        let path = std::env::temp_dir().join(format!("xo-import-{name}-{}", std::process::id()));
        let folder = Self(path);
        let database = folder.0.join("world").join("db");
        assert!(fs::create_dir_all(&database).is_ok());
        for (file, bytes) in [
            (folder.0.join("world").join("level.dat"), level.to_vec()),
            (database.join("CURRENT"), b"MANIFEST-000001\n".to_vec()),
            (
                database.join("MANIFEST-000001"),
                log(&[vec![2, 0, 3, 2, 4, 9]]),
            ),
            (database.join("000002.log"), log(&batches(records))),
        ] {
            assert!(fs::write(file, bytes).is_ok());
        }
        folder
    }

    fn import(&self) -> Result<ImportReport, ImportError> {
        let world = self.0.join("world");
        import(
            &world,
            &self.destination(),
            &PALETTE,
            &BlockUpgrades::default(),
        )
    }

    fn destination(&self) -> PathBuf {
        self.0.join("world.redb")
    }

    fn open(&self) -> Storage {
        let blocks = Arc::clone(&PALETTE);
        match Storage::open(
            &self.destination(),
            block("air"),
            blocks,
            BlockUpgrades::default(),
        ) {
            Ok(storage) => storage,
            Err(err) => unreachable!("{err}"),
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn block(name: &str) -> u32 {
    PALETTE
        .default_state(&format!("minecraft:{name}"))
        .unwrap_or_default()
}

fn batches(records: &Records) -> Vec<Vec<u8>> {
    records
        .iter()
        .zip(1_u64..)
        .map(|((key, value), sequence)| {
            let mut bytes = BytesMut::new();
            let mut writer = Writer::new(&mut bytes);
            writer.write_u64_le(sequence);
            writer.write_u32_le(1);
            writer.write_u8(1);
            assert!(writer.write_byte_array(key).is_ok());
            assert!(writer.write_byte_array(value).is_ok());
            bytes.to_vec()
        })
        .collect()
}

fn log(records: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::new();
    for record in records {
        let left = LOG_BLOCK_BYTES - bytes.len() % LOG_BLOCK_BYTES;
        if left < record.len() + 7 {
            bytes.extend(vec![0; left]);
        }
        let crc = ![1].iter().chain(record).fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0x82f6_3b78 * (crc & 1))
            })
        });
        let masked = crc.rotate_right(15).wrapping_add(0xa282_ead8);
        bytes.extend(masked.to_le_bytes());
        bytes.extend(
            u16::try_from(record.len())
                .unwrap_or_default()
                .to_le_bytes(),
        );
        bytes.push(1);
        bytes.extend(record);
    }
    bytes
}

fn level(generator: i32, layers: &str) -> Vec<u8> {
    let int = NbtTag::Int;
    let text = |value: &str| NbtTag::String(value.to_owned());
    let root = NbtTag::Compound(
        [
            ("LevelName", text("Home")),
            ("SpawnX", int(-20)),
            ("SpawnY", int(32_767)),
            ("SpawnZ", int(35)),
            ("Generator", int(generator)),
            ("FlatWorldLayers", text(layers)),
            ("Time", NbtTag::Long(18_703)),
            ("dodaylightcycle", NbtTag::Byte(0)),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into(),
    );
    let mut bytes = BytesMut::new();
    let mut writer = Writer::new(&mut bytes);
    writer.write_i32_le(10);
    writer.write_i32_le(0);
    assert!(xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", &root).is_ok());
    bytes.to_vec()
}

fn column(position: [i32; 2], name: &str) -> Records {
    let mut column = Column::empty(block("air"));
    column.set([1, 70, 2], block(name));
    column
        .to_disk(position, &PALETTE)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|record| Some((record.key, record.value?.to_vec())))
        .collect()
}

#[test]
fn a_world_keeps_everything_it_had() {
    let mut records = column([-2, 2], "oak_log");
    records.extend(column([5, 5], "stone"));
    let chest = [records.keys().next().map(|key| key[..8].to_vec()), None]
        .into_iter()
        .flatten()
        .chain([vec![0x31]])
        .flatten()
        .collect::<Vec<u8>>();
    records.insert(chest, b"\x0a\0\0\x08\x02\0id\x04\0Sign\0".to_vec());
    records.insert(b"~local_player".to_vec(), b"player".to_vec());
    records.insert(b"scoreboard".to_vec(), b"scores".to_vec());
    records.insert(b"xo:time".to_vec(), b"broken".to_vec());
    let mut nether = [0; 13];
    nether[8] = 1;
    nether[12] = 0x2c;
    records.insert(nether.to_vec(), vec![1]);
    let folder = Folder::new("whole", &level(1, "null\n"), &records);

    let Ok(report) = folder.import() else {
        unreachable!("the world is valid");
    };
    assert_eq!(report.columns, 2);
    assert_eq!(report.other_records, 3);
    assert_eq!(report.outdated, 0);
    assert!(report.unreadable.is_empty());
    let expected = LevelData {
        name: "Home".to_owned(),
        spawn: [-20, 32_767, 35],
        layers: Vec::new(),
        time: 18_703,
        daylight_cycle: false,
    };
    assert_eq!(report.level, expected);

    let mut storage = folder.open();
    assert!(matches!(storage.level(), Ok(Some(level)) if level == expected));
    let Ok(Some(loaded)) = storage.load([-2, 2]) else {
        unreachable!("the column was imported");
    };
    assert_eq!(loaded.block([1, 70, 2]), block("oak_log"));
    assert_eq!(loaded.highest_block(1, 2), Some(70));
    assert_eq!(loaded.highest_block(1, 3), None);
    assert!(storage.time().is_ok());
    assert!(matches!(storage.load([9, 9]), Ok(None)));
    drop(storage);

    assert!(matches!(
        folder.import(),
        Err(ImportError::AlreadyExists(path)) if path == folder.destination()
    ));
}

#[test]
fn old_and_damaged_columns_are_counted_and_kept() {
    let mut records = column([0, 0], "stone");
    let mut old = column([1, 0], "stone");
    let mut unknown = column([2, 0], "stone");
    let mut damaged = column([3, 0], "stone");
    for (key, value) in old.iter_mut().chain(&mut unknown).chain(&mut damaged) {
        match key[8] {
            0x2c if key[0] == 1 => *value = vec![22],
            0x2f if key[0] == 2 => {
                if let Some(at) = value.windows(5).position(|name| name == b"stone") {
                    value[at] = b'x';
                }
            }
            0x2f if key[0] == 3 => value[0] = 7,
            _ => {}
        }
    }
    records.extend(old);
    records.extend(unknown);
    records.extend(damaged);
    let folder = Folder::new("damaged", &level(2, FLAT), &records);
    let Ok(report) = folder.import() else {
        unreachable!("the world is valid");
    };
    assert_eq!((report.columns, report.outdated), (2, 1));
    let reasons: Vec<(&str, usize)> = report
        .unreadable
        .iter()
        .map(|(reason, columns)| (reason.as_str(), *columns))
        .collect();
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].0.contains("sub-chunk version") && reasons[0].1 == 1);
    let unknown = BTreeMap::from([("minecraft:xtone".to_owned(), 1)]);
    assert_eq!(report.unknown_blocks, unknown);
    let layers = ["minecraft:bedrock", "minecraft:dirt", "minecraft:dirt"];
    assert_eq!(report.level.layers, layers);
    let mut storage = folder.open();
    assert!(storage.load([0, 0]).is_ok());
    assert!(storage.load([1, 0]).is_err());
    assert!(storage.load([3, 0]).is_err());

    let Ok(Some(mut column)) = storage.load([2, 0]) else {
        unreachable!("an unknown block does not stop the column");
    };
    assert_eq!(column.block([1, 70, 2]), block("unknown"));
    assert!(column.set([1, 71, 2], block("dirt")));
    let edited = UnsavedColumn {
        position: [2, 0],
        revision: 1,
        column,
    };
    assert!(storage.save(&[edited], &[], 0, None).is_ok());
    let Ok(copy) = storage.snapshot(1024 * 1024) else {
        unreachable!("the world is small");
    };
    for loaded in [storage.load([2, 0]), copy.load([2, 0])] {
        let Ok(Some(column)) = loaded else {
            unreachable!("the column was saved");
        };
        assert_eq!(column.block([1, 71, 2]), block("dirt"));
        assert!(column.unknown_blocks().contains("minecraft:xtone"));
    }
}

#[test]
fn a_failed_import_leaves_no_world() {
    let folder = Folder::new("failed", &level(1, ""), &column([0, 0], "stone"));
    let log = folder.0.join("world").join("db").join("000002.log");
    let Ok(mut bytes) = fs::read(&log) else {
        unreachable!("the log exists");
    };
    bytes[30] ^= 1;
    assert!(fs::write(&log, &bytes).is_ok());
    assert!(matches!(folder.import(), Err(ImportError::Source(_))));
    assert!(!folder.destination().exists());
    bytes[30] ^= 1;
    assert!(fs::write(&log, &bytes).is_ok());
    assert!(folder.import().is_ok());
}

#[test]
fn level_data_is_checked() {
    let valid = level(2, FLAT);
    assert!(LevelData::decode(&valid).is_ok());
    for end in 0..valid.len() {
        assert!(LevelData::decode(&valid[..end]).is_err());
    }
    let layers = |json: &str| {
        LevelData::decode(&level(2, json))
            .map(|level| level.layers.len())
            .ok()
    };
    assert_eq!(layers(FLAT), Some(3));
    assert_eq!(layers("null\n"), Some(0));
    assert_eq!(layers(&FLAT.replace("post_1_18", "pre_1_18")), Some(0));
    assert_eq!(layers(&FLAT.replace(":2}", ":383}")), Some(384));
    assert_eq!(layers(&FLAT.replace(":2}", ":4000000000}")), Some(0));
    assert_eq!(MIN_Y, -64);
}

#[test]
fn a_world_of_xo_has_no_level_data() {
    let folder = Folder::new("own", &[], &Records::new());
    assert!(matches!(folder.open().level(), Ok(None)));
    assert!(matches!(
        folder.import(),
        Err(ImportError::AlreadyExists(_))
    ));
}
