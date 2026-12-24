use xo_binary::{Reader, Writer};

use crate::error::RakNetError;
use crate::offline::UDP_HEADER_OVERHEAD;
use crate::seq::Seq24;

pub const ID_NACK: u8 = 0xa0;
pub const ID_ACK: u8 = 0xc0;
pub const MAX_ACK_SEQUENCES: usize = 1_024;

const ACK_HEADER_LEN: usize = 3;
const ACK_SINGLE_RECORD_LEN: usize = 4;
const ACK_RANGE_RECORD_LEN: usize = 7;
const RECORD_RANGE: u8 = 0;
const RECORD_SINGLE: u8 = 1;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum AckKind {
    Ack,
    Nack,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct AckPacket {
    pub kind: AckKind,
    pub sequences: Vec<Seq24>,
}

pub fn decode_ack(datagram: &[u8]) -> Result<AckPacket, RakNetError> {
    let mut reader = Reader::new(datagram);
    let flags = reader.read_u8()?;
    if (flags & 0x80) == 0 {
        return Err(RakNetError::InvalidDatagramFlags(flags));
    }
    let kind = if (flags & 0x40) != 0 {
        AckKind::Ack
    } else if (flags & 0x20) != 0 {
        AckKind::Nack
    } else {
        return Err(RakNetError::InvalidDatagramFlags(flags));
    };
    let record_count = usize::from(reader.read_u16_be()?);
    let mut sequences = Vec::with_capacity(record_count.min(MAX_ACK_SEQUENCES));
    for _ in 0..record_count {
        let record_type = reader.read_u8()?;
        match record_type {
            RECORD_SINGLE => {
                if sequences.len() + 1 > MAX_ACK_SEQUENCES {
                    return Err(RakNetError::AckSequenceLimitExceeded {
                        max: MAX_ACK_SEQUENCES,
                        got: sequences.len() + 1,
                    });
                }
                sequences.push(Seq24::new(reader.read_u24_le()?));
            }
            RECORD_RANGE => {
                let start = reader.read_u24_le()?;
                let end = reader.read_u24_le()?;
                if end < start {
                    return Err(RakNetError::InvalidAckRange { start, end });
                }
                let span = (end - start) as usize + 1;
                let total = sequences.len().saturating_add(span);
                if total > MAX_ACK_SEQUENCES {
                    return Err(RakNetError::AckSequenceLimitExceeded {
                        max: MAX_ACK_SEQUENCES,
                        got: total,
                    });
                }
                for raw in start..=end {
                    sequences.push(Seq24::new(raw));
                }
            }
            other => return Err(RakNetError::InvalidAckRecordType(other)),
        }
    }
    Ok(AckPacket { kind, sequences })
}

pub fn encode_ack(kind: AckKind, sequences: &[Seq24], mtu: u16, writer: &mut Writer<'_>) -> usize {
    let max_bytes = usize::from(mtu.saturating_sub(UDP_HEADER_OVERHEAD));
    if sequences.is_empty() || max_bytes < ACK_HEADER_LEN + ACK_SINGLE_RECORD_LEN {
        return 0;
    }

    let mut sorted: Vec<u32> = sequences.iter().map(|s| s.raw()).collect();
    sorted.sort_unstable();
    sorted.dedup();

    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut used_bytes = ACK_HEADER_LEN;
    let mut encoded_count = 0_usize;

    for raw in sorted {
        if let Some((first, last)) = ranges.last_mut()
            && raw == *last + 1
        {
            if *first == *last {
                let extra = ACK_RANGE_RECORD_LEN - ACK_SINGLE_RECORD_LEN;
                if used_bytes + extra > max_bytes {
                    break;
                }
                used_bytes += extra;
            }
            *last = raw;
            encoded_count += 1;
            continue;
        }
        if ranges.len() >= usize::from(u16::MAX) || used_bytes + ACK_SINGLE_RECORD_LEN > max_bytes {
            break;
        }
        ranges.push((raw, raw));
        used_bytes += ACK_SINGLE_RECORD_LEN;
        encoded_count += 1;
    }

    if ranges.is_empty() {
        return 0;
    }

    let flag = match kind {
        AckKind::Ack => ID_ACK,
        AckKind::Nack => ID_NACK,
    };
    writer.write_u8(flag);
    writer.write_u16_be(ranges.len() as u16);
    for (start, end) in ranges {
        if start == end {
            writer.write_u8(RECORD_SINGLE);
            writer.write_u24_le(start);
        } else {
            writer.write_u8(RECORD_RANGE);
            writer.write_u24_le(start);
            writer.write_u24_le(end);
        }
    }
    encoded_count
}
