use std::collections::BTreeSet;
use std::io::Read;

use flate2::Crc;
use flate2::read::DeflateDecoder;

use crate::error::PackError;
use crate::manifest::MAX_MANIFEST_BYTES;

pub const MAX_PACK_FILES: usize = 16_384;
pub const MAX_PATH_BYTES: usize = 512;
pub const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

const MANIFEST: &str = "manifest.json";
const END_SIGNATURE: u32 = 0x0605_4b50;
const ENTRY_SIGNATURE: u32 = 0x0201_4b50;
const FILE_SIGNATURE: u32 = 0x0403_4b50;
const END_BYTES: usize = 22;
const ENTRY_BYTES: usize = 46;
const FILE_BYTES: usize = 30;
const PROTECTED: u16 = 1;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
const FILE_KIND: u32 = 0xf000;
const SYMBOLIC_LINK: u32 = 0xa000;
const BUFFER_BYTES: usize = 32 * 1024;

pub(crate) struct ManifestFile {
    pub(crate) text: Vec<u8>,
    pub(crate) is_in_folder: bool,
}

struct Entry<'a> {
    path: &'a str,
    is_deflated: bool,
    checksum: u32,
    size: u64,
    data: &'a [u8],
}

struct Directory<'a> {
    files: usize,
    entries: &'a [u8],
    start: usize,
}

pub(crate) fn inspect(archive: &[u8]) -> Result<ManifestFile, PackError> {
    let entries = entries(archive)?;
    let depth = |path: &str| path.matches('/').count();
    let is_manifest = |path: &str| path.rsplit('/').next() == Some(MANIFEST);
    let manifests = entries.iter().map(|entry| entry.path);
    let manifests = manifests.filter(|path| is_manifest(path));
    let shallowest = manifests.clone().map(depth).min();
    let shallowest = shallowest.filter(|depth| *depth <= 1);
    let shallowest = shallowest.ok_or(PackError::NoManifest)?;
    let mut manifests = manifests.filter(|path| depth(path) == shallowest);
    let manifest = manifests.next().ok_or(PackError::NoManifest)?;
    if manifests.next().is_some() {
        return Err(PackError::SeveralManifests);
    }
    let mut text = Vec::new();
    for entry in &entries {
        let is_manifest = entry.path == manifest;
        if is_manifest && entry.size > MAX_MANIFEST_BYTES {
            return Err(PackError::WrongManifest("size"));
        }
        entry.unpack(is_manifest.then_some(&mut text))?;
    }
    Ok(ManifestFile {
        text,
        is_in_folder: shallowest > 0,
    })
}

fn entries(archive: &[u8]) -> Result<Vec<Entry<'_>>, PackError> {
    let directory = directory(archive).ok_or(PackError::NotAnArchive)?;
    if directory.files > MAX_PACK_FILES {
        return Err(PackError::TooManyFiles);
    }
    let files = archive
        .get(..directory.start)
        .ok_or(PackError::NotAnArchive)?;
    let mut rest = directory.entries;
    let mut entries = Vec::with_capacity(directory.files);
    let mut paths = BTreeSet::new();
    let mut taken = Vec::with_capacity(directory.files);
    let mut unpacked = 0;
    for _ in 0..directory.files {
        let (entry, place) = read_entry(files, &mut rest)?;
        if !paths.insert(entry.path) {
            return Err(PackError::RepeatedFile(entry.path.to_owned()));
        }
        unpacked += entry.size;
        if unpacked > MAX_UNPACKED_BYTES {
            return Err(PackError::UnpacksTooLarge);
        }
        taken.push(place);
        entries.push(entry);
    }
    taken.sort_unstable();
    let overlaps = taken.windows(2).any(|pair| pair[0].1 > pair[1].0);
    if overlaps || !rest.is_empty() {
        return Err(PackError::NotAnArchive);
    }
    Ok(entries)
}

fn directory(archive: &[u8]) -> Option<Directory<'_>> {
    let last = archive.len().checked_sub(END_BYTES)?;
    let first = last.saturating_sub(usize::from(u16::MAX));
    let end = (first..=last).rev().find(|&at| {
        u32_at(archive, at) == Some(END_SIGNATURE)
            && u16_at(archive, at + 20).map(usize::from) == Some(last - at)
    })?;
    let is_whole =
        u32_at(archive, end + 4)? == 0 && u16_at(archive, end + 8)? == u16_at(archive, end + 10)?;
    let files = usize::from(u16_at(archive, end + 10)?);
    let size = size_at(archive, end + 12)?;
    let start = size_at(archive, end + 16)?;
    let stop = start.checked_add(size)?;
    let entries = archive.get(..end)?.get(start..stop)?;
    is_whole.then_some(Directory {
        files,
        entries,
        start,
    })
}

