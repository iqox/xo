use thiserror::Error;

use crate::compression::CompressionAlgorithm;

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ProtocolError {
    #[error(transparent)]
    BinaryDecode(#[from] xo_binary::DecodeError),
    #[error(transparent)]
    BinaryEncode(#[from] xo_binary::EncodeError),
    #[error("a camera spline cannot have {0} points")]
    InvalidSpline(usize),
    #[error("invalid skin: {0}")]
    InvalidSkin(&'static str),
    #[error("input flag {0} is out of range or repeated")]
    InvalidInputFlag(i32),
    #[error("invalid packet header: {0:#x}")]
    InvalidPacketHeader(u32),
    #[error("packet id {0} exceeds 10-bit limit")]
    InvalidPacketId(u16),
    #[error("subclient id {0} exceeds 2-bit limit")]
    InvalidSubclientId(u8),
    #[error("invalid batch header: {0:?}")]
    InvalidBatchHeader(Option<u8>),
    #[error("missing compression algorithm byte")]
    MissingCompressionAlgorithm,
    #[error("unknown compression algorithm: {0:#x}")]
    UnknownCompressionAlgorithm(u8),
    #[error("unexpected compression algorithm: expected {expected:?}, got {actual:?}")]
    UnexpectedCompressionAlgorithm {
        expected: CompressionAlgorithm,
        actual: CompressionAlgorithm,
    },
    #[error("decompressed batch exceeds limit of {limit} bytes")]
    DecompressedTooLarge { limit: usize },
    #[error("decompression failed")]
    DecompressionFailed,
    #[error("compression failed")]
    CompressionFailed,
    #[error("batch contains an empty packet")]
    EmptyPacket,
    #[error("packet length {length} exceeds limit of {limit} bytes")]
    PacketTooLarge { length: usize, limit: usize },
    #[error("batch packet count exceeds limit of {limit}")]
    TooManyPackets { limit: usize },
    #[error("truncated packet: declared {declared} bytes, {remaining} remaining")]
    TruncatedPacket { declared: usize, remaining: usize },
    #[error("invalid p-384 private key")]
    InvalidPrivateKey,
    #[error("invalid p-384 public key")]
    InvalidPublicKey,
    #[error("encrypted payload shorter than 8-byte checksum trailer")]
    EncryptedPayloadTooShort,
    #[error("the encryption of this connection cannot be used any longer")]
    EncryptionExhausted,
    #[error("encrypted packet checksum mismatch")]
    InvalidPacketChecksum,
    #[error("bedrock packet encryption is not supported on nethernet")]
    EncryptionUnsupportedOnNetherNet,
    #[error("unknown network settings compression algorithm: {0:#x}")]
    UnknownNetworkSettingsCompression(u16),
    #[error("unknown packet id: {0}")]
    UnknownPacketId(u16),
    #[error("unknown sctp recovery profile: {0}")]
    UnknownSctpRecoveryProfile(u8),
    #[error("unknown play status: {0}")]
    UnknownPlayStatus(i32),
    #[error("packet has {remaining} trailing bytes")]
    TrailingBytes { remaining: usize },
    #[error("unexpected packet {0} during login")]
    UnexpectedLoginPacket(u16),
    #[error("the client answered the encryption handshake without encryption")]
    UnencryptedLogin,
    #[error("login batch carries packets after one that changes the connection")]
    TrailingLoginPackets,
    #[error(transparent)]
    Auth(#[from] crate::auth::AuthError),
    #[error(transparent)]
    Nbt(#[from] xo_nbt::NbtError),
    #[error("unknown resource pack response: {0}")]
    UnknownPackResponse(u32),
    #[error("resource pack response lists {0} packs")]
    TooManyPacks(usize),
    #[error("packet {0} is decoded by the server only")]
    UnencodablePacket(u16),
    #[error("unexpected packet {0} during spawn")]
    UnexpectedSpawnPacket(u16),
    #[error("initialised runtime id {actual} does not match {expected}")]
    RuntimeIdMismatch { expected: u64, actual: u64 },
    #[error("client answered the resource packs with {0:?}")]
    RejectedPackResponse(crate::game::PackResponse),
    #[error("this server needs its resource packs, accept them to join")]
    PacksNeeded,
    #[error("resource pack response {0:?} arrived out of order")]
    UnexpectedPackResponse(crate::game::PackResponse),
    #[error("collection of {0} entries does not fit a u32 length")]
    CollectionTooLarge(usize),
    #[error("item network id {0} does not fit an item instance")]
    ItemIdOutOfRange(i32),
    #[error("unsupported stack request action variant {0}")]
    UnsupportedStackAction(u32),
    #[error("unsupported item descriptor {0}")]
    UnsupportedItemDescriptor(u32),
    #[error("collection of {len} entries exceeds limit of {limit}")]
    CollectionLimitExceeded { len: usize, limit: usize },
    #[error("the biome names and tags do not fit a 16-bit index")]
    TooManyBiomeTexts,
    #[error("unexpected text of layout {layout} and type {kind}")]
    UnexpectedTextType { layout: u8, kind: u8 },
    #[error("unknown form cancel reason {0}")]
    UnknownFormCancelReason(u8),
    #[error("unknown inventory transaction type {0}")]
    UnknownTransactionType(u32),
    #[error("invalid map item data area")]
    InvalidMapArea,
}
