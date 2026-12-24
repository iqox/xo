use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

use flate2::Compression;
use flate2::write::{DeflateEncoder, ZlibEncoder};
use xo_leveldb::{Damage, LevelDbError, Snapshot};

const MAGIC: u64 = 0xdb47_7524_8b80_fb57;
const PUT: u64 = 1;
const DELETE: u64 = 0;

type Entry<'a> = (&'a str, u64, u64, &'a str);

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("xo-leveldb-{name}-{}", std::process::id()));
        assert!(fs::create_dir_all(&path).is_ok());
        Self(path)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        assert!(fs::write(self.0.join(name), bytes).is_ok());
    }

    fn manifest(&self, edits: &[Vec<u8>]) {
        let numbers = [2, 0, 3, 9, 4, 1].map(var).concat();
        let edits = [&[numbers], edits].concat();
        let records: Vec<u8> = edits.iter().flat_map(|edit| full_record(edit)).collect();
        self.write("MANIFEST-000007", &records);
        self.write("CURRENT", b"MANIFEST-000007\n");
    }

    fn entries(&self) -> Result<BTreeMap<String, String>, LevelDbError> {
        let mut entries = BTreeMap::new();
        Snapshot::open(&self.0)?.visit(|key, value| {
            let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
            assert!(entries.insert(text(key), text(value)).is_none());
            Ok::<(), LevelDbError>(())
        })?;
        Ok(entries)
    }

    fn damage(&self) -> Option<Damage> {
        match self.entries() {
            Err(LevelDbError::Damaged { damage, .. }) => Some(damage),
            _ => None,
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn masked_crc(bytes: &[u8]) -> u32 {
    let crc = !bytes.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0x82f6_3b78 * (crc & 1))
        })
    });
    crc.rotate_right(15).wrapping_add(0xa282_ead8)
}

fn var(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value >= 0x80 {
        bytes.push(value.to_le_bytes()[0] | 0x80);
        value >>= 7;
    }
    bytes.push(value.to_le_bytes()[0]);
    bytes
}

fn prefixed(bytes: &[u8]) -> Vec<u8> {
    [var(bytes.len() as u64), bytes.to_vec()].concat()
}

fn record(kind: u8, payload: &[u8]) -> Vec<u8> {
    let length = u16::try_from(payload.len()).unwrap_or_default();
    let checksum = masked_crc(&[&[kind], payload].concat());
    let mut bytes = checksum.to_le_bytes().to_vec();
    bytes.extend(length.to_le_bytes());
    bytes.push(kind);
    bytes.extend(payload);
    bytes
}

fn full_record(payload: &[u8]) -> Vec<u8> {
    record(1, payload)
}

fn added(level: u64, table: u64) -> Vec<u8> {
    let range = [prefixed(b"a"), prefixed(b"z")].concat();
    [var(7), var(level), var(table), var(1_000), range].concat()
}

fn removed(level: u64, table: u64) -> Vec<u8> {
    [var(6), var(level), var(table)].concat()
}

fn log_number(number: u64) -> Vec<u8> {
    [var(2), var(number)].concat()
}

fn block(entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut previous: &[u8] = &[];
    for (key, value) in entries {
        let shared = key
            .iter()
            .zip(previous)
            .take_while(|(left, right)| left == right)
            .count();
        bytes.extend(var(shared as u64));
        bytes.extend(var((key.len() - shared) as u64));
        bytes.extend(var(value.len() as u64));
        bytes.extend(&key[shared..]);
        bytes.extend(value);
        previous = key;
    }
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes
}

fn packed(content: &[u8], compression: u8) -> Vec<u8> {
    let stored = match compression {
        2 => {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
            assert!(encoder.write_all(content).is_ok());
            encoder.finish().unwrap_or_default()
        }
        4 => {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
            assert!(encoder.write_all(content).is_ok());
            encoder.finish().unwrap_or_default()
        }
        _ => content.to_vec(),
    };
    let mut bytes = [stored, vec![compression]].concat();
    let checksum = masked_crc(&bytes);
    bytes.extend(checksum.to_le_bytes());
    bytes
}

