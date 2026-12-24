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
    #[error("invalid ack record type {0}")]
    InvalidAckRecordType(u8),
    #[error("invalid ack range {start}..={end}")]
    InvalidAckRange { start: u32, end: u32 },
    #[error("ack sequence count {got} exceeds maximum {max}")]
    AckSequenceLimitExceeded { max: usize, got: usize },
    #[error("invalid datagram flags 0x{0:02x}")]
    InvalidDatagramFlags(u8),
    #[error("invalid reliability value {0}")]
    InvalidReliability(u8),
    #[error("invalid frame bit length {0}")]
    InvalidFrameBitLength(u16),
    #[error("invalid order channel {0}")]
    InvalidOrderChannel(u8),
    #[error("invalid split header count={count} index={index}")]
    InvalidSplitHeader { count: u32, index: u32 },
    #[error("datagram frame count exceeds maximum {max}")]
    TooManyFrames { max: usize },
    #[error("unknown raknet connected packet id 0x{0:02x}")]
    UnknownConnectedPacket(u8),
    #[error("split reassembly buffer limit exceeded (max {max})")]
    SplitBufferLimitExceeded { max: usize },
    #[error("split count mismatch: expected {expected}, got {got}")]
    SplitCountMismatch { expected: u32, got: u32 },
    #[error("reliability window limit exceeded (max {max})")]
    WindowLimitExceeded { max: usize },
    #[error("out-of-order payloads exceed {max} bytes")]
    OrderBytesExceeded { max: usize },
    #[error("raknet session is disconnected")]
    SessionDisconnected,
}
