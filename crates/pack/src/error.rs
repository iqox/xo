use thiserror::Error;

use crate::archive::{MAX_PACK_FILES, MAX_UNPACKED_BYTES};
use crate::pack::{KEY_BYTES, MAX_PACK_BYTES, MAX_PACKS, MAX_TOTAL_BYTES};

#[derive(Debug, Error)]
pub enum PackError {
    #[error("it has more than {MAX_PACK_BYTES} bytes")]
    TooLarge,
    #[error("it is not a zip file, or it is damaged")]
    NotAnArchive,
    #[error("it has more than {MAX_PACK_FILES} files")]
    TooManyFiles,
    #[error("its files need more than {MAX_UNPACKED_BYTES} bytes when they are unpacked")]
    UnpacksTooLarge,
    #[error("the path {0:?} is not allowed inside a pack")]
    WrongPath(String),
    #[error("the file {0:?} is in it twice")]
    RepeatedFile(String),
    #[error("the file {0:?} is compressed or protected in a way the game does not read")]
    UnsupportedFile(String),
    #[error("the file {0:?} is damaged")]
    DamagedFile(String),
    #[error("it has no manifest.json in its first folder")]
    NoManifest,
    #[error("it has more than one manifest.json, use one file for each pack")]
    SeveralManifests,
    #[error("its manifest.json cannot be read: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("the `{0}` of its manifest.json is missing or wrong")]
    WrongManifest(&'static str),
    #[error("it is not a resource pack, only resource packs can be sent")]
    NotResources,
    #[error("its key must have {KEY_BYTES} letters or digits")]
    WrongKey,
    #[error("{0:?} is not an address that starts with http or https")]
    WrongAddress(String),
    #[error("there are more than {MAX_PACKS} packs")]
    TooManyPacks,
    #[error("all the packs together have more than {MAX_TOTAL_BYTES} bytes")]
    TotalTooLarge,
    #[error("two packs have the identifier {0}")]
    RepeatedPack(String),
}
