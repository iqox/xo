use bytes::Bytes;
use xo_binary::{Reader, Writer};

use crate::error::RakNetError;
use crate::offline::{MAX_MTU, MIN_MTU, UDP_HEADER_OVERHEAD};
use crate::seq::Seq24;

pub const DATAGRAM_VALID_FLAG: u8 = 0x80;
pub const DATAGRAM_DEFAULT_FLAGS: u8 = 0x84;
pub const MAX_ORDER_CHANNELS: u8 = 32;
pub const MAX_SPLIT_PARTS: u32 = 4_096;
pub const MAX_SENT_SPLIT_PARTS: u32 = 2_048;
pub const MAX_FRAMES_PER_DATAGRAM: usize = 256;
pub const DATAGRAM_HEADER_LEN: usize = 4;
pub const SPLIT_HEADER_LEN: usize = 10;

const DATAGRAM_TYPE_MASK: u8 = 0xe0;
const RELIABILITY_SHIFT: u8 = 5;
const SPLIT_FLAG: u8 = 0x10;
const RELIABLE_ORDERED_OVERHEAD: usize = 10;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Reliability {
    Unreliable,
    UnreliableSequenced,
    Reliable,
    ReliableOrdered,
    ReliableSequenced,
    UnreliableWithAckReceipt,
    ReliableWithAckReceipt,
    ReliableOrderedWithAckReceipt,
}

impl Reliability {
    #[inline]
    pub const fn from_bits(bits: u8) -> Result<Self, RakNetError> {
        match bits {
            0 => Ok(Self::Unreliable),
            1 => Ok(Self::UnreliableSequenced),
            2 => Ok(Self::Reliable),
            3 => Ok(Self::ReliableOrdered),
            4 => Ok(Self::ReliableSequenced),
            5 => Ok(Self::UnreliableWithAckReceipt),
            6 => Ok(Self::ReliableWithAckReceipt),
            7 => Ok(Self::ReliableOrderedWithAckReceipt),
            other => Err(RakNetError::InvalidReliability(other)),
        }
    }

    #[must_use]
    #[inline]
    pub const fn as_bits(self) -> u8 {
        match self {
            Self::Unreliable => 0,
            Self::UnreliableSequenced => 1,
            Self::Reliable => 2,
            Self::ReliableOrdered => 3,
            Self::ReliableSequenced => 4,
            Self::UnreliableWithAckReceipt => 5,
            Self::ReliableWithAckReceipt => 6,
            Self::ReliableOrderedWithAckReceipt => 7,
        }
    }

    #[must_use]
    #[inline]
    pub const fn is_reliable(self) -> bool {
        matches!(
            self,
            Self::Reliable
                | Self::ReliableOrdered
                | Self::ReliableSequenced
                | Self::ReliableWithAckReceipt
                | Self::ReliableOrderedWithAckReceipt
        )
    }

    #[must_use]
    #[inline]
    pub const fn is_sequenced(self) -> bool {
        matches!(self, Self::UnreliableSequenced | Self::ReliableSequenced)
    }

