use serde::Deserialize;
use xo_protocol::parse_uuid;

use crate::error::PackError;

pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

const RESOURCES: &str = "resources";
const MAX_NAME_CHARACTERS: usize = 64;

#[derive(Deserialize)]
struct Written {
    header: Header,
    modules: Vec<Module>,
}

#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    name: String,
    uuid: String,
    version: Version,
}

#[derive(Deserialize)]
struct Module {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Version {
    Numbers([u16; 3]),
    Text(String),
}

pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) uuid: [u8; 16],
    pub(crate) version: String,
}

pub(crate) fn read_manifest(text: &[u8]) -> Result<Manifest, PackError> {
    let written: Written = serde_json::from_slice(&without_comments(text))?;
    if written.modules.is_empty() {
        return Err(PackError::WrongManifest("modules"));
    }
    if written
        .modules
        .iter()
        .any(|module| module.kind != RESOURCES)
    {
        return Err(PackError::NotResources);
    }
    let header = written.header;
    let [major, minor, patch] = match header.version {
        Version::Numbers(numbers) => numbers,
        Version::Text(text) => numbers(&text).ok_or(PackError::WrongManifest("header.version"))?,
    };
    let uuid = parse_uuid(&header.uuid);
    let name = header.name.chars().filter(|letter| !letter.is_control());
    Ok(Manifest {
        name: name.take(MAX_NAME_CHARACTERS).collect(),
        uuid: uuid.map_err(|_| PackError::WrongManifest("header.uuid"))?,
        version: format!("{major}.{minor}.{patch}"),
    })
}

fn numbers(text: &str) -> Option<[u16; 3]> {
    let mut parts = text.trim().split('.');
    let mut numbers = [parts.next()?.parse().ok()?, 0, 0];
    for number in &mut numbers[1..] {
        *number = parts.next().map_or(Some(0), |part| part.parse().ok())?;
    }
    parts.next().is_none().then_some(numbers)
}

fn without_comments(text: &[u8]) -> Vec<u8> {
    let mut rest = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let mut clean = Vec::with_capacity(rest.len());
    let mut is_quoted = false;
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        match (is_quoted, byte, after.first()) {
            (true, b'\\', Some(&escaped)) => {
                clean.extend([byte, escaped]);
                rest = &after[1..];
            }
            (_, b'"', _) => {
                is_quoted = !is_quoted;
                clean.push(byte);
            }
            (false, b'/', Some(b'/')) => {
                let line = after.iter().position(|byte| *byte == b'\n');
                rest = line.map_or(&[], |end| &after[end..]);
            }
            (false, b'/', Some(b'*')) => {
                let block = after[1..].windows(2).position(|pair| pair == b"*\x2f");
                rest = block.map_or(&[], |end| &after[end + 3..]);
            }
            _ => clean.push(byte),
        }
    }
    clean
}
