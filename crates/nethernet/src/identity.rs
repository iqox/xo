use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use p384::PublicKey;
use p384::ecdsa::signature::{Signer, Verifier};
use p384::ecdsa::{Signature, SigningKey, VerifyingKey};
use p384::elliptic_curve::sec1::ToEncodedPoint;
use p384::pkcs8::DecodePublicKey;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use xo_protocol::{
    AuthError, LoginVerifier, OidcTokenVerifier, PlayerIdentity, public_key_spki_from_scalar,
};

use crate::sdp::{ParsedOffer, SdpError, canonical_fingerprints, parse_offer};

const PROVIDER_PROTOCOL: &str = "default";
const IDENTITY_ATTRIBUTE: &str = "a=identity:";
const FINGERPRINT_ATTRIBUTE: &str = "a=fingerprint:";
const MEDIA_LINE_PREFIX: &str = "m=";
const JWS_ALGORITHM: &str = "ES384";
const SERVER_TOKEN_LIFETIME_SECS: i64 = 300;

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum IdentityError {
    #[error("offer has no identity assertion")]
    MissingIdentity,
    #[error("invalid identity envelope")]
    InvalidEnvelope,
    #[error("unsupported identity provider protocol")]
    UnsupportedProvider,
    #[error("sdp has no dtls fingerprints")]
    NoFingerprints,
    #[error("fingerprint signature does not match the token key")]
    InvalidFingerprintSignature,
    #[error(transparent)]
    Token(#[from] AuthError),
    #[error(transparent)]
    Sdp(#[from] SdpError),
    #[error("invalid p-384 private key")]
    InvalidPrivateKey,
    #[error("signing the identity assertion failed")]
    SigningFailed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientIdentity {
    pub player: PlayerIdentity,
    pub client_public_key: Vec<u8>,
}

#[derive(Deserialize, Serialize)]
struct Envelope {
    idp: Provider,
    assertion: String,
}

#[derive(Deserialize, Serialize)]
struct Provider {
    domain: String,
    protocol: String,
}

#[derive(Deserialize, Serialize)]
struct Assertion {
    fingerprints: String,
    token: String,
}

#[derive(Deserialize)]
struct JwsHeader {
    alg: String,
}

pub fn verify_client_assertion<V: OidcTokenVerifier>(
    offer: &ParsedOffer,
    verifier: &LoginVerifier<V>,
    now_unix_secs: i64,
) -> Result<ClientIdentity, IdentityError> {
    let encoded = offer
        .identity
        .as_deref()
        .ok_or(IdentityError::MissingIdentity)?;
    let decoded = STANDARD
        .decode(encoded)
        .or_else(|_| STANDARD_NO_PAD.decode(encoded))
        .map_err(|_| IdentityError::InvalidEnvelope)?;
    let envelope: Envelope =
        serde_json::from_slice(&decoded).map_err(|_| IdentityError::InvalidEnvelope)?;
    if envelope.idp.protocol != PROVIDER_PROTOCOL {
        return Err(IdentityError::UnsupportedProvider);
    }
    let assertion: Assertion =
        serde_json::from_str(&envelope.assertion).map_err(|_| IdentityError::InvalidEnvelope)?;

    let verified = verifier.verify_game_server_token(&assertion.token, now_unix_secs)?;
    if offer.fingerprints.is_empty() {
        return Err(IdentityError::NoFingerprints);
    }
    verify_detached(
        &assertion.fingerprints,
        &canonical_fingerprints(&offer.fingerprints),
        &verified.client_public_key,
    )?;

    Ok(ClientIdentity {
        player: verified.identity,
        client_public_key: verified.client_public_key,
    })
}

fn verify_detached(jws: &str, payload: &str, public_spki: &[u8]) -> Result<(), IdentityError> {
    let invalid = || IdentityError::InvalidFingerprintSignature;
    let (header, signature) = jws.split_once("..").ok_or_else(invalid)?;
    let parsed: JwsHeader =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
    if parsed.alg != JWS_ALGORITHM {
        return Err(invalid());
    }
    let signature =
        Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
    let public = PublicKey::from_public_key_der(public_spki).map_err(|_| invalid())?;
    let signing_input = format!("{header}.{}", URL_SAFE_NO_PAD.encode(payload));
    VerifyingKey::from(public)
        .verify(signing_input.as_bytes(), &signature)
        .map_err(|_| invalid())
}

pub struct ServerIdentity {
    key: SigningKey,
    public_spki_base64: String,
    public_jwk: String,
    domain: String,
}

impl ServerIdentity {
    pub fn new(scalar: &[u8; 48], domain: impl Into<String>) -> Result<Self, IdentityError> {
        let key = SigningKey::from_slice(scalar).map_err(|_| IdentityError::InvalidPrivateKey)?;
        let spki =
            public_key_spki_from_scalar(scalar).map_err(|_| IdentityError::InvalidPrivateKey)?;
        let point = PublicKey::from(key.verifying_key()).to_encoded_point(false);
        let (Some(x), Some(y)) = (point.x(), point.y()) else {
            return Err(IdentityError::InvalidPrivateKey);
        };
        Ok(Self {
            key,
            public_spki_base64: STANDARD.encode(spki),
            public_jwk: format!(
                r#"{{"kty":"EC","crv":"P-384","x":"{}","y":"{}"}}"#,
                URL_SAFE_NO_PAD.encode(x),
                URL_SAFE_NO_PAD.encode(y)
            ),
            domain: domain.into(),
        })
    }

    pub fn sign_answer(
        &self,
        answer_sdp: &str,
        now_unix_secs: i64,
    ) -> Result<String, IdentityError> {
        let answer = parse_offer(answer_sdp.as_bytes())?;
        if answer.fingerprints.is_empty() {
            return Err(IdentityError::NoFingerprints);
        }

        let token_header = format!(
            r#"{{"alg":"{JWS_ALGORITHM}","x5u":"{}"}}"#,
            self.public_spki_base64
        );
        let token_claims = format!(
            r#"{{"cpk":{},"exp":{},"iat":{}}}"#,
            self.public_jwk,
            now_unix_secs.saturating_add(SERVER_TOKEN_LIFETIME_SECS),
            now_unix_secs
        );
        let token = self.sign_compact(&token_header, &token_claims)?;

        let fingerprints_header = format!(r#"{{"alg":"{JWS_ALGORITHM}"}}"#);
        let canonical = canonical_fingerprints(&answer.fingerprints);
        let compact = self.sign_compact(&fingerprints_header, &canonical)?;
        let detached = detach(&compact).ok_or(IdentityError::SigningFailed)?;

        let assertion = serde_json::to_string(&Assertion {
            fingerprints: detached,
            token,
        })
        .map_err(|_| IdentityError::SigningFailed)?;
        let envelope = serde_json::to_vec(&Envelope {
            idp: Provider {
                domain: self.domain.clone(),
                protocol: PROVIDER_PROTOCOL.to_owned(),
            },
            assertion,
        })
        .map_err(|_| IdentityError::SigningFailed)?;

        insert_identity(&answer.sanitized_sdp, &STANDARD.encode(envelope))
            .ok_or(IdentityError::NoFingerprints)
    }

    fn sign_compact(&self, header: &str, claims: &str) -> Result<String, IdentityError> {
        let mut token = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header),
            URL_SAFE_NO_PAD.encode(claims)
        );
        let signature: Signature = self
            .key
            .try_sign(token.as_bytes())
            .map_err(|_| IdentityError::SigningFailed)?;
        token.push('.');
        token.push_str(&URL_SAFE_NO_PAD.encode(signature.to_bytes()));
        Ok(token)
    }
}

fn detach(compact: &str) -> Option<String> {
    let mut parts = compact.split('.');
    let (header, _payload, signature) = (parts.next()?, parts.next()?, parts.next()?);
    Some(format!("{header}..{signature}"))
}

fn insert_identity(sdp: &str, encoded: &str) -> Option<String> {
    let lines: Vec<&str> = sdp.split_inclusive('\n').collect();
    let first_media = lines
        .iter()
        .position(|line| line.starts_with(MEDIA_LINE_PREFIX))
        .unwrap_or(lines.len());
    let anchor = lines[..first_media]
        .iter()
        .rposition(|line| line.starts_with(FINGERPRINT_ATTRIBUTE))?;
    let ending = if lines[anchor].ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    let mut out = String::with_capacity(sdp.len() + encoded.len() + 16);
    for (index, line) in lines.iter().enumerate() {
        out.push_str(line);
        if index == anchor {
            if !line.ends_with('\n') {
                out.push_str(ending);
            }
            out.push_str(IDENTITY_ATTRIBUTE);
            out.push_str(encoded);
            out.push_str(ending);
        }
    }
    Some(out)
}
