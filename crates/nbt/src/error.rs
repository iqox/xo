use thiserror::Error;
use xo_binary::{DecodeError, EncodeError};

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum NbtError {
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error("unknown nbt tag id {0}")]
    UnknownTag(u8),
    #[error("root nbt tag must be a compound, got {0}")]
    RootNotCompound(u8),
    #[error("nbt nesting depth exceeded maximum of {max}")]
    DepthLimitExceeded { max: usize },
    #[error("negative nbt collection length {0}")]
    NegativeLength(i32),
    #[error("nbt collection length {got} exceeds limit {max}")]
    CollectionLimitExceeded { max: usize, got: usize },
    #[error("nbt tag count exceeded maximum of {max}")]
    TotalTagsLimitExceeded { max: usize },
    #[error("nbt byte size exceeded maximum of {max}")]
    TotalBytesLimitExceeded { max: usize },
    #[error("nbt list element tag {got} does not match expected tag {expected}")]
    ListTypeMismatch { expected: u8, got: u8 },
    #[error("non-empty nbt list cannot use end tag")]
    InvalidListElementTag,
}
