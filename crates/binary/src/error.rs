use thiserror::Error;

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum DecodeError {
    #[error("unexpected end of input")]
    UnexpectedEof,
    #[error("variable-length integer exceeds maximum byte length")]
    VarIntTooLong,
    #[error("length {got} exceeds limit {max}")]
    LengthLimitExceeded { max: usize, got: usize },
    #[error("invalid utf-8 sequence")]
    InvalidUtf8,
}

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum EncodeError {
    #[error("length {got} exceeds maximum encodable length {max}")]
    LengthLimitExceeded { max: usize, got: usize },
}
