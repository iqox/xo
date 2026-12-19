#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use redb::{Database, ReadableDatabase, TableDefinition};
use xo_protocol::BlockPalette;
use xo_world::{Column, DiskError, SavedColumn, UnsavedColumn, column_prefix};

const COLUMNS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("columns");
const LONGEST_SUFFIX: [u8; 2] = [u8::MAX; 2];

type StoredRecord = (Vec<u8>, Vec<u8>);

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error(transparent)]
    File(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] redb::Error),
    #[error(transparent)]
    Column(#[from] DiskError),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SaveReport {
    pub saved: Vec<SavedColumn>,
    pub refused: Vec<([i32; 2], DiskError)>,
}

#[derive(Debug)]
pub struct Storage {
    database: Database,
    air: u32,
    blocks: Arc<BlockPalette>,
}

impl Storage {
    pub fn open(path: &Path, air: u32, blocks: Arc<BlockPalette>) -> Result<Self, StorageError> {
        if !path.try_exists()? {
            create(path)?;
        }
        Ok(Self {
            database: Database::open(path).map_err(redb::Error::from)?,
            air,
            blocks,
        })
    }

    pub fn load(&self, position: [i32; 2]) -> Result<Option<Column>, StorageError> {
        let records = self.records(position)?;
        let records = records
            .iter()
            .map(|(key, value)| (key.as_slice(), value.as_slice()));
        Ok(Column::from_disk(
            position,
            self.air,
            &self.blocks,
            records,
        )?)
    }

    pub fn save(&self, columns: &[UnsavedColumn]) -> Result<SaveReport, StorageError> {
        let mut report = SaveReport::default();
        let mut records = Vec::new();
        for unsaved in columns {
            match unsaved.column.to_disk(unsaved.position, &self.blocks) {
                Ok(column) => {
                    records.extend(column);
                    report.saved.push(unsaved.saved());
                }
                Err(err) => report.refused.push((unsaved.position, err)),
            }
        }
        let mut transaction = self.database.begin_write().map_err(redb::Error::from)?;
        transaction.set_quick_repair(true);
        {
            let mut table = transaction.open_table(COLUMNS).map_err(redb::Error::from)?;
            for record in &records {
                match &record.value {
                    Some(value) => table.insert(record.key.as_slice(), value.as_ref()),
                    None => table.remove(record.key.as_slice()),
                }
                .map_err(redb::Error::from)?;
            }
        }
        transaction.commit().map_err(redb::Error::from)?;
        Ok(report)
    }

    fn records(&self, position: [i32; 2]) -> Result<Vec<StoredRecord>, redb::Error> {
        let first = column_prefix(position);
        let last = [first.as_slice(), &LONGEST_SUFFIX].concat();
        let table = self.database.begin_read()?.open_table(COLUMNS)?;
        table
            .range(first.as_slice()..=last.as_slice())?
            .map(|entry| {
                let (key, value) = entry?;
                Ok((key.value().to_vec(), value.value().to_vec()))
            })
            .collect()
    }
}

fn create(path: &Path) -> Result<(), StorageError> {
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(".new");
    let unfinished = PathBuf::from(unfinished);
    fs::File::create(&unfinished)?;
    let database = Database::create(&unfinished).map_err(redb::Error::from)?;
    let transaction = database.begin_write().map_err(redb::Error::from)?;
    transaction.open_table(COLUMNS).map_err(redb::Error::from)?;
    transaction.commit().map_err(redb::Error::from)?;
    drop(database);
    Ok(fs::rename(&unfinished, path)?)
}
