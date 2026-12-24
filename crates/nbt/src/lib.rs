#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod codec;
mod error;
mod tag;

pub use codec::{
    MAX_NBT_COMPOUND_FIELDS, MAX_NBT_DEPTH, MAX_NBT_LIST_LEN, MAX_NBT_STRING_LEN,
    MAX_NBT_TOTAL_BYTES, MAX_NBT_TOTAL_TAGS, MAX_STORED_NBT_TOTAL_BYTES, MAX_STORED_NBT_TOTAL_TAGS,
    decode, decode_optional, decode_stored, encode,
};
pub use error::NbtError;
pub use tag::{NbtEncoding, NbtTag};
