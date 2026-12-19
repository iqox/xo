#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod edge;
mod frame;
mod http;
mod identity;
mod peer;
mod rtc;
mod sdp;

pub use edge::{
    MAX_SIGNALING_CONNECTIONS, MAX_SIGNALING_CONNECTIONS_PER_IP, SIGNALING_TIMEOUT, Signaling,
    bind, serve,
};
pub use frame::{
    Channel, FrameError, MAX_MESSAGE_BYTES, MAX_SEGMENT_PAYLOAD, MAX_SEGMENTS, Reassembler,
    encode_segments,
};
pub use http::{
    HttpError, MAX_BODY_BYTES, MAX_HEADER_BYTES, Parsed, ServerStatus, SignalingRequest,
    TLS_HANDSHAKE_RECORD, encode_response, parse_request,
};
pub use identity::{ClientIdentity, IdentityError, ServerIdentity, verify_client_assertion};
pub use peer::{MAX_PEERS, MAX_PEERS_PER_IP, NetherNetConnection, PEER_QUEUE, PeerClosed};
pub use rtc::{
    CloseReason, HANDSHAKE_TIMEOUT, IDLE_TIMEOUT, MAX_BUFFERED_BYTES, MAX_OUTBOUND_FRAMES,
    MAX_PENDING_MESSAGES, PeerEvent, PeerSession, RELIABLE_LABEL, RtcError, UNRELIABLE_LABEL,
};
pub use sdp::{
    Fingerprint, MAX_FINGERPRINTS, MAX_HOST_ADDRESSES, MAX_IDENTITY_BYTES, MAX_SDP_LINE_BYTES,
    MAX_SDP_LINES, ParsedOffer, SdpError, canonical_fingerprints, parse_offer,
};