    #[must_use]
    #[inline]
    pub const fn has_order(self) -> bool {
        matches!(
            self,
            Self::UnreliableSequenced
                | Self::ReliableOrdered
                | Self::ReliableSequenced
                | Self::ReliableOrderedWithAckReceipt
        )
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct SplitHeader {
    pub count: u32,
    pub id: u16,
    pub index: u32,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Frame {
    pub reliability: Reliability,
    pub reliable_index: Option<Seq24>,
    pub sequence_index: Option<Seq24>,
    pub order_index: Option<Seq24>,
    pub order_channel: u8,
    pub split: Option<SplitHeader>,
    pub payload: Bytes,
}

impl Frame {
    #[must_use]
    #[inline]
    pub fn wire_len(&self) -> usize {
        let mut len = 3 + self.payload.len();
        if self.reliability.is_reliable() {
            len += 3;
        }
        if self.reliability.is_sequenced() {
            len += 3;
        }
        if self.reliability.has_order() {
            len += 4;
        }
        if self.split.is_some() {
            len += SPLIT_HEADER_LEN;
        }
        len
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Datagram {
    pub sequence: Seq24,
    pub frames: Vec<Frame>,
}

pub fn decode_datagram(raw: Bytes) -> Result<Datagram, RakNetError> {
    let mut reader = Reader::new(&raw);
    let flags = reader.read_u8()?;
    if flags & DATAGRAM_TYPE_MASK != DATAGRAM_VALID_FLAG {
        return Err(RakNetError::InvalidDatagramFlags(flags));
    }
    let sequence = Seq24::new(reader.read_u24_le()?);
    let mut frames = Vec::new();
    while !reader.is_empty() {
        if frames.len() >= MAX_FRAMES_PER_DATAGRAM {
            return Err(RakNetError::TooManyFrames {
                max: MAX_FRAMES_PER_DATAGRAM,
            });
        }
        frames.push(decode_frame(&raw, &mut reader)?);
    }
    Ok(Datagram { sequence, frames })
}

fn decode_frame(raw: &Bytes, reader: &mut Reader<'_>) -> Result<Frame, RakNetError> {
    let header = reader.read_u8()?;
    let reliability = Reliability::from_bits(header >> RELIABILITY_SHIFT)?;
    let has_split = (header & SPLIT_FLAG) != 0;

    let bit_len = reader.read_u16_be()?;
    if bit_len == 0 || !bit_len.is_multiple_of(8) {
        return Err(RakNetError::InvalidFrameBitLength(bit_len));
    }
    let byte_len = usize::from(bit_len / 8);

    let reliable_index = if reliability.is_reliable() {
        Some(Seq24::new(reader.read_u24_le()?))
    } else {
        None
    };

    let sequence_index = if reliability.is_sequenced() {
        Some(Seq24::new(reader.read_u24_le()?))
    } else {
        None
    };

    let (order_index, order_channel) = if reliability.has_order() {
        let index = Seq24::new(reader.read_u24_le()?);
        let channel = reader.read_u8()?;
        if channel >= MAX_ORDER_CHANNELS {
            return Err(RakNetError::InvalidOrderChannel(channel));
        }
        (Some(index), channel)
    } else {
        (None, 0)
    };

    let split = if has_split {
        let count = reader.read_u32_be()?;
        let id = reader.read_u16_be()?;
        let index = reader.read_u32_be()?;
        if count == 0 || count > MAX_SPLIT_PARTS || index >= count {
            return Err(RakNetError::InvalidSplitHeader { count, index });
        }
        Some(SplitHeader { count, id, index })
    } else {
        None
    };

    let start = raw.len() - reader.remaining();
    reader.skip(byte_len)?;
    let payload = raw.slice(start..start + byte_len);

    Ok(Frame {
        reliability,
        reliable_index,
        sequence_index,
        order_index,
        order_channel,
        split,
        payload,
    })
}

pub fn encode_datagram(datagram: &Datagram, writer: &mut Writer<'_>) -> Result<(), RakNetError> {
    if datagram.frames.len() > MAX_FRAMES_PER_DATAGRAM {
        return Err(RakNetError::TooManyFrames {
            max: MAX_FRAMES_PER_DATAGRAM,
        });
    }
    writer.write_u8(DATAGRAM_DEFAULT_FLAGS);
    writer.write_u24_le(datagram.sequence.raw());
    for frame in &datagram.frames {
        encode_frame(frame, writer)?;
    }
    Ok(())
}

fn encode_frame(frame: &Frame, writer: &mut Writer<'_>) -> Result<(), RakNetError> {
    if frame.payload.is_empty() {
        return Err(RakNetError::InvalidFrameBitLength(0));
    }
    let bit_len_usize = frame.payload.len().saturating_mul(8);
    let bit_len =
        u16::try_from(bit_len_usize).map_err(|_| RakNetError::InvalidFrameBitLength(u16::MAX))?;

    if frame.reliability.has_order() && frame.order_channel >= MAX_ORDER_CHANNELS {
        return Err(RakNetError::InvalidOrderChannel(frame.order_channel));
    }

    let mut header = frame.reliability.as_bits() << RELIABILITY_SHIFT;
    if let Some(split) = frame.split {
        if split.count == 0 || split.count > MAX_SPLIT_PARTS || split.index >= split.count {
            return Err(RakNetError::InvalidSplitHeader {
                count: split.count,
                index: split.index,
            });
        }
        header |= SPLIT_FLAG;
    }

    writer.write_u8(header);
    writer.write_u16_be(bit_len);

    if frame.reliability.is_reliable() {
        let index = frame.reliable_index.unwrap_or_default();
        writer.write_u24_le(index.raw());
    }
    if frame.reliability.is_sequenced() {
        let index = frame.sequence_index.unwrap_or_default();
        writer.write_u24_le(index.raw());
    }
    if frame.reliability.has_order() {
        let index = frame.order_index.unwrap_or_default();
        writer.write_u24_le(index.raw());
        writer.write_u8(frame.order_channel);
    }
    if let Some(split) = frame.split {
        writer.write_u32_be(split.count);
        writer.write_u16_be(split.id);
        writer.write_u32_be(split.index);
    }
    writer.write_slice(&frame.payload);
    Ok(())
}

pub fn split_payload(payload: Bytes, mtu: u16) -> Result<Vec<Bytes>, RakNetError> {
    if !(MIN_MTU..=MAX_MTU).contains(&mtu) {
        return Err(RakNetError::MtuOutOfRange {
            min: MIN_MTU,
            max: MAX_MTU,
            got: mtu,
        });
    }
    let max_single =
        usize::from(mtu - UDP_HEADER_OVERHEAD) - DATAGRAM_HEADER_LEN - RELIABLE_ORDERED_OVERHEAD;
    if payload.len() <= max_single {
        return Ok(vec![payload]);
    }
    let chunk_size = max_single - SPLIT_HEADER_LEN;
    let part_count = payload.len().div_ceil(chunk_size);
    if part_count > MAX_SENT_SPLIT_PARTS as usize {
        return Err(RakNetError::InvalidSplitHeader {
            count: u32::try_from(part_count).unwrap_or(u32::MAX),
            index: 0,
        });
    }
    let mut parts = Vec::with_capacity(part_count);
    let mut offset = 0;
    while offset < payload.len() {
        let end = (offset + chunk_size).min(payload.len());
        parts.push(payload.slice(offset..end));
        offset = end;
    }
    Ok(parts)
}
