use thiserror::Error;
use xo_binary::{DecodeError, EncodeError};

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum RakNetError {
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error("invalid raknet offline magic")]
    InvalidMagic,
    #[error("unsupported raknet protocol version {0}")]
    UnsupportedProtocol(u8),
    #[error("invalid raknet address version {0}")]
    InvalidAddressVersion(u8),
    #[error("unknown raknet offline packet id 0x{0:02x}")]
    UnknownPacket(u8),
    #[error("mtu {got} is outside valid range {min}..={max}")]
    MtuOutOfRange { min: u16, max: u16, got: u16 },
    #[error("pong data length {got} exceeds maximum {max}")]
    PongDataTooLong { max: usize, got: usize },
}
