use xo_binary::Reader;

use crate::checksum::masked_crc32c;
use crate::error::Damage;

const BLOCK_BYTES: usize = 32 * 1024;
const HEADER_BYTES: usize = 7;
const FULL: u8 = 1;
const FIRST: u8 = 2;
const MIDDLE: u8 = 3;
const LAST: u8 = 4;

const DELETE: u8 = 0;
const PUT: u8 = 1;

pub(crate) type Operation<'a> = (&'a [u8], u64, Option<&'a [u8]>);

pub(crate) fn records(bytes: &[u8]) -> Result<Vec<Vec<u8>>, Damage> {
    let mut records = Vec::new();
    let mut unfinished: Option<Vec<u8>> = None;
    for block in bytes.chunks(BLOCK_BYTES) {
        let mut block = block;
        while let Some((header, rest)) = block.split_at_checked(HEADER_BYTES) {
            let mut reader = Reader::new(header);
            let checksum = reader.read_u32_le()?;
            let length = usize::from(reader.read_u16_le()?);
            let kind = reader.read_u8()?;
            if kind == 0 && length == 0 {
                break;
            }
            let Some((payload, rest)) = rest.split_at_checked(length) else {
                if bytes.as_ptr_range().end == block.as_ptr_range().end {
                    return Ok(records);
                }
                return Err(Damage::Fragment);
            };
            if masked_crc32c([&[kind], payload]) != checksum {
                return Err(Damage::Checksum);
            }
            match (kind, unfinished.take()) {
                (FULL, None) => records.push(payload.to_vec()),
                (FIRST, None) => unfinished = Some(payload.to_vec()),
                (MIDDLE, Some(mut record)) => {
                    record.extend(payload);
                    unfinished = Some(record);
                }
                (LAST, Some(mut record)) => {
                    record.extend(payload);
                    records.push(record);
                }
                _ => return Err(Damage::Fragment),
            }
            block = rest;
        }
    }
    Ok(records)
}

pub(crate) fn operations(batch: &[u8]) -> Result<Vec<Operation<'_>>, Damage> {
    let mut reader = Reader::new(batch);
    let first = reader.read_u64_le()?;
    let count = reader.read_u32_le()?;
    let mut operations = Vec::new();
    for offset in 0..count {
        let sequence = first.checked_add(u64::from(offset)).ok_or(Damage::Entry)?;
        let kind = reader.read_u8()?;
        let key = reader.read_byte_array(batch.len())?;
        let value = match kind {
            PUT => Some(reader.read_byte_array(batch.len())?),
            DELETE => None,
            _ => return Err(Damage::UnknownRecord(u64::from(kind))),
        };
        operations.push((key, sequence, value));
    }
    if reader.remaining() != 0 {
        return Err(Damage::Entry);
    }
    Ok(operations)
}
