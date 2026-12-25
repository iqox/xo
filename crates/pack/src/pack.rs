use std::sync::Arc;

use bytes::Bytes;
use sha2::{Digest, Sha256};
use xo_protocol::{OfferedPack, PackOffer, uuid_text};

use crate::archive::{ManifestFile, inspect};
use crate::error::PackError;
use crate::manifest::{Manifest, read_manifest};

pub const MAX_PACKS: usize = 16;
pub const MAX_PACK_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
pub const KEY_BYTES: usize = 32;
pub const MAX_ADDRESS_BYTES: usize = 1_024;

const ADDRESS_STARTS: [&str; 2] = ["http:\x2f/", "https:\x2f/"];

#[derive(Clone, Debug)]
pub struct Pack {
    name: String,
    offered: OfferedPack,
    archive: Bytes,
    sha256: [u8; 32],
    is_in_folder: bool,
}

impl Pack {
    pub fn read(archive: Bytes) -> Result<Self, PackError> {
        if archive.len() > MAX_PACK_BYTES {
            return Err(PackError::TooLarge);
        }
        let ManifestFile { text, is_in_folder } = inspect(&archive)?;
        let Manifest {
            name,
            uuid,
            version,
        } = read_manifest(&text)?;
        Ok(Self {
            name,
            offered: OfferedPack {
                uuid,
                version,
                size: archive.len() as u64,
                key: String::new(),
                address: String::new(),
            },
            sha256: Sha256::digest(&archive).into(),
            archive,
            is_in_folder,
        })
    }

    pub fn with_key(mut self, key: &str) -> Result<Self, PackError> {
        if key.len() != KEY_BYTES || !key.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(PackError::WrongKey);
        }
        key.clone_into(&mut self.offered.key);
        Ok(self)
    }

    pub fn with_address(mut self, address: &str) -> Result<Self, PackError> {
        let is_valid = ADDRESS_STARTS
            .iter()
            .any(|start| address.starts_with(start))
            && address.len() <= MAX_ADDRESS_BYTES
            && address.bytes().all(|byte| byte.is_ascii_graphic());
        if !is_valid {
            return Err(PackError::WrongAddress(address.to_owned()));
        }
        address.clone_into(&mut self.offered.address);
        Ok(self)
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn offered(&self) -> &OfferedPack {
        &self.offered
    }

    #[must_use]
    pub fn archive(&self) -> &Bytes {
        &self.archive
    }

    #[must_use]
    pub fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }

    #[must_use]
    pub fn is_in_folder(&self) -> bool {
        self.is_in_folder
    }
}

#[derive(Clone, Debug, Default)]
pub struct PackSet {
    packs: Vec<Pack>,
    offer: Arc<PackOffer>,
}

impl PackSet {
    pub fn new(packs: Vec<Pack>, is_required: bool) -> Result<Self, PackError> {
        if packs.len() > MAX_PACKS {
            return Err(PackError::TooManyPacks);
        }
        if packs.iter().map(|pack| pack.archive.len()).sum::<usize>() > MAX_TOTAL_BYTES {
            return Err(PackError::TotalTooLarge);
        }
        for (index, pack) in packs.iter().enumerate() {
            let uuid = pack.offered.uuid;
            if packs[..index]
                .iter()
                .any(|other| other.offered.uuid == uuid)
            {
                return Err(PackError::RepeatedPack(uuid_text(uuid)));
            }
        }
        let offer = PackOffer {
            is_required: is_required && !packs.is_empty(),
            packs: packs.iter().map(|pack| pack.offered.clone()).collect(),
        };
        Ok(Self {
            packs,
            offer: Arc::new(offer),
        })
    }

    #[must_use]
    pub fn packs(&self) -> &[Pack] {
        &self.packs
    }

    #[must_use]
    pub fn offer(&self) -> &Arc<PackOffer> {
        &self.offer
    }
}
