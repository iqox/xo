use aes::Aes256;
use bytes::BytesMut;
use ctr::Ctr32BE;
use ctr::cipher::{KeyIvInit, StreamCipher};
use p384::ecdh::diffie_hellman;
use p384::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePublicKey};
use p384::{PublicKey, SecretKey};
use sha2::{Digest, Sha256};

use crate::error::ProtocolError;

pub const ENCRYPTION_KEY_LEN: usize = 32;
pub const ENCRYPTION_TRAILER_LEN: usize = 8;

#[must_use]
pub fn derive_key_from_secret(shared_secret: &[u8], salt: &[u8]) -> [u8; ENCRYPTION_KEY_LEN] {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(shared_secret);
    hasher.finalize().into()
}

pub fn derive_shared_key(
    server_private_pkcs8: &[u8],
    client_public_spki: &[u8],
    salt: &[u8],
) -> Result<[u8; ENCRYPTION_KEY_LEN], ProtocolError> {
    let secret = SecretKey::from_pkcs8_der(server_private_pkcs8)
        .map_err(|_| ProtocolError::InvalidPrivateKey)?;
    derive_ecdh_key(&secret, client_public_spki, salt)
}

pub fn derive_shared_key_from_scalar(
    server_scalar: &[u8; 48],
    client_public_spki: &[u8],
    salt: &[u8],
) -> Result<[u8; ENCRYPTION_KEY_LEN], ProtocolError> {
    let secret =
        SecretKey::from_slice(server_scalar).map_err(|_| ProtocolError::InvalidPrivateKey)?;
    derive_ecdh_key(&secret, client_public_spki, salt)
}

pub fn public_key_spki_from_scalar(scalar: &[u8; 48]) -> Result<Vec<u8>, ProtocolError> {
    let secret = SecretKey::from_slice(scalar).map_err(|_| ProtocolError::InvalidPrivateKey)?;
    let der = secret
        .public_key()
        .to_public_key_der()
        .map_err(|_| ProtocolError::InvalidPrivateKey)?;
    Ok(der.as_bytes().to_vec())
}

fn derive_ecdh_key(
    secret: &SecretKey,
    client_public_spki: &[u8],
    salt: &[u8],
) -> Result<[u8; ENCRYPTION_KEY_LEN], ProtocolError> {
    let public = PublicKey::from_public_key_der(client_public_spki)
        .map_err(|_| ProtocolError::InvalidPublicKey)?;
    let shared = diffie_hellman(secret.to_nonzero_scalar(), public.as_affine());
    Ok(derive_key_from_secret(
        shared.raw_secret_bytes().as_slice(),
        salt,
    ))
}

pub struct PacketCipher {
    key: [u8; ENCRYPTION_KEY_LEN],
    encrypt_stream: Ctr32BE<Aes256>,
    decrypt_stream: Ctr32BE<Aes256>,
    encrypt_counter: u64,
    decrypt_counter: u64,
}

impl PacketCipher {
    #[must_use]
    pub fn new(key: [u8; ENCRYPTION_KEY_LEN]) -> Self {
        let mut iv = [0_u8; 16];
        iv[..12].copy_from_slice(&key[..12]);
        iv[15] = 2;
        Self {
            key,
            encrypt_stream: Ctr32BE::<Aes256>::new(&key.into(), &iv.into()),
            decrypt_stream: Ctr32BE::<Aes256>::new(&key.into(), &iv.into()),
            encrypt_counter: 0,
            decrypt_counter: 0,
        }
    }

    pub fn encrypt_in_place(&mut self, buf: &mut BytesMut) -> Result<(), ProtocolError> {
        self.encrypt_suffix_in_place(buf, 0)
    }

    pub fn encrypt_suffix_in_place(
        &mut self,
        buf: &mut BytesMut,
        offset: usize,
    ) -> Result<(), ProtocolError> {
        let start = offset.min(buf.len());
        let trailer = compute_trailer(self.encrypt_counter, &buf[start..], &self.key);
        self.encrypt_counter = self.encrypt_counter.wrapping_add(1);
        buf.extend_from_slice(&trailer);
        self.encrypt_stream
            .try_apply_keystream(&mut buf[start..])
            .map_err(|_| ProtocolError::EncryptionExhausted)
    }

    pub fn decrypt_in_place(&mut self, buf: &mut Vec<u8>) -> Result<(), ProtocolError> {
        if buf.len() < ENCRYPTION_TRAILER_LEN {
            return Err(ProtocolError::EncryptedPayloadTooShort);
        }
        self.decrypt_stream
            .try_apply_keystream(buf)
            .map_err(|_| ProtocolError::EncryptionExhausted)?;
        let payload_len = buf.len() - ENCRYPTION_TRAILER_LEN;
        let expected = compute_trailer(self.decrypt_counter, &buf[..payload_len], &self.key);
        self.decrypt_counter = self.decrypt_counter.wrapping_add(1);
        if !ct_eq_8(&expected, &buf[payload_len..]) {
            return Err(ProtocolError::InvalidPacketChecksum);
        }
        buf.truncate(payload_len);
        Ok(())
    }
}

fn compute_trailer(
    counter: u64,
    plaintext: &[u8],
    key: &[u8; ENCRYPTION_KEY_LEN],
) -> [u8; ENCRYPTION_TRAILER_LEN] {
    let mut hasher = Sha256::new();
    hasher.update(counter.to_le_bytes());
    hasher.update(plaintext);
    hasher.update(key);
    let digest = hasher.finalize();
    let mut trailer = [0_u8; ENCRYPTION_TRAILER_LEN];
    trailer.copy_from_slice(&digest[..ENCRYPTION_TRAILER_LEN]);
    trailer
}

fn ct_eq_8(lhs: &[u8; ENCRYPTION_TRAILER_LEN], rhs: &[u8]) -> bool {
    if rhs.len() != ENCRYPTION_TRAILER_LEN {
        return false;
    }
    let mut diff = 0_u8;
    for index in 0..ENCRYPTION_TRAILER_LEN {
        diff |= lhs[index] ^ rhs[index];
    }
    diff == 0
}
