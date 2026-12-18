#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod auth;
mod batch;
mod compression;
mod crypto;
mod error;
mod handshake;
mod header;
mod jwt;
mod login;

pub use auth::{
    AuthError, CLOCK_SKEW_SECS, LoginVerifier, MAX_CHAIN_JSON_BYTES, MOJANG_ROOT_PUBLIC_KEY,
    OIDC_AUDIENCE, OidcTokenVerifier, PlayerIdentity, VerifiedLogin, VerifiedToken,
    server_handshake_jwt,
};
pub use batch::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, DEFAULT_COMPRESSION_LEVEL,
    DEFAULT_COMPRESSION_THRESHOLD, DEFAULT_MAX_BATCH_PACKETS, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_PACKET_BYTES, RAKNET_BATCH_HEADER,
};
pub use compression::CompressionAlgorithm;
pub use crypto::{
    ENCRYPTION_KEY_LEN, ENCRYPTION_TRAILER_LEN, PacketCipher, derive_key_from_secret,
    derive_shared_key, derive_shared_key_from_scalar, public_key_spki_from_scalar,
};
pub use error::ProtocolError;
pub use handshake::{
    Disconnect, GAME_VERSION, HandshakePacket, ID_CLIENT_TO_SERVER_HANDSHAKE, ID_DISCONNECT,
    ID_LOGIN, ID_NETWORK_SETTINGS, ID_PLAY_STATUS, ID_REQUEST_NETWORK_SETTINGS,
    ID_SERVER_TO_CLIENT_HANDSHAKE, Login, MAX_DISCONNECT_MESSAGE_BYTES, MAX_HANDSHAKE_JWT_BYTES,
    MAX_LOGIN_REQUEST_BYTES, NetworkSettings, PROTOCOL_VERSION, PlayStatus, PlayStatusKind,
    RequestNetworkSettings, SctpRecoveryProfile, ServerToClientHandshake,
};
pub use header::{MAX_PACKET_ID, MAX_SUBCLIENT_ID, PacketHeader};
pub use login::{
    DISCONNECT_REASON_NO_REASON, DISCONNECT_REASON_NOT_AUTHENTICATED, LoginAction, LoginRejection,
    LoginSequence, LoginSettings,
};
