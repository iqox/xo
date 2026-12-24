use std::collections::BTreeMap;
use std::sync::Arc;

use redb::{ReadTransaction, ReadableTable, TableDefinition};
use xo_protocol::BlockPalette;
use xo_world::{BlockUpgrades, Column, column_prefix};

use crate::{COLUMNS, LevelData, StorageError, StoredRecord};

pub const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

type Records = BTreeMap<Vec<u8>, Vec<u8>>;

const LONGEST_SUFFIX: [u8; 2] = [u8::MAX; 2];

pub struct Snapshot {
    pub(crate) records: Records,
    pub(crate) level: Option<LevelData>,
    pub(crate) air: u32,
    pub(crate) blocks: Arc<BlockPalette>,
    pub(crate) upgrades: Arc<BlockUpgrades>,
}

impl Snapshot {
    pub fn load(&self, position: [i32; 2]) -> Result<Option<Column>, StorageError> {
        let (first, last) = keys_of(position);
        let records = self.records.range(first..=last);
        let records = records.map(|(key, value)| (key.as_slice(), value.as_slice()));
        column(position, self.air, &self.blocks, &self.upgrades, records)
    }

    #[must_use]
    pub fn level(&self) -> Option<&LevelData> {
        self.level.as_ref()
    }
}

pub(crate) fn all_records(
    transaction: &ReadTransaction,
    max_bytes: usize,
) -> Result<Option<Records>, redb::Error> {
    let table = transaction.open_table(COLUMNS)?;
    let mut records = Records::new();
    let mut room = max_bytes;
    for entry in table.iter()? {
        let (key, value) = entry?;
        let (key, value) = (key.value(), value.value());
        let Some(left) = room.checked_sub(key.len().saturating_add(value.len())) else {
            return Ok(None);
        };
        room = left;
        records.insert(key.to_vec(), value.to_vec());
    }
    Ok(Some(records))
}

pub(crate) fn records(
    transaction: &ReadTransaction,
    position: [i32; 2],
) -> Result<Vec<StoredRecord>, redb::Error> {
    let (first, last) = keys_of(position);
    let table = transaction.open_table(COLUMNS)?;
    table
        .range(first.as_slice()..=last.as_slice())?
        .map(|entry| {
            let (key, value) = entry?;
            Ok((key.value().to_vec(), value.value().to_vec()))
        })
        .collect()
}

pub(crate) fn read(
    transaction: &ReadTransaction,
    table: TableDefinition<&[u8], &[u8]>,
    key: &[u8],
) -> Result<Option<Vec<u8>>, redb::Error> {
    let table = transaction.open_table(table)?;
    Ok(table.get(key)?.map(|value| value.value().to_vec()))
}

pub(crate) fn column<'a>(
    position: [i32; 2],
    air: u32,
    blocks: &BlockPalette,
    upgrades: &BlockUpgrades,
    records: impl Iterator<Item = (&'a [u8], &'a [u8])>,
) -> Result<Option<Column>, StorageError> {
    Ok(Column::from_disk(position, air, blocks, upgrades, records)?)
}

fn keys_of(position: [i32; 2]) -> (Vec<u8>, Vec<u8>) {
    let first = column_prefix(position).to_vec();
    let last = [first.as_slice(), &LONGEST_SUFFIX].concat();
    (first, last)
}
