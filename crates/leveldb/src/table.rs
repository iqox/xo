use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use flate2::read::{DeflateDecoder, ZlibDecoder};
use xo_binary::Reader;

use crate::checksum::masked_crc32c;
use crate::error::{Damage, LevelDbError};

pub const MAX_BLOCK_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_KEY_BYTES: usize = 4 * 1024;

const FOOTER_BYTES: usize = 48;
const TRAILER_BYTES: usize = 5;
const MAGIC: u64 = 0xdb47_7524_8b80_fb57;

const UNCOMPRESSED: u8 = 0;
const ZLIB: u8 = 2;
const RAW_DEFLATE: u8 = 4;

pub(crate) type VisitEntry<'a, E> = dyn FnMut(&[u8], u64, &[u8]) -> Result<(), E> + 'a;

#[derive(Clone, Copy)]
struct BlockHandle {
    offset: u64,
    length: u64,
}

impl BlockHandle {
    fn read(reader: &mut Reader<'_>) -> Result<Self, Damage> {
        Ok(Self {
            offset: reader.read_var_u64()?,
            length: reader.read_var_u64()?,
        })
    }
}

pub(crate) struct Table {
    name: String,
    file: File,
    size: u64,
}

impl Table {
    pub(crate) fn new(name: String, file: File) -> Result<Self, LevelDbError> {
        let size = match file.metadata() {
            Ok(metadata) => metadata.len(),
            Err(source) => return Err(LevelDbError::File { file: name, source }),
        };
        Ok(Self { name, file, size })
    }

    pub(crate) fn visit<E: From<LevelDbError>>(
        &mut self,
        visit: &mut VisitEntry<'_, E>,
    ) -> Result<(), E> {
        let index = self.index()?;
        let damaged = |damage: Damage| damage.of(&self.name);
        let mut blocks: Vec<BlockHandle> = Vec::new();
        let mut free_from = 0;
        for_each_entry(&index, |_, handle| {
            let handle = BlockHandle::read(&mut Reader::new(handle))?;
            if handle.offset < free_from {
                return Err(Damage::BlockOrder);
            }
            free_from = handle
                .offset
                .checked_add(handle.length)
                .and_then(|end| end.checked_add(TRAILER_BYTES as u64))
                .ok_or(Damage::BlockRange)?;
            blocks.push(handle);
            Ok::<(), Damage>(())
        })
        .map_err(damaged)?;
        let name = self.name.clone();
        for handle in blocks {
            let block = self.block(handle)?;
            let mut failed = None;
            let read = for_each_entry(&block, |key, value| {
                let (key, trailer) = key.split_last_chunk().ok_or(Damage::Entry)?;
                visit(key, u64::from_le_bytes(*trailer), value).map_err(|err| {
                    failed = Some(err);
                    Damage::Entry
                })
            });
            if let Some(err) = failed {
                return Err(err);
            }
            read.map_err(|damage| damage.of(&name))?;
        }
        Ok(())
    }

    fn index(&mut self) -> Result<Vec<u8>, LevelDbError> {
        let footer_at = self
            .size
            .checked_sub(FOOTER_BYTES as u64)
            .ok_or_else(|| Damage::Footer.of(&self.name))?;
        let footer = self.bytes(footer_at, FOOTER_BYTES)?;
        let handle = read_footer(&footer).map_err(|damage| damage.of(&self.name))?;
        self.block(handle)
    }

    fn block(&mut self, handle: BlockHandle) -> Result<Vec<u8>, LevelDbError> {
        let length = handle
            .length
            .checked_add(TRAILER_BYTES as u64)
            .filter(|length| {
                handle
                    .offset
                    .checked_add(*length)
                    .is_some_and(|end| end <= self.size)
            })
            .ok_or_else(|| Damage::BlockRange.of(&self.name))?;
        let length = usize::try_from(length)
            .ok()
            .filter(|length| *length <= MAX_BLOCK_BYTES)
            .ok_or_else(|| Damage::BlockSize.of(&self.name))?;
        let stored = self.bytes(handle.offset, length)?;
        unpack(stored).map_err(|damage| damage.of(&self.name))
    }

    fn bytes(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, LevelDbError> {
        let mut bytes = vec![0; length];
        self.file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.file.read_exact(&mut bytes))
            .map_err(|source| LevelDbError::File {
                file: self.name.clone(),
                source,
            })?;
        Ok(bytes)
    }
}

fn read_footer(footer: &[u8]) -> Result<BlockHandle, Damage> {
    let (handles, magic) = footer.split_last_chunk().ok_or(Damage::Footer)?;
    if u64::from_le_bytes(*magic) != MAGIC {
        return Err(Damage::Footer);
    }
    let mut reader = Reader::new(handles);
    BlockHandle::read(&mut reader)?;
    BlockHandle::read(&mut reader)
}

fn unpack(mut stored: Vec<u8>) -> Result<Vec<u8>, Damage> {
    let (content, trailer) = stored
        .split_last_chunk::<TRAILER_BYTES>()
        .ok_or(Damage::BlockRange)?;
    let [compression, checksum @ ..] = *trailer;
    if masked_crc32c([content, &[compression]]) != u32::from_le_bytes(checksum) {
        return Err(Damage::Checksum);
    }
    match compression {
        UNCOMPRESSED => {
            stored.truncate(stored.len() - TRAILER_BYTES);
            Ok(stored)
        }
        ZLIB => inflate(ZlibDecoder::new(content)),
        RAW_DEFLATE => inflate(DeflateDecoder::new(content)),
        other => Err(Damage::Compression(other)),
    }
}

fn inflate(decoder: impl Read) -> Result<Vec<u8>, Damage> {
    let mut content = Vec::new();
    decoder
        .take(MAX_BLOCK_BYTES as u64 + 1)
        .read_to_end(&mut content)
        .map_err(|_| Damage::Compressed)?;
    if content.len() > MAX_BLOCK_BYTES {
        return Err(Damage::BlockSize);
    }
    Ok(content)
}

fn for_each_entry(
    block: &[u8],
    mut visit: impl FnMut(&[u8], &[u8]) -> Result<(), Damage>,
) -> Result<(), Damage> {
    let (content, restarts) = block.split_last_chunk().ok_or(Damage::Entry)?;
    let entries = usize::try_from(u32::from_le_bytes(*restarts))
        .ok()
        .and_then(|restarts| content.len().checked_sub(restarts.checked_mul(4)?))
        .and_then(|end| content.get(..end))
        .ok_or(Damage::Entry)?;
    let mut reader = Reader::new(entries);
    let mut key = Vec::new();
    while reader.remaining() > 0 {
        let mut length = || -> Result<usize, Damage> {
            usize::try_from(reader.read_var_u32()?).map_err(|_| Damage::Entry)
        };
        let [shared, own, value] = [length()?, length()?, length()?];
        if shared > key.len() {
            return Err(Damage::Entry);
        }
        if shared.saturating_add(own) > MAX_KEY_BYTES {
            return Err(Damage::KeySize);
        }
        key.truncate(shared);
        key.extend(reader.read_slice(own)?);
        visit(&key, reader.read_slice(value)?)?;
    }
    Ok(())
}
