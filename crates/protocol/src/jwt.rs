use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p384::PublicKey;
use p384::ecdsa::signature::{Signer, Verifier};
use p384::ecdsa::{Signature, SigningKey, VerifyingKey};
use p384::pkcs8::DecodePublicKey;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::auth::AuthError;

const ES384: &str = "ES384";
const RS256: &str = "RS256";

#[derive(Deserialize)]
struct Header {
    alg: String,
    x5u: Option<String>,
    kid: Option<String>,
}

pub(crate) struct Jws<'a> {
    header: Header,
    payload: Vec<u8>,
    signing_input: &'a [u8],
    signature: Vec<u8>,
}

impl<'a> Jws<'a> {
    pub(crate) fn parse(token: &'a str) -> Result<Self, AuthError> {
        let (signing_input, signature) = token.rsplit_once('.').ok_or(AuthError::MalformedToken)?;
        let (header, payload) = signing_input
            .split_once('.')
            .ok_or(AuthError::MalformedToken)?;
        let header = serde_json::from_slice(&decode_segment(header)?)
            .map_err(|_| AuthError::MalformedToken)?;
        Ok(Self {
            header,
            payload: decode_segment(payload)?,
            signing_input: signing_input.as_bytes(),
            signature: decode_segment(signature)?,
        })
    }

    pub(crate) fn x5u(&self) -> Result<&str, AuthError> {
        self.header
            .x5u
            .as_deref()
            .ok_or(AuthError::MissingClaim("x5u"))
    }

    pub(crate) fn claims<T: DeserializeOwned>(&self) -> Result<T, AuthError> {
        serde_json::from_slice(&self.payload).map_err(|_| AuthError::InvalidJson)
    }

    pub(crate) fn into_payload(self) -> Vec<u8> {
        self.payload
    }

    pub(crate) fn verify_es384(&self, public_spki: &[u8]) -> Result<(), AuthError> {
        if self.header.alg != ES384 {
            return Err(AuthError::UnsupportedAlgorithm);
        }
        let public =
            PublicKey::from_public_key_der(public_spki).map_err(|_| AuthError::InvalidPublicKey)?;
        let signature =
            Signature::from_slice(&self.signature).map_err(|_| AuthError::InvalidSignature)?;
        VerifyingKey::from(public)
            .verify(self.signing_input, &signature)
            .map_err(|_| AuthError::InvalidSignature)
    }

    pub(crate) fn verify_rs256(
        &self,
        verify: impl FnOnce(&str, &[u8], &[u8]) -> bool,
    ) -> Result<(), AuthError> {
        if self.header.alg != RS256 {
            return Err(AuthError::UnsupportedAlgorithm);
        }
        let key_id = self
            .header
            .kid
            .as_deref()
            .ok_or(AuthError::MissingClaim("kid"))?;
        if verify(key_id, self.signing_input, &self.signature) {
            Ok(())
        } else {
            Err(AuthError::InvalidSignature)
        }
    }
}

pub(crate) fn sign_es384(key: &SigningKey, header: &str, claims: &str) -> Option<String> {
    let mut token = URL_SAFE_NO_PAD.encode(header);
    token.push('.');
    URL_SAFE_NO_PAD.encode_string(claims, &mut token);
    let signature: Signature = key.try_sign(token.as_bytes()).ok()?;
    token.push('.');
    URL_SAFE_NO_PAD.encode_string(signature.to_bytes(), &mut token);
    Some(token)
}

fn decode_segment(segment: &str) -> Result<Vec<u8>, AuthError> {
    URL_SAFE_NO_PAD
        .decode(segment)
        .map_err(|_| AuthError::MalformedToken)
}
