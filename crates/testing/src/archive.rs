use std::io::Write;

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};

const VERSION: u16 = 20;
const DEFLATED: u16 = 8;

#[must_use]
pub fn zip_archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    let mut directory = Vec::new();
    for (path, content) in files {
        let place = archive.len() as u32;
        let mut checksum = Crc::new();
        checksum.update(content);
        let mut packed = DeflateEncoder::new(Vec::new(), Compression::default());
        let written = packed.write_all(content);
        let packed = written.and_then(|()| packed.finish()).unwrap_or_default();
        let mut described = Vec::new();
        described.extend(VERSION.to_le_bytes());
        described.extend(0_u16.to_le_bytes());
        described.extend(DEFLATED.to_le_bytes());
        described.extend([0; 4]);
        described.extend(checksum.sum().to_le_bytes());
        described.extend((packed.len() as u32).to_le_bytes());
        described.extend((content.len() as u32).to_le_bytes());
        described.extend((path.len() as u16).to_le_bytes());
        described.extend(0_u16.to_le_bytes());
        archive.extend(b"PK\x03\x04");
        archive.extend(&described);
        archive.extend(path.as_bytes());
        archive.extend(packed);
        directory.extend(b"PK\x01\x02");
        directory.extend(VERSION.to_le_bytes());
        directory.extend(described);
        directory.extend([0; 10]);
        directory.extend(place.to_le_bytes());
        directory.extend(path.as_bytes());
    }
    let start = archive.len() as u32;
    let count = files.len() as u16;
    archive.extend(&directory);
    archive.extend(b"PK\x05\x06");
    archive.extend([0; 4]);
    archive.extend(count.to_le_bytes());
    archive.extend(count.to_le_bytes());
    archive.extend((directory.len() as u32).to_le_bytes());
    archive.extend(start.to_le_bytes());
    archive.extend(0_u16.to_le_bytes());
    archive
}