fn table(compression: u8, blocks: &[&[Entry<'_>]]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut index = Vec::new();
    for entries in blocks {
        let entries: Vec<(Vec<u8>, Vec<u8>)> = entries
            .iter()
            .map(|(key, sequence, kind, value)| {
                let trailer = (sequence << 8 | kind).to_le_bytes();
                (
                    [key.as_bytes(), &trailer].concat(),
                    value.as_bytes().to_vec(),
                )
            })
            .collect();
        let stored = packed(&block(&entries), compression);
        let last = entries.last().map(|(key, _)| key.clone());
        let handle = [var(bytes.len() as u64), var(stored.len() as u64 - 5)].concat();
        index.push((last.unwrap_or_default(), handle));
        bytes.extend(stored);
    }
    let stored = packed(&block(&index), compression);
    let mut footer = [var(0), var(0)].concat();
    footer.extend(var(bytes.len() as u64));
    footer.extend(var(stored.len() as u64 - 5));
    footer.resize(40, 0);
    footer.extend(MAGIC.to_le_bytes());
    [bytes, stored, footer].concat()
}

fn batch(first: u64, operations: &[(&str, Option<&str>)]) -> Vec<u8> {
    let mut bytes = first.to_le_bytes().to_vec();
    let count = u32::try_from(operations.len()).unwrap_or_default();
    bytes.extend(count.to_le_bytes());
    for (key, value) in operations {
        bytes.push(u8::from(value.is_some()));
        bytes.extend(prefixed(key.as_bytes()));
        if let Some(value) = value {
            bytes.extend(prefixed(value.as_bytes()));
        }
    }
    bytes
}

fn found(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

fn one_table(folder: &Folder, bytes: &[u8]) {
    folder.manifest(&[added(0, 5)]);
    folder.write("000005.ldb", bytes);
}

#[test]
fn the_latest_version_of_each_key_wins() {
    let folder = Folder::new("latest");
    let old = table(
        4,
        &[
            &[("chunk1", 1, PUT, "old"), ("chunk2", 2, PUT, "same")],
            &[("gone", 3, PUT, "x"), ("player", 4, PUT, "first")],
        ],
    );
    let new = table(
        2,
        &[&[
            ("chunk1", 9, PUT, "new"),
            ("chunk1", 5, PUT, "middle"),
            ("gone", 8, DELETE, ""),
        ]],
    );
    folder.manifest(&[added(1, 5), added(0, 6), log_number(7)]);
    folder.write("000005.ldb", &old);
    folder.write("000006.sst", &new);
    folder.write(
        "000008.log",
        &full_record(&batch(10, &[("player", Some("last")), ("chunk2", None)])),
    );
    folder.write("000003.log", b"an old log that is no longer used");
    folder.write("000004.ldb", b"a table that was replaced");
    assert_eq!(
        folder.entries().ok(),
        Some(found(&[("chunk1", "new"), ("player", "last")]))
    );
}

#[test]
fn the_manifest_decides_which_tables_exist() {
    let folder = Folder::new("manifest");
    let order = [var(1), prefixed(b"leveldb.BytewiseComparator")].concat();
    let moved = [removed(0, 5), added(1, 5), var(5), var(1), prefixed(b"k")].concat();
    let first = [
        order,
        added(0, 5),
        added(0, 6),
        var(3),
        var(9),
        var(4),
        var(1),
    ]
    .concat();
    folder.manifest(&[first, moved, removed(0, 6)]);
    folder.write("000005.ldb", &table(0, &[&[("a", 1, PUT, "kept")]]));
    folder.write("000006.ldb", &table(0, &[&[("b", 2, PUT, "removed")]]));
    assert_eq!(folder.entries().ok(), Some(found(&[("a", "kept")])));

    folder.write("CURRENT", b"MANIFEST-000007\r\n");
    assert_eq!(folder.entries().ok(), Some(found(&[("a", "kept")])));

    folder.manifest(&[[var(1), prefixed(b"reverse")].concat()]);
    assert_eq!(
        folder.damage(),
        Some(Damage::KeyOrder("reverse".to_owned()))
    );
    folder.manifest(&[var(8)]);
    assert_eq!(folder.damage(), Some(Damage::UnknownRecord(8)));
    folder.write("CURRENT", b"../MANIFEST-000007\n");
    assert_eq!(folder.damage(), Some(Damage::Current));
}

#[test]
fn logs_join_split_records_and_stop_at_an_unfinished_one() {
    let folder = Folder::new("log");
    folder.manifest(&[log_number(0)]);
    let long = "v".repeat(70_000);
    let payload = batch(1, &[("long", Some(&long))]);
    let room = 32 * 1024 - 7;
    let mut log = record(2, &payload[..room]);
    log.extend(record(3, &payload[room..2 * room]));
    log.extend(record(4, &payload[2 * room..]));
    let padding = 3 * 32 * 1024 - log.len();
    log.extend(vec![0; padding]);
    log.extend(full_record(&batch(2, &[("short", Some("1"))])));
    let finished = log.len();
    log.extend(full_record(&batch(3, &[("lost", Some("1"))])));
    for end in finished..log.len() {
        folder.write("000009.log", &log[..end]);
        let entries = folder.entries().unwrap_or_default();
        assert_eq!(entries.get("long"), Some(&long));
        assert_eq!(entries.len(), 2, "{end}");
    }
    log[20] ^= 1;
    folder.write("000009.log", &log);
    assert_eq!(folder.damage(), Some(Damage::Checksum));
    folder.write("000009.log", &record(3, &payload[..10]));
    assert_eq!(folder.damage(), Some(Damage::Fragment));
}

#[test]
fn every_damaged_byte_of_a_table_is_noticed() {
    let folder = Folder::new("damage");
    for compression in [0, 2, 4] {
        let bytes = table(compression, &[&[("a", 1, PUT, "1"), ("ab", 2, PUT, "2")]]);
        one_table(&folder, &bytes);
        assert_eq!(
            folder.entries().ok(),
            Some(found(&[("a", "1"), ("ab", "2")]))
        );
        for at in 0..bytes.len() {
            let unused = bytes.len() - 48 + 2..bytes.len() - 8;
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x41;
            one_table(&folder, &damaged);
            let entries = folder.entries();
            if !unused.contains(&at) && at < bytes.len() - 48 {
                assert!(entries.is_err(), "{compression} {at}");
            }
        }
        for end in 0..bytes.len() {
            one_table(&folder, &bytes[..end]);
            assert!(folder.entries().is_err());
        }
    }
    one_table(&folder, &table(1, &[&[("a", 1, PUT, "1")]]));
    assert_eq!(folder.damage(), Some(Damage::Compression(1)));
    let mut missing = Folder::new("missing");
    missing.manifest(&[added(0, 5)]);
    assert!(matches!(missing.entries(), Err(LevelDbError::File { .. })));
    missing.0.push("nowhere");
    assert!(matches!(missing.entries(), Err(LevelDbError::File { .. })));
}

#[test]
fn a_block_that_grows_past_the_limit_is_refused() {
    let folder = Folder::new("bomb");
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    let zeros = vec![0; 1024 * 1024];
    for _ in 0..=64 {
        assert!(encoder.write_all(&zeros).is_ok());
    }
    let mut bytes = encoder.finish().unwrap_or_default();
    bytes.push(4);
    let checksum = masked_crc(&bytes);
    bytes.extend(checksum.to_le_bytes());
    let mut footer = [var(0), var(0), var(0), var(bytes.len() as u64 - 5)].concat();
    footer.resize(40, 0);
    footer.extend(MAGIC.to_le_bytes());
    one_table(&folder, &[bytes, footer].concat());
    assert_eq!(folder.damage(), Some(Damage::BlockSize));
}

#[test]
fn a_database_that_changes_while_it_is_read_is_refused() {
    let folder = Folder::new("changed");
    folder.manifest(&[log_number(3)]);
    let first = full_record(&batch(1, &[("a", Some("1"))]));
    folder.write("000003.log", &first);
    let Ok(snapshot) = Snapshot::open(&folder.0) else {
        unreachable!("the database is valid");
    };
    let visit = |edit: &dyn Fn()| {
        snapshot.visit(|_, _| {
            edit();
            Ok::<(), LevelDbError>(())
        })
    };
    assert!(visit(&|| {}).is_ok());
    let more = [first, full_record(&batch(2, &[("b", Some("2"))]))].concat();
    let changed = visit(&|| folder.write("000003.log", &more));
    assert!(matches!(changed, Err(LevelDbError::Changed)));
    let changed = visit(&|| folder.write("CURRENT", b"MANIFEST-000009\n"));
    assert!(matches!(changed, Err(LevelDbError::Changed)));
}

#[test]
fn a_manifest_without_its_numbers_is_refused() {
    let folder = Folder::new("incomplete");
    folder.manifest(&[]);
    assert_eq!(folder.entries().ok(), Some(found(&[])));
    for manifest in [Vec::new(), vec![0; 4096], full_record(&added(0, 5))] {
        folder.write("MANIFEST-000007", &manifest);
        assert_eq!(folder.damage(), Some(Damage::Incomplete));
    }
}

#[test]
fn a_small_table_cannot_ask_for_endless_work_or_memory() {
    let folder = Folder::new("greedy");
    let long = "k".repeat(4096);
    one_table(&folder, &table(4, &[&[(&long, 1, PUT, "")]]));
    assert_eq!(folder.damage(), Some(Damage::KeySize));

    let stored = packed(&block(&[]), 0);
    let handle = [var(0), var(stored.len() as u64 - 5)].concat();
    let index = [(b"a".to_vec(), handle.clone()), (b"b".to_vec(), handle)];
    let index = packed(&block(&index), 0);
    let mut footer = [var(0), var(0)].concat();
    footer.extend(var(stored.len() as u64));
    footer.extend(var(index.len() as u64 - 5));
    footer.resize(40, 0);
    footer.extend(MAGIC.to_le_bytes());
    one_table(&folder, &[stored, index, footer].concat());
    assert_eq!(folder.damage(), Some(Damage::BlockOrder));
}
