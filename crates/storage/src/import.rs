use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use redb::{Database, ReadableDatabase, ReadableTable};
use xo_leveldb::{LevelDbError, Snapshot};
use xo_protocol::BlockPalette;
use xo_world::{BlockUpgrades, Column, DiskError};

use crate::database_file::create_unfinished;
use crate::level_data::{LevelData, LevelDataError, read_level_data};
use crate::{
    CACHE_BYTES, COLUMNS, LEVEL_DATA, OTHER_RECORDS, OWN_RECORDS, StoredRecord, TABLES,
    put_in_place,
};

const POSITION_BYTES: usize = 8;
const KEY_SUB_CHUNK: u8 = 0x2f;
const KEY_OLD_VERSION: u8 = 0x76;
const MAX_REPORTED_BLOCKS: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0} already exists and is not replaced")]
    AlreadyExists(PathBuf),
    #[error(transparent)]
    LevelData(#[from] LevelDataError),
    #[error(transparent)]
    Source(#[from] LevelDbError),
    #[error(transparent)]
    File(#[from] io::Error),
    #[error(transparent)]
    Database(#[from] redb::Error),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportReport {
    pub level: LevelData,
    pub columns: usize,
    pub outdated: usize,
    pub unreadable: BTreeMap<String, usize>,
    pub unknown_blocks: BTreeMap<String, usize>,
    pub other_records: usize,
}

pub fn import(
    world: &Path,
    destination: &Path,
    blocks: &BlockPalette,
    upgrades: &BlockUpgrades,
) -> Result<ImportReport, ImportError> {
    if destination.try_exists()? {
        return Err(ImportError::AlreadyExists(destination.to_owned()));
    }
    let level_data = read_level_data(world)?;
    let level = LevelData::decode(&level_data)?;
    let source = Snapshot::open(&world.join("db"))?;
    let (mut database, unfinished) = create_unfinished(destination, CACHE_BYTES, TABLES)?;
    let other_records = copy(&source, &level_data, &database)?;
    let mut report = ImportReport {
        level,
        columns: 0,
        outdated: 0,
        unreadable: BTreeMap::new(),
        unknown_blocks: BTreeMap::new(),
        other_records,
    };
    database.compact().map_err(redb::Error::from)?;
    check_columns(&database, blocks, upgrades, &mut report)?;
    drop(database);
    put_in_place(&unfinished, destination)?;
    Ok(report)
}

fn copy(source: &Snapshot, level_data: &[u8], database: &Database) -> Result<usize, ImportError> {
    let mut transaction = database.begin_write().map_err(redb::Error::from)?;
    transaction.set_quick_repair(true);
    let mut others = 0;
    {
        let mut columns = transaction.open_table(COLUMNS).map_err(redb::Error::from)?;
        let mut other_records = transaction
            .open_table(OTHER_RECORDS)
            .map_err(redb::Error::from)?;
        source.visit(|key, value| {
            if key.starts_with(OWN_RECORDS) {
                return Ok(());
            }
            let table = if is_column_key(key) {
                &mut columns
            } else {
                others += 1;
                &mut other_records
            };
            table.insert(key, value).map_err(redb::Error::from)?;
            Ok::<(), ImportError>(())
        })?;
        other_records
            .insert(LEVEL_DATA, level_data)
            .map_err(redb::Error::from)?;
    }
    transaction.commit().map_err(redb::Error::from)?;
    Ok(others)
}

fn is_column_key(key: &[u8]) -> bool {
    matches!(
        key.get(POSITION_BYTES..),
        Some([0x2b..=0x41 | KEY_OLD_VERSION] | [KEY_SUB_CHUNK, _])
    )
}

fn check_columns(
    database: &Database,
    blocks: &BlockPalette,
    upgrades: &BlockUpgrades,
    report: &mut ImportReport,
) -> Result<(), redb::Error> {
    let table = database.begin_read()?.open_table(COLUMNS)?;
    let mut current: Option<[u8; POSITION_BYTES]> = None;
    let mut records: Vec<StoredRecord> = Vec::new();
    for entry in table.iter()? {
        let (key, value) = entry?;
        let position = key.value().first_chunk().copied();
        if position != current {
            check_column(current, &records, blocks, upgrades, report);
            records.clear();
            current = position;
        }
        records.push((key.value().to_vec(), value.value().to_vec()));
    }
    check_column(current, &records, blocks, upgrades, report);
    Ok(())
}

fn check_column(
    position: Option<[u8; POSITION_BYTES]>,
    records: &[StoredRecord],
    blocks: &BlockPalette,
    upgrades: &BlockUpgrades,
    report: &mut ImportReport,
) {
    let Some([a, b, c, d, e, f, g, h]) = position else {
        return;
    };
    let position = [[a, b, c, d], [e, f, g, h]].map(i32::from_le_bytes);
    let records = records
        .iter()
        .map(|(key, value)| (key.as_slice(), value.as_slice()));
    match Column::from_disk(position, 0, blocks, upgrades, records) {
        Ok(Some(column)) => {
            report.columns += 1;
            for name in column.unknown_blocks() {
                if let Some(columns) = report.unknown_blocks.get_mut(name) {
                    *columns += 1;
                } else if report.unknown_blocks.len() < MAX_REPORTED_BLOCKS {
                    report.unknown_blocks.insert(name.to_owned(), 1);
                }
            }
        }
        Ok(None) => {}
        Err(DiskError::UnsupportedChunkVersion(_) | DiskError::MissingVersion) => {
            report.outdated += 1;
        }
        Err(err) => *report.unreadable.entry(err.to_string()).or_default() += 1,
    }
}
