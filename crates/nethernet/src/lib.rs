#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod discovery;
mod edge;
mod frame;
mod http;
mod identity;
mod lan;
mod peer;
mod rtc;
mod sdp;

pub use discovery::{
    AcknowledgementPacket, DISCOVERY_PORT, DISCOVERY_VERSION, Discovery, DiscoveryAction,
    DiscoveryError, DiscoveryHeader, DiscoveryPacket, ID_ACKNOWLEDGEMENT_PACKET, ID_MESSAGE_PACKET,
    ID_RELIABLE_PACKET, ID_REQUEST_PACKET, ID_RESPONSE_PACKET, LAN_CONNECTION_TYPE,
    MAX_ANSWERS_PER_ADDRESS_PER_SECOND, MAX_ANSWERS_PER_SECOND, MAX_DECLARED_MESSAGE_DATA,
    MAX_DISCOVERY_PACKET_BYTES, MAX_PEER_ADDRESSES, MAX_PENDING_RELIABLE,
    MAX_RATE_TRACKED_ADDRESSES, MAX_RECEIVED_RELIABLE, MAX_SERVER_DATA_BYTES,
    MAX_SERVER_DATA_STRING_BYTES, MessagePacket, PEER_ADDRESS_LIFETIME, RECEIVED_RELIABLE_LIFETIME,
    RESEND_DELAYS, ReliablePacket, SERVER_DATA_VERSION, ServerData, Signal, SignalKind,
    marshal_discovery, marshal_discovery_with_version, unmarshal_discovery,
};
pub use edge::{MAX_SIGNALING_CONNECTIONS, SIGNALING_TIMEOUT, Signaling, bind, serve};
pub use frame::{
    Channel, FrameError, MAX_MESSAGE_BYTES, MAX_SEGMENT_PAYLOAD, MAX_SEGMENTS, Reassembler,
    encode_segments,
};
pub use http::{
    HttpError, MAX_BODY_BYTES, MAX_HEADER_BYTES, Parsed, ServerStatus, SignalingRequest,
    TLS_HANDSHAKE_RECORD, encode_response, parse_request,
};
pub use identity::{
    ClientIdentity, IdentityError, ServerIdentity, verify_client_assertion,
    verify_self_signed_assertion,
};
pub use lan::{LanConfig, LanSockets, bind_lan, serve_lan};
pub use peer::{MAX_PEERS, NetherNetConnection, PEER_QUEUE, PeerClosed};
pub use rtc::{
    CloseReason, HANDSHAKE_TIMEOUT, IDLE_TIMEOUT, LATENCY_INTERVAL, MAX_BUFFERED_BYTES,
    MAX_OUTBOUND_FRAMES, MAX_PENDING_BYTES, MAX_PENDING_MESSAGES, PeerEvent, PeerSession,
    RELIABLE_LABEL, RtcError, UNRELIABLE_LABEL,
};
pub use sdp::{
    Fingerprint, MAX_FINGERPRINTS, MAX_HOST_ADDRESSES, MAX_IDENTITY_BYTES, MAX_SDP_LINE_BYTES,
    MAX_SDP_LINES, ParsedOffer, SdpError, canonical_fingerprints, parse_offer,
};
