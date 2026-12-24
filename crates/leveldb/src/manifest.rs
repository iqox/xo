use std::collections::BTreeSet;

use xo_binary::Reader;

use crate::error::Damage;
use crate::log::records;

const COMPARATOR: u32 = 1;
const LOG_NUMBER: u32 = 2;
const NEXT_FILE: u32 = 3;
const LAST_SEQUENCE: u32 = 4;
const COMPACTION: u32 = 5;
const REMOVED_TABLE: u32 = 6;
const ADDED_TABLE: u32 = 7;
const PREVIOUS_LOG: u32 = 9;

const KEY_ORDER: &[u8] = b"leveldb.BytewiseComparator";

#[derive(Debug, Default)]
pub(crate) struct Manifest {
    pub(crate) tables: BTreeSet<u64>,
    log: u64,
    previous_log: u64,
}

impl Manifest {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, Damage> {
        let mut manifest = Self::default();
        let mut tables = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for record in records(bytes)? {
            let limit = record.len();
            let mut reader = Reader::new(&record);
            let mut added = Vec::new();
            while reader.remaining() > 0 {
                let field = reader.read_var_u32()?;
                seen.insert(field);
                match field {
                    COMPARATOR => {
                        let order = reader.read_byte_array(limit)?;
                        if order != KEY_ORDER {
                            let order = String::from_utf8_lossy(order).into_owned();
                            return Err(Damage::KeyOrder(order));
                        }
                    }
                    LOG_NUMBER => manifest.log = reader.read_var_u64()?,
                    PREVIOUS_LOG => manifest.previous_log = reader.read_var_u64()?,
                    NEXT_FILE | LAST_SEQUENCE => {
                        reader.read_var_u64()?;
                    }
                    COMPACTION => {
                        reader.read_var_u32()?;
                        reader.read_byte_array(limit)?;
                    }
                    REMOVED_TABLE => {
                        tables.remove(&(reader.read_var_u32()?, reader.read_var_u64()?));
                    }
                    ADDED_TABLE => {
                        added.push((reader.read_var_u32()?, reader.read_var_u64()?));
                        reader.read_var_u64()?;
                        reader.read_byte_array(limit)?;
                        reader.read_byte_array(limit)?;
                    }
                    other => return Err(Damage::UnknownRecord(u64::from(other))),
                }
            }
            tables.extend(added);
        }
        if [LOG_NUMBER, NEXT_FILE, LAST_SEQUENCE]
            .iter()
            .any(|field| !seen.contains(field))
        {
            return Err(Damage::Incomplete);
        }
        manifest.tables = tables.into_iter().map(|(_, table)| table).collect();
        Ok(manifest)
    }

    pub(crate) fn uses_log(&self, number: u64) -> bool {
        number >= self.log || (number != 0 && number == self.previous_log)
    }
}