fn read_entry<'a>(
    files: &'a [u8],
    rest: &mut &'a [u8],
) -> Result<(Entry<'a>, (usize, usize)), PackError> {
    let entry = *rest;
    let header = entry.get(..ENTRY_BYTES).ok_or(PackError::NotAnArchive)?;
    let short = |at| u16_at(header, at).ok_or(PackError::NotAnArchive);
    let long = |at| u32_at(header, at).ok_or(PackError::NotAnArchive);
    let path_end = ENTRY_BYTES + usize::from(short(28)?);
    let entry_end = path_end + usize::from(short(30)?) + usize::from(short(32)?);
    let path = entry.get(ENTRY_BYTES..path_end);
    let path = path.ok_or(PackError::NotAnArchive)?;
    *rest = entry.get(entry_end..).ok_or(PackError::NotAnArchive)?;
    if long(0)? != ENTRY_SIGNATURE {
        return Err(PackError::NotAnArchive);
    }
    let path = checked_path(path)?;
    let method = short(10)?;
    let is_link = (long(38)? >> 16) & FILE_KIND == SYMBOLIC_LINK;
    if short(8)? & PROTECTED != 0 || is_link || ![STORED, DEFLATED].contains(&method) {
        return Err(PackError::UnsupportedFile(path.to_owned()));
    }
    let damaged = || PackError::DamagedFile(path.to_owned());
    let place = size_at(header, 42).ok_or_else(damaged)?;
    let packed = size_at(header, 20).ok_or_else(damaged)?;
    let file = files.get(place..).ok_or_else(damaged)?;
    let start = file_data(file, path, method).ok_or_else(damaged)?;
    let data = start.checked_add(packed).and_then(|end| {
        let data = file.get(start..end)?;
        Some((data, place + end))
    });
    let (data, end) = data.ok_or_else(damaged)?;
    let entry = Entry {
        path,
        is_deflated: method == DEFLATED,
        checksum: long(16)?,
        size: u64::from(long(24)?),
        data,
    };
    Ok((entry, (place, end)))
}

fn file_data(file: &[u8], path: &str, method: u16) -> Option<usize> {
    let is_same = u32_at(file, 0)? == FILE_SIGNATURE && u16_at(file, 8)? == method;
    let path_end = FILE_BYTES + usize::from(u16_at(file, 26)?);
    let written = file.get(FILE_BYTES..path_end)?;
    (is_same && written == path.as_bytes()).then_some(path_end + usize::from(u16_at(file, 28)?))
}

fn checked_path(bytes: &[u8]) -> Result<&str, PackError> {
    let wrong = || {
        let shown = bytes.get(..MAX_PATH_BYTES).unwrap_or(bytes);
        PackError::WrongPath(String::from_utf8_lossy(shown).into_owned())
    };
    let path = std::str::from_utf8(bytes).map_err(|_| wrong())?;
    let is_odd = |letter: char| letter.is_control() || matches!(letter, '\\' | ':');
    let folders = path.strip_suffix('/').unwrap_or(path);
    let leaves = folders
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..");
    if path.len() > MAX_PATH_BYTES || leaves || path.contains(is_odd) {
        return Err(wrong());
    }
    Ok(path)
}

impl Entry<'_> {
    fn unpack(&self, mut kept: Option<&mut Vec<u8>>) -> Result<(), PackError> {
        let damaged = || PackError::DamagedFile(self.path.to_owned());
        let mut unpacked: Box<dyn Read + '_> = if self.is_deflated {
            Box::new(DeflateDecoder::new(self.data))
        } else {
            Box::new(self.data)
        };
        let mut buffer = [0; BUFFER_BYTES];
        let mut checksum = Crc::new();
        let mut size = 0;
        loop {
            let count = unpacked.read(&mut buffer).map_err(|_| damaged())?;
            let Some(bytes) = buffer.get(..count).filter(|bytes| !bytes.is_empty()) else {
                break;
            };
            size += bytes.len() as u64;
            if size > self.size {
                return Err(damaged());
            }
            checksum.update(bytes);
            if let Some(kept) = &mut kept {
                kept.extend_from_slice(bytes);
            }
        }
        if size == self.size && checksum.sum() == self.checksum {
            Ok(())
        } else {
            Err(damaged())
        }
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..)?.first_chunk()?;
    Some(u16::from_le_bytes(*bytes))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..)?.first_chunk()?;
    Some(u32::from_le_bytes(*bytes))
}

fn size_at(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32_at(bytes, at)?).ok()
}
