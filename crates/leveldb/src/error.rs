use std::io;

use xo_binary::DecodeError;

#[derive(Debug, thiserror::Error)]
pub enum LevelDbError {
    #[error("cannot read {file}: {source}")]
    File { file: String, source: io::Error },
    #[error("{file} is damaged: {damage}")]
    Damaged { file: String, damage: Damage },
    #[error("the names of its records do not fit in memory")]
    TooManyKeys,
    #[error("the database changed while it was being read")]
    Changed,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Damage {
    #[error("it does not name a manifest")]
    Current,
    #[error("a checksum does not match")]
    Checksum,
    #[error("its records are out of order")]
    Fragment,
    #[error("unknown record {0}")]
    UnknownRecord(u64),
    #[error("unsupported key order {0}")]
    KeyOrder(String),
    #[error("it has no table footer")]
    Footer,
    #[error("a block lies outside the file")]
    BlockRange,
    #[error("a block is larger than the limit")]
    BlockSize,
    #[error("unsupported compression {0}")]
    Compression(u8),
    #[error("a block cannot be decompressed")]
    Compressed,
    #[error("an entry of a block is invalid")]
    Entry,
    #[error("a key is larger than the limit")]
    KeySize,
    #[error("its blocks overlap or are out of order")]
    BlockOrder,
    #[error("it is not complete")]
    Incomplete,
    #[error("the file is larger than the limit")]
    FileSize,
    #[error(transparent)]
    Truncated(#[from] DecodeError),
}

impl Damage {
    pub(crate) fn of(self, file: &str) -> LevelDbError {
        LevelDbError::Damaged {
            file: file.to_owned(),
            damage: self,
        }
    }
}
