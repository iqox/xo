use bytes::{BufMut, Bytes, BytesMut};
use thiserror::Error;

pub const MAX_SEGMENTS: usize = 256;
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SEGMENT_PAYLOAD: usize = 10_000;

#[derive(Debug, Error, Clone, Copy, Eq, PartialEq)]
pub enum FrameError {
    #[error("frame has no payload")]
    Truncated,
    #[error("unreliable channel frames cannot be fragmented")]
    UnreliableFragment,
    #[error("segment countdown expected {expected} but got {got}")]
    SequenceMismatch { expected: u8, got: u8 },
    #[error("message exceeds {MAX_MESSAGE_BYTES} bytes")]
    MessageTooLarge,
    #[error("message needs more than {MAX_SEGMENTS} segments")]
    TooManySegments,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Channel {
    Reliable,
    Unreliable,
}

#[derive(Debug, Default)]
pub struct Reassembler {
    buffer: BytesMut,
    expected: Option<u8>,
}

impl Reassembler {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, channel: Channel, frame: &[u8]) -> Result<Option<Bytes>, FrameError> {
        let result = self.accept(channel, frame);
        if result.is_err() {
            self.buffer.clear();
            self.expected = None;
        }
        result
    }

    fn accept(&mut self, channel: Channel, frame: &[u8]) -> Result<Option<Bytes>, FrameError> {
        let (&remaining, payload) = frame.split_first().ok_or(FrameError::Truncated)?;
        if payload.is_empty() {
            return Err(FrameError::Truncated);
        }
        if channel == Channel::Unreliable && remaining > 0 {
            return Err(FrameError::UnreliableFragment);
        }
        if let Some(expected) = self.expected
            && remaining != expected
        {
            return Err(FrameError::SequenceMismatch {
                expected,
                got: remaining,
            });
        }
        if self.buffer.len() + payload.len() > MAX_MESSAGE_BYTES {
            return Err(FrameError::MessageTooLarge);
        }
        self.buffer.extend_from_slice(payload);
        if remaining == 0 {
            self.expected = None;
            Ok(Some(self.buffer.split().freeze()))
        } else {
            self.expected = Some(remaining - 1);
            Ok(None)
        }
    }
}

pub fn encode_segments(
    payload: &[u8],
    channel: Channel,
    out: &mut Vec<Bytes>,
) -> Result<(), FrameError> {
    if payload.is_empty() {
        return Err(FrameError::Truncated);
    }
    if payload.len() > MAX_MESSAGE_BYTES {
        return Err(FrameError::MessageTooLarge);
    }
    let count = payload.len().div_ceil(MAX_SEGMENT_PAYLOAD);
    if channel == Channel::Unreliable && count > 1 {
        return Err(FrameError::UnreliableFragment);
    }
    if count > MAX_SEGMENTS {
        return Err(FrameError::TooManySegments);
    }
    out.reserve(count);
    for (index, chunk) in payload.chunks(MAX_SEGMENT_PAYLOAD).enumerate() {
        let remaining = u8::try_from(count - 1 - index).map_err(|_| FrameError::TooManySegments)?;
        let mut frame = BytesMut::with_capacity(1 + chunk.len());
        frame.put_u8(remaining);
        frame.put_slice(chunk);
        out.push(frame.freeze());
    }
    Ok(())
}
