use std::net::IpAddr;

use serde::Serialize;
use thiserror::Error;

pub const MAX_SDP_LINES: usize = 4096;
pub const MAX_SDP_LINE_BYTES: usize = 4096;
pub const MAX_FINGERPRINTS: usize = 8;
pub const MAX_IDENTITY_BYTES: usize = 16 * 1024;
pub const MAX_HOST_ADDRESSES: usize = 8;

const FINGERPRINT_PREFIX: &str = "a=fingerprint:";
const IDENTITY_PREFIX: &str = "a=identity:";
const CANDIDATE_PREFIX: &str = "a=candidate:";
const MAX_ALGORITHM_BYTES: usize = 16;
const MAX_DIGEST_BYTES: usize = 200;

#[derive(Debug, Error, Clone, Copy, Eq, PartialEq)]
pub enum SdpError {
    #[error("sdp is not valid utf-8")]
    NotUtf8,
    #[error("sdp has more than {MAX_SDP_LINES} lines")]
    TooManyLines,
    #[error("sdp line exceeds {MAX_SDP_LINE_BYTES} bytes")]
    LineTooLong,
    #[error("sdp has more than {MAX_FINGERPRINTS} fingerprints")]
    TooManyFingerprints,
    #[error("invalid or duplicate sdp fingerprint")]
    InvalidFingerprint,
    #[error("sdp has more than one identity attribute")]
    DuplicateIdentity,
    #[error("sdp identity attribute exceeds {MAX_IDENTITY_BYTES} bytes")]
    IdentityTooLarge,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Fingerprint {
    pub algorithm: String,
    pub digest: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedOffer {
    pub fingerprints: Vec<Fingerprint>,
    pub identity: Option<String>,
    pub sanitized_sdp: String,
    pub host_addresses: Vec<IpAddr>,
}

#[derive(Serialize)]
struct CanonicalFingerprints<'a> {
    fingerprint: &'a [Fingerprint],
}

#[must_use]
pub fn canonical_fingerprints(fingerprints: &[Fingerprint]) -> String {
    serde_json::to_string(&CanonicalFingerprints {
        fingerprint: fingerprints,
    })
    .unwrap_or_default()
}

pub fn parse_offer(sdp: &[u8]) -> Result<ParsedOffer, SdpError> {
    let text = std::str::from_utf8(sdp).map_err(|_| SdpError::NotUtf8)?;
    let mut fingerprints: Vec<Fingerprint> = Vec::new();
    let mut identity: Option<String> = None;
    let mut host_addresses: Vec<IpAddr> = Vec::new();
    let mut sanitized_sdp = String::with_capacity(text.len());

    for (index, raw_line) in text.split_inclusive('\n').enumerate() {
        if index >= MAX_SDP_LINES {
            return Err(SdpError::TooManyLines);
        }
        if raw_line.len() > MAX_SDP_LINE_BYTES && !raw_line.starts_with(IDENTITY_PREFIX) {
            return Err(SdpError::LineTooLong);
        }
        let line = raw_line.trim_end_matches(['\r', '\n']);

        if let Some(value) = line.strip_prefix(IDENTITY_PREFIX) {
            if identity.is_some() {
                return Err(SdpError::DuplicateIdentity);
            }
            let value = value.trim();
            if value.len() > MAX_IDENTITY_BYTES {
                return Err(SdpError::IdentityTooLarge);
            }
            identity = Some(value.to_owned());
            continue;
        }
        if let Some(value) = line.strip_prefix(FINGERPRINT_PREFIX) {
            if fingerprints.len() >= MAX_FINGERPRINTS {
                return Err(SdpError::TooManyFingerprints);
            }
            let fingerprint = parse_fingerprint(value)?;
            if fingerprints.contains(&fingerprint) {
                return Err(SdpError::InvalidFingerprint);
            }
            fingerprints.push(fingerprint);
        }
        if let Some(value) = line.strip_prefix(CANDIDATE_PREFIX)
            && host_addresses.len() < MAX_HOST_ADDRESSES
            && let Some(address) = host_address(value)
            && !host_addresses.contains(&address)
        {
            host_addresses.push(address);
        }
        sanitized_sdp.push_str(raw_line);
    }

    Ok(ParsedOffer {
        fingerprints,
        identity,
        sanitized_sdp,
        host_addresses,
    })
}

fn host_address(candidate: &str) -> Option<IpAddr> {
    let mut fields = candidate.split_ascii_whitespace().skip(2);
    let transport = fields.next()?;
    let address = fields.nth(1)?;
    let kind = (fields.nth(1)?, fields.next()?);
    if !transport.eq_ignore_ascii_case("udp") || kind != ("typ", "host") {
        return None;
    }
    address.parse().ok()
}

fn parse_fingerprint(value: &str) -> Result<Fingerprint, SdpError> {
    let mut parts = value.split_ascii_whitespace();
    let (Some(algorithm), Some(digest), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(SdpError::InvalidFingerprint);
    };
    let algorithm_valid = algorithm.len() <= MAX_ALGORITHM_BYTES
        && algorithm
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    let digest_valid = digest.len() <= MAX_DIGEST_BYTES
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b':');
    if !algorithm_valid || !digest_valid {
        return Err(SdpError::InvalidFingerprint);
    }
    Ok(Fingerprint {
        algorithm: algorithm.to_owned(),
        digest: digest.to_owned(),
    })
}
