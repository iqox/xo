#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod edge;
mod frame;
mod http;
mod identity;
mod sdp;

pub use edge::{MAX_SIGNALING_CONNECTIONS, SIGNALING_TIMEOUT, bind, serve};
pub use frame::{
    Channel, FrameError, MAX_MESSAGE_BYTES, MAX_SEGMENT_PAYLOAD, MAX_SEGMENTS, Reassembler,
    encode_segments,
};
pub use http::{
    HttpError, MAX_BODY_BYTES, MAX_HEADER_BYTES, Parsed, ServerStatus, SignalingRequest,
    TLS_HANDSHAKE_RECORD, encode_response, parse_request,
};
pub use identity::{ClientIdentity, IdentityError, ServerIdentity, verify_client_assertion};
pub use sdp::{
    Fingerprint, MAX_FINGERPRINTS, MAX_IDENTITY_BYTES, MAX_SDP_LINE_BYTES, MAX_SDP_LINES,
    ParsedOffer, SdpError, canonical_fingerprints, parse_offer,
};
