use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use bytes::Bytes;
use md5::{Digest, Md5};
use p384::PublicKey;
use p384::ecdsa::SigningKey;
use p384::pkcs8::DecodePublicKey;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;
use xo_binary::Reader;

use crate::crypto::public_key_spki_from_scalar;
use crate::error::ProtocolError;
use crate::handshake::MAX_LOGIN_REQUEST_BYTES;
use crate::jwt::{Jws, sign_es384};

pub const MOJANG_ROOT_PUBLIC_KEY: &str = "MHYwEAYHKoZIzj0CAQYFK4EEACIDYgAECRXueJeTDqNRRgJi/vlRufByu/2G0i2Ebt6YMar5QX/R0DIIyrJMcUpruK4QveTfJSTp3Shlq4Gk34cD/4GUWwkv0DVuzeuB+tXija7HBxii03NHDbPAD0AKnLr2wdAp";
pub const OIDC_AUDIENCE: &str = concat!("api:/", "/auth-minecraft-services/multiplayer");
pub const CLOCK_SKEW_SECS: i64 = 60;
pub const MAX_CHAIN_JSON_BYTES: usize = 64 * 1024;

const LEGACY_ISSUER: &str = "Mojang";
const XUID_UUID_NAMESPACE: &[u8] = b"pocket-auth-1-xuid:";
const MAX_DISPLAY_NAME_BYTES: usize = 16;
const AUTHENTICATION_FULL: u8 = 0;
const AUTHENTICATION_GUEST: u8 = 1;
const AUTHENTICATION_SELF_SIGNED: u8 = 2;

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum AuthError {
    #[error("invalid connection request length")]
    InvalidLength,
    #[error("connection request has trailing bytes")]
    TrailingBytes,
    #[error("invalid login json")]
    InvalidJson,
    #[error("guest authentication is not supported")]
    GuestNotSupported,
    #[error("unsupported authentication type: {0}")]
    UnsupportedAuthenticationType(u8),
    #[error("unexpected certificate chain length: {0}")]
    InvalidChainLength(usize),
    #[error("certificate chain is not rooted in the trusted key")]
    UntrustedChain,
    #[error("malformed token")]
    MalformedToken,
    #[error("unsupported token algorithm")]
    UnsupportedAlgorithm,
    #[error("invalid token signature")]
    InvalidSignature,
    #[error("invalid p-384 public key")]
    InvalidPublicKey,
    #[error("missing claim: {0}")]
    MissingClaim(&'static str),
    #[error("invalid token issuer")]
    InvalidIssuer,
    #[error("invalid token audience")]
    InvalidAudience,
    #[error("token has expired")]
    Expired,
    #[error("token is not yet valid")]
    NotYetValid,
    #[error("unauthenticated identity must not carry an xuid")]
    UnexpectedXuid,
    #[error("invalid display name")]
    InvalidDisplayName,
    #[error("invalid xuid")]
    InvalidXuid,
    #[error("invalid uuid")]
    InvalidUuid,
}

pub trait OidcTokenVerifier {
    fn trusts_issuer(&self, issuer: &str) -> bool;
    fn verify_rs256(&self, key_id: &str, signing_input: &[u8], signature: &[u8]) -> bool;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlayerIdentity {
    pub display_name: String,
    pub uuid: [u8; 16],
    pub xuid: Option<String>,
    pub play_fab_id: Option<String>,
    pub play_fab_title_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedLogin {
    pub identity: PlayerIdentity,
    pub xbox_authenticated: bool,
    pub client_public_key: Vec<u8>,
    pub client_data: Vec<u8>,
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "AuthenticationType")]
    authentication_type: Option<u8>,
    #[serde(rename = "Certificate")]
    certificate: Option<String>,
    #[serde(rename = "Token")]
    token: Option<String>,
    chain: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Certificate {
    chain: Vec<String>,
}

#[derive(Deserialize)]
struct TokenClaims {
    exp: Option<i64>,
    nbf: Option<i64>,
    iss: Option<String>,
    aud: Option<Value>,
    cpk: Option<String>,
    xid: Option<String>,
    xname: Option<String>,
    leguuid: Option<String>,
    mid: Option<String>,
    tid: Option<String>,
}

#[derive(Deserialize)]
struct ChainClaims {
    exp: Option<i64>,
    nbf: Option<i64>,
    iss: Option<String>,
    #[serde(rename = "identityPublicKey")]
    identity_public_key: Option<String>,
    #[serde(rename = "extraData")]
    extra_data: Option<ExtraData>,
}

#[derive(Deserialize)]
struct ExtraData {
    #[serde(rename = "XUID")]
    xuid: Option<String>,
    identity: String,
    #[serde(rename = "displayName")]
    display_name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedToken {
    pub identity: PlayerIdentity,
    pub client_public_key: Vec<u8>,
}

struct Authenticated {
    identity: PlayerIdentity,
    xbox_authenticated: bool,
    client_public_key: Vec<u8>,
}

pub struct LoginVerifier<V> {
    oidc: V,
    mojang_root: Vec<u8>,
}

impl<V: OidcTokenVerifier> LoginVerifier<V> {
    pub fn new(oidc: V) -> Result<Self, AuthError> {
        Ok(Self {
            oidc,
            mojang_root: decode_key(MOJANG_ROOT_PUBLIC_KEY)?,
        })
    }

    pub fn with_mojang_root(mut self, spki_der: &[u8]) -> Result<Self, AuthError> {
        PublicKey::from_public_key_der(spki_der).map_err(|_| AuthError::InvalidPublicKey)?;
        self.mojang_root = spki_der.to_vec();
        Ok(self)
    }

    pub fn verify(
        &self,
        connection_request: &[u8],
        now_unix_secs: i64,
    ) -> Result<VerifiedLogin, AuthError> {
        let (chain_json, client_jwt) = split_connection_request(connection_request)?;
        let envelope: Envelope =
            serde_json::from_slice(chain_json).map_err(|_| AuthError::InvalidJson)?;
        let authentication_type = envelope.authentication_type.unwrap_or(AUTHENTICATION_FULL);
        match authentication_type {
            AUTHENTICATION_FULL | AUTHENTICATION_SELF_SIGNED => {}
            AUTHENTICATION_GUEST => return Err(AuthError::GuestNotSupported),
            other => return Err(AuthError::UnsupportedAuthenticationType(other)),
        }

        let authenticated = match envelope.token.as_deref() {
            Some(token) if !token.is_empty() => {
                if authentication_type == AUTHENTICATION_FULL {
                    self.verify_full_token(token, now_unix_secs)?
                } else {
                    verify_self_signed_token(token, now_unix_secs)?
                }
            }
            _ => {
                let chain = match envelope.certificate {
                    Some(certificate) => {
                        serde_json::from_str::<Certificate>(&certificate)
                            .map_err(|_| AuthError::InvalidJson)?
                            .chain
                    }
                    None => envelope.chain.ok_or(AuthError::MissingClaim("chain"))?,
                };
                self.verify_chain(&chain, now_unix_secs)?
            }
        };

        let client_data = Jws::parse(client_jwt)?;
        client_data.verify_es384(&authenticated.client_public_key)?;

        Ok(VerifiedLogin {
            identity: authenticated.identity,
            xbox_authenticated: authenticated.xbox_authenticated,
            client_public_key: authenticated.client_public_key,
            client_data: client_data.into_payload(),
        })
    }

    pub fn verify_game_server_token(
        &self,
        token: &str,
        now_unix_secs: i64,
    ) -> Result<VerifiedToken, AuthError> {
        let authenticated = self.verify_full_token(token, now_unix_secs)?;
        Ok(VerifiedToken {
            identity: authenticated.identity,
            client_public_key: authenticated.client_public_key,
        })
    }

    fn verify_full_token(&self, token: &str, now: i64) -> Result<Authenticated, AuthError> {
        let jws = Jws::parse(token)?;
        jws.verify_rs256(|key_id, input, signature| {
            self.oidc.verify_rs256(key_id, input, signature)
        })?;
        let claims: TokenClaims = jws.claims()?;
        if !claims
            .iss
            .as_deref()
            .is_some_and(|issuer| self.oidc.trusts_issuer(issuer))
        {
            return Err(AuthError::InvalidIssuer);
        }
        check_token(&claims, now)?;

        let xuid = non_empty(claims.xid).ok_or(AuthError::MissingClaim("xid"))?;
        check_xuid(&xuid)?;
        let uuid = match non_empty(claims.leguuid) {
            Some(text) => parse_uuid(&text)?,
            None => uuid_from_xuid(&xuid),
        };
        let display_name = claims.xname.ok_or(AuthError::MissingClaim("xname"))?;
        check_display_name(&display_name)?;

        Ok(Authenticated {
            identity: PlayerIdentity {
                display_name,
                uuid,
                xuid: Some(xuid),
                play_fab_id: non_empty(claims.mid),
                play_fab_title_id: non_empty(claims.tid),
            },
            xbox_authenticated: true,
            client_public_key: decode_key(
                claims
                    .cpk
                    .as_deref()
                    .ok_or(AuthError::MissingClaim("cpk"))?,
            )?,
        })
    }

    fn verify_chain(&self, chain: &[String], now: i64) -> Result<Authenticated, AuthError> {
        match chain {
            [only] => {
                let jws = Jws::parse(only)?;
                let claims = verify_link(&jws, &decode_key(jws.x5u()?)?, now)?;
                legacy_identity(claims, false)
            }
            [first, second, third] => {
                let jws = Jws::parse(first)?;
                let claims = verify_link(&jws, &decode_key(jws.x5u()?)?, now)?;
                let root = next_key(&claims)?;
                if root != self.mojang_root {
                    return Err(AuthError::UntrustedChain);
                }

                let claims = verify_link(&Jws::parse(second)?, &root, now)?;
                check_legacy_issuer(&claims)?;
                let intermediate = next_key(&claims)?;

                let claims = verify_link(&Jws::parse(third)?, &intermediate, now)?;
                check_legacy_issuer(&claims)?;
                legacy_identity(claims, true)
            }
            _ => Err(AuthError::InvalidChainLength(chain.len())),
        }
    }
}

pub fn server_handshake_jwt(
    server_scalar: &[u8; 48],
    salt: &[u8; 16],
) -> Result<Bytes, ProtocolError> {
    let key =
        SigningKey::from_slice(server_scalar).map_err(|_| ProtocolError::InvalidPrivateKey)?;
    let x5u = STANDARD.encode(public_key_spki_from_scalar(server_scalar)?);
    let header = format!(r#"{{"alg":"ES384","x5u":"{x5u}"}}"#);
    let claims = format!(r#"{{"salt":"{}"}}"#, STANDARD_NO_PAD.encode(salt));
    sign_es384(&key, &header, &claims)
        .map(Bytes::from)
        .ok_or(ProtocolError::InvalidPrivateKey)
}

fn split_connection_request(request: &[u8]) -> Result<(&[u8], &str), AuthError> {
    if request.len() > MAX_LOGIN_REQUEST_BYTES {
        return Err(AuthError::InvalidLength);
    }
    let mut reader = Reader::new(request);
    let chain_json = read_section(&mut reader, MAX_CHAIN_JSON_BYTES)?;
    let client_jwt = read_section(&mut reader, MAX_LOGIN_REQUEST_BYTES)?;
    if !reader.is_empty() {
        return Err(AuthError::TrailingBytes);
    }
    let client_jwt = std::str::from_utf8(client_jwt).map_err(|_| AuthError::MalformedToken)?;
    Ok((chain_json, client_jwt))
}

fn read_section<'a>(reader: &mut Reader<'a>, max: usize) -> Result<&'a [u8], AuthError> {
    let declared = reader.read_i32_le().map_err(|_| AuthError::InvalidLength)?;
    let length = usize::try_from(declared).map_err(|_| AuthError::InvalidLength)?;
    if length == 0 || length > max {
        return Err(AuthError::InvalidLength);
    }
    reader
        .read_slice(length)
        .map_err(|_| AuthError::InvalidLength)
}

pub fn verify_self_signed_key(token: &str, now_unix_secs: i64) -> Result<Vec<u8>, AuthError> {
    let (claims, client_public_key) = open_self_signed(token)?;
    check_window(claims.nbf, claims.exp, now_unix_secs)?;
    Ok(client_public_key)
}

fn open_self_signed(token: &str) -> Result<(TokenClaims, Vec<u8>), AuthError> {
    let jws = Jws::parse(token)?;
    let claims: TokenClaims = jws.claims()?;
    let client_public_key = decode_key(
        claims
            .cpk
            .as_deref()
            .ok_or(AuthError::MissingClaim("cpk"))?,
    )?;
    jws.verify_es384(&client_public_key)?;
    Ok((claims, client_public_key))
}

fn verify_self_signed_token(token: &str, now: i64) -> Result<Authenticated, AuthError> {
    let (claims, client_public_key) = open_self_signed(token)?;
    check_token(&claims, now)?;

    let uuid = parse_uuid(
        claims
            .leguuid
            .as_deref()
            .ok_or(AuthError::MissingClaim("leguuid"))?,
    )?;
    let display_name = claims.xname.ok_or(AuthError::MissingClaim("xname"))?;
    check_display_name(&display_name)?;

    Ok(Authenticated {
        identity: PlayerIdentity {
            display_name,
            uuid,
            xuid: None,
            play_fab_id: non_empty(claims.mid),
            play_fab_title_id: non_empty(claims.tid),
        },
        xbox_authenticated: false,
        client_public_key,
    })
}

fn check_token(claims: &TokenClaims, now: i64) -> Result<(), AuthError> {
    let audience_matches = match &claims.aud {
        Some(Value::String(audience)) => audience == OIDC_AUDIENCE,
        Some(Value::Array(audiences)) => audiences
            .iter()
            .any(|audience| audience.as_str() == Some(OIDC_AUDIENCE)),
        _ => false,
    };
    if !audience_matches {
        return Err(AuthError::InvalidAudience);
    }
    check_window(claims.nbf, claims.exp, now)
}

fn check_window(nbf: Option<i64>, exp: Option<i64>, now: i64) -> Result<(), AuthError> {
    let exp = exp.ok_or(AuthError::MissingClaim("exp"))?;
    if now > exp.saturating_add(CLOCK_SKEW_SECS) {
        return Err(AuthError::Expired);
    }
    if nbf.is_some_and(|nbf| nbf > now.saturating_add(CLOCK_SKEW_SECS)) {
        return Err(AuthError::NotYetValid);
    }
    Ok(())
}

fn verify_link(jws: &Jws<'_>, key: &[u8], now: i64) -> Result<ChainClaims, AuthError> {
    jws.verify_es384(key)?;
    let claims: ChainClaims = jws.claims()?;
    check_window(claims.nbf, claims.exp, now)?;
    Ok(claims)
}

fn check_legacy_issuer(claims: &ChainClaims) -> Result<(), AuthError> {
    if claims.iss.as_deref() != Some(LEGACY_ISSUER) {
        return Err(AuthError::InvalidIssuer);
    }
    Ok(())
}

fn next_key(claims: &ChainClaims) -> Result<Vec<u8>, AuthError> {
    decode_key(
        claims
            .identity_public_key
            .as_deref()
            .ok_or(AuthError::MissingClaim("identityPublicKey"))?,
    )
}

fn legacy_identity(claims: ChainClaims, rooted: bool) -> Result<Authenticated, AuthError> {
    let client_public_key = next_key(&claims)?;
    let extra = claims
        .extra_data
        .ok_or(AuthError::MissingClaim("extraData"))?;
    let xuid = non_empty(extra.xuid);
    match (&xuid, rooted) {
        (Some(xuid), true) => check_xuid(xuid)?,
        (None, true) => return Err(AuthError::MissingClaim("XUID")),
        (Some(_), false) => return Err(AuthError::UnexpectedXuid),
        (None, false) => {}
    }
    check_display_name(&extra.display_name)?;

    Ok(Authenticated {
        identity: PlayerIdentity {
            uuid: parse_uuid(&extra.identity)?,
            display_name: extra.display_name,
            xuid,
            play_fab_id: None,
            play_fab_title_id: None,
        },
        xbox_authenticated: rooted,
        client_public_key,
    })
}

fn decode_key(encoded: &str) -> Result<Vec<u8>, AuthError> {
    STANDARD
        .decode(encoded)
        .map_err(|_| AuthError::InvalidPublicKey)
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|text| !text.is_empty())
}

fn check_display_name(name: &str) -> Result<(), AuthError> {
    let valid = !name.is_empty()
        && name.len() <= MAX_DISPLAY_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b' ')
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && !name.contains("  ");
    if valid {
        Ok(())
    } else {
        Err(AuthError::InvalidDisplayName)
    }
}

fn check_xuid(xuid: &str) -> Result<(), AuthError> {
    if xuid.bytes().all(|byte| byte.is_ascii_digit()) && xuid.parse::<i64>().is_ok() {
        Ok(())
    } else {
        Err(AuthError::InvalidXuid)
    }
}

pub fn parse_uuid(text: &str) -> Result<[u8; 16], AuthError> {
    if text.len() != 36 {
        return Err(AuthError::InvalidUuid);
    }
    let mut uuid = [0_u8; 16];
    let mut nibbles = 0_usize;
    for (index, byte) in text.bytes().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return Err(AuthError::InvalidUuid);
            }
            continue;
        }
        let digit = char::from(byte)
            .to_digit(16)
            .and_then(|digit| u8::try_from(digit).ok())
            .ok_or(AuthError::InvalidUuid)?;
        uuid[nibbles / 2] = (uuid[nibbles / 2] << 4) | digit;
        nibbles += 1;
    }
    if uuid == [0; 16] {
        return Err(AuthError::InvalidUuid);
    }
    Ok(uuid)
}

fn uuid_from_xuid(xuid: &str) -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(XUID_UUID_NAMESPACE);
    hasher.update(xuid.as_bytes());
    let mut uuid: [u8; 16] = hasher.finalize().into();
    uuid[6] = (uuid[6] & 0x0f) | 0x30;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    uuid
}
