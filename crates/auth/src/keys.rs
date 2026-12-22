use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rsa::pkcs1v15::{Signature, VerifyingKey};
use rsa::signature::Verifier;
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PublicKey};
use serde::Deserialize;
use sha2::Sha256;
use thiserror::Error;

pub const MAX_JWKS_KEYS: usize = 32;
pub const MIN_RSA_MODULUS_BITS: u32 = 2048;

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum KeyError {
    #[error("invalid json document")]
    InvalidJson,
    #[error("document is missing a required field: {0}")]
    MissingField(&'static str),
    #[error("jwks holds more than {MAX_JWKS_KEYS} keys")]
    TooManyKeys,
    #[error("duplicate key id: {0}")]
    DuplicateKeyId(String),
    #[error("jwks has no usable rsa signing key")]
    NoUsableKeys,
    #[error("url is not https or loopback http: {0}")]
    InsecureUrl(String),
    #[error("http request failed")]
    Request,
    #[error("http status {0}")]
    Status(u16),
    #[error("http response exceeds limit of {limit} bytes")]
    ResponseTooLarge { limit: usize },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct OpenIdConfiguration {
    pub issuer: String,
    pub jwks_uri: String,
}

#[derive(Deserialize)]
struct Discovery {
    result: DiscoveryResult,
}

#[derive(Deserialize)]
struct DiscoveryResult {
    #[serde(rename = "serviceEnvironments")]
    service_environments: ServiceEnvironments,
}

#[derive(Deserialize)]
struct ServiceEnvironments {
    auth: AuthEnvironments,
}

#[derive(Deserialize)]
struct AuthEnvironments {
    prod: AuthEnvironment,
}

#[derive(Deserialize)]
struct AuthEnvironment {
    #[serde(rename = "serviceUri")]
    service_uri: String,
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    kid: Option<String>,
    kty: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    n: Option<String>,
    e: Option<String>,
}

pub fn parse_discovery(body: &[u8]) -> Result<String, KeyError> {
    let discovery: Discovery = serde_json::from_slice(body).map_err(|_| KeyError::InvalidJson)?;
    non_empty(
        discovery.result.service_environments.auth.prod.service_uri,
        "serviceUri",
    )
}

pub fn parse_openid_configuration(body: &[u8]) -> Result<OpenIdConfiguration, KeyError> {
    let configuration: OpenIdConfiguration =
        serde_json::from_slice(body).map_err(|_| KeyError::InvalidJson)?;
    Ok(OpenIdConfiguration {
        issuer: non_empty(configuration.issuer, "issuer")?,
        jwks_uri: non_empty(configuration.jwks_uri, "jwks_uri")?,
    })
}

#[derive(Clone, Debug)]
pub struct OidcKeySet {
    keys: BTreeMap<String, VerifyingKey<Sha256>>,
}

impl OidcKeySet {
    pub fn from_jwks(body: &[u8]) -> Result<Self, KeyError> {
        let jwks: Jwks = serde_json::from_slice(body).map_err(|_| KeyError::InvalidJson)?;
        if jwks.keys.len() > MAX_JWKS_KEYS {
            return Err(KeyError::TooManyKeys);
        }

        let mut keys = BTreeMap::new();
        for jwk in jwks.keys {
            let Some((key_id, key)) = signing_key(jwk) else {
                continue;
            };
            if keys.insert(key_id.clone(), key).is_some() {
                return Err(KeyError::DuplicateKeyId(key_id));
            }
        }
        if keys.is_empty() {
            return Err(KeyError::NoUsableKeys);
        }
        Ok(Self { keys })
    }

    #[must_use]
    pub fn contains(&self, key_id: &str) -> bool {
        self.keys.contains_key(key_id)
    }

    #[must_use]
    pub fn verify(&self, key_id: &str, signing_input: &[u8], signature: &[u8]) -> bool {
        let Some(key) = self.keys.get(key_id) else {
            return false;
        };
        Signature::try_from(signature)
            .is_ok_and(|signature| key.verify(signing_input, &signature).is_ok())
    }
}

fn signing_key(jwk: Jwk) -> Option<(String, VerifyingKey<Sha256>)> {
    if jwk.kty.as_deref() != Some("RSA") || jwk.usage.as_deref() != Some("sig") {
        return None;
    }
    let modulus = BoxedUint::from_be_slice_vartime(&URL_SAFE_NO_PAD.decode(jwk.n?).ok()?);
    let exponent = BoxedUint::from_be_slice_vartime(&URL_SAFE_NO_PAD.decode(jwk.e?).ok()?);
    let key = PublicKey::new(modulus, exponent).ok()?;
    if key.n().bit_width() < MIN_RSA_MODULUS_BITS {
        return None;
    }
    Some((jwk.kid?, VerifyingKey::new(key)))
}

fn non_empty(value: String, field: &'static str) -> Result<String, KeyError> {
    if value.is_empty() {
        Err(KeyError::MissingField(field))
    } else {
        Ok(value)
    }
}
