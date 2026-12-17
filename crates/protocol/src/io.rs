use bytes::{BufMut, BytesMut};
use thiserror::Error;

const MAX_VAR_U32_BYTES: usize = 5;
const MAX_VAR_U64_BYTES: usize = 10;

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum DecodeError {
    #[error("unexpected end of input")]
    UnexpectedEof,
    #[error("variable-length integer exceeds maximum byte length")]
    VarIntTooLong,
    #[error("length {got} exceeds limit {max}")]
    LengthLimitExceeded { max: usize, got: usize },
    #[error("invalid utf-8 sequence")]
    InvalidUtf8,
}

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum EncodeError {
    #[error("length {got} exceeds maximum encodable length {max}")]
    LengthLimitExceeded { max: usize, got: usize },
}

pub struct Reader<'a> {
    buf: &'a [u8],
    cursor: usize,
}

impl<'a> Reader<'a> {
    #[must_use]
    pub const fn new(buf: &'a [u8]) -> Self {
        Self { buf, cursor: 0 }
    }

    #[must_use]
    pub const fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.cursor)
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    pub fn read_remaining(&mut self) -> &'a [u8] {
        let rest = &self.buf[self.cursor..];
        self.cursor = self.buf.len();
        rest
    }

    pub fn read_slice(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
        let end = self
            .cursor
            .checked_add(len)
            .ok_or(DecodeError::UnexpectedEof)?;
        let slice = self
            .buf
            .get(self.cursor..end)
            .ok_or(DecodeError::UnexpectedEof)?;
        self.cursor = end;
        Ok(slice)
    }

    pub fn read_array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        self.read_slice(N)?
            .try_into()
            .map_err(|_| DecodeError::UnexpectedEof)
    }

    pub fn read_u8(&mut self) -> Result<u8, DecodeError> {
        let [byte] = self.read_array()?;
        Ok(byte)
    }

    pub fn read_bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_u16_le(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.read_array()?))
    }

    pub fn read_u16_be(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_be_bytes(self.read_array()?))
    }

    pub fn read_i16_le(&mut self) -> Result<i16, DecodeError> {
        Ok(i16::from_le_bytes(self.read_array()?))
    }

    pub fn read_u24_le(&mut self) -> Result<u32, DecodeError> {
        let [a, b, c] = self.read_array()?;
        Ok(u32::from(a) | (u32::from(b) << 8) | (u32::from(c) << 16))
    }

    pub fn read_u32_le(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.read_array()?))
    }

    pub fn read_u32_be(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_be_bytes(self.read_array()?))
    }

    pub fn read_i32_le(&mut self) -> Result<i32, DecodeError> {
        Ok(i32::from_le_bytes(self.read_array()?))
    }

    pub fn read_u64_le(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.read_array()?))
    }

    pub fn read_u64_be(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_be_bytes(self.read_array()?))
    }

    pub fn read_i64_le(&mut self) -> Result<i64, DecodeError> {
        Ok(i64::from_le_bytes(self.read_array()?))
    }

    pub fn read_f32_le(&mut self) -> Result<f32, DecodeError> {
        Ok(f32::from_le_bytes(self.read_array()?))
    }

    pub fn read_f64_le(&mut self) -> Result<f64, DecodeError> {
        Ok(f64::from_le_bytes(self.read_array()?))
    }

    pub fn read_var_u32(&mut self) -> Result<u32, DecodeError> {
        let mut value = 0_u32;
        for index in 0..MAX_VAR_U32_BYTES {
            let byte = self.read_u8()?;
            value |= u32::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    pub fn read_var_i32(&mut self) -> Result<i32, DecodeError> {
        let raw = self.read_var_u32()?;
        Ok(((raw >> 1) as i32) ^ -((raw & 1) as i32))
    }

    pub fn read_var_u64(&mut self) -> Result<u64, DecodeError> {
        let mut value = 0_u64;
        for index in 0..MAX_VAR_U64_BYTES {
            let byte = self.read_u8()?;
            value |= u64::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    pub fn read_var_i64(&mut self) -> Result<i64, DecodeError> {
        let raw = self.read_var_u64()?;
        Ok(((raw >> 1) as i64) ^ -((raw & 1) as i64))
    }

    pub fn read_byte_array(&mut self, max_len: usize) -> Result<&'a [u8], DecodeError> {
        let len = self.read_var_u32()? as usize;
        if len > max_len {
            return Err(DecodeError::LengthLimitExceeded {
                max: max_len,
                got: len,
            });
        }
        self.read_slice(len)
    }

    pub fn read_str(&mut self, max_len: usize) -> Result<&'a str, DecodeError> {
        let bytes = self.read_byte_array(max_len)?;
        std::str::from_utf8(bytes).map_err(|_| DecodeError::InvalidUtf8)
    }

    pub fn read_str_u16_le(&mut self, max_len: usize) -> Result<&'a str, DecodeError> {
        let len = usize::from(self.read_u16_le()?);
        if len > max_len {
            return Err(DecodeError::LengthLimitExceeded {
                max: max_len,
                got: len,
            });
        }
        let bytes = self.read_slice(len)?;
        std::str::from_utf8(bytes).map_err(|_| DecodeError::InvalidUtf8)
    }

    pub fn read_uuid(&mut self) -> Result<[u8; 16], DecodeError> {
        let mut uuid = self.read_array::<16>()?;
        uuid[..8].reverse();
        uuid[8..].reverse();
        Ok(uuid)
    }
}

pub struct Writer<'a> {
    buf: &'a mut BytesMut,
}

impl<'a> Writer<'a> {
    #[must_use]
    pub fn new(buf: &'a mut BytesMut) -> Self {
        Self { buf }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        self.buf.as_ref()
    }

    pub fn write_slice(&mut self, bytes: &[u8]) {
        self.buf.put_slice(bytes);
    }

    pub fn write_u8(&mut self, value: u8) {
        self.buf.put_u8(value);
    }

    pub fn write_bool(&mut self, value: bool) {
        self.buf.put_u8(u8::from(value));
    }

    pub fn write_u16_le(&mut self, value: u16) {
        self.buf.put_u16_le(value);
    }

    pub fn write_u16_be(&mut self, value: u16) {
        self.buf.put_u16(value);
    }

    pub fn write_i16_le(&mut self, value: i16) {
        self.buf.put_i16_le(value);
    }

    pub fn write_u24_le(&mut self, value: u32) {
        self.buf
            .put_slice(&[value as u8, (value >> 8) as u8, (value >> 16) as u8]);
    }

    pub fn write_u32_le(&mut self, value: u32) {
        self.buf.put_u32_le(value);
    }

    pub fn write_u32_be(&mut self, value: u32) {
        self.buf.put_u32(value);
    }

    pub fn write_i32_le(&mut self, value: i32) {
        self.buf.put_i32_le(value);
    }

    pub fn write_u64_le(&mut self, value: u64) {
        self.buf.put_u64_le(value);
    }

    pub fn write_u64_be(&mut self, value: u64) {
        self.buf.put_u64(value);
    }

    pub fn write_i64_le(&mut self, value: i64) {
        self.buf.put_i64_le(value);
    }

    pub fn write_f32_le(&mut self, value: f32) {
        self.buf.put_f32_le(value);
    }

    pub fn write_f64_le(&mut self, value: f64) {
        self.buf.put_f64_le(value);
    }

    pub fn write_var_u32(&mut self, mut value: u32) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            self.buf.put_u8(byte);
            if value == 0 {
                break;
            }
        }
    }

    pub fn write_var_i32(&mut self, value: i32) {
        let encoded = ((value << 1) ^ (value >> 31)) as u32;
        self.write_var_u32(encoded);
    }

    pub fn write_var_u64(&mut self, mut value: u64) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            self.buf.put_u8(byte);
            if value == 0 {
                break;
            }
        }
    }

    pub fn write_var_i64(&mut self, value: i64) {
        let encoded = ((value << 1) ^ (value >> 63)) as u64;
        self.write_var_u64(encoded);
    }

    pub fn write_byte_array(&mut self, bytes: &[u8]) -> Result<(), EncodeError> {
        let len = u32::try_from(bytes.len()).map_err(|_| EncodeError::LengthLimitExceeded {
            max: u32::MAX as usize,
            got: bytes.len(),
        })?;
        self.write_var_u32(len);
        self.write_slice(bytes);
        Ok(())
    }

    pub fn write_str(&mut self, value: &str) -> Result<(), EncodeError> {
        self.write_byte_array(value.as_bytes())
    }

    pub fn write_str_u16_le(&mut self, value: &str) -> Result<(), EncodeError> {
        let len = u16::try_from(value.len()).map_err(|_| EncodeError::LengthLimitExceeded {
            max: usize::from(u16::MAX),
            got: value.len(),
        })?;
        self.write_u16_le(len);
        self.write_slice(value.as_bytes());
        Ok(())
    }

    pub fn write_uuid(&mut self, mut uuid: [u8; 16]) {
        uuid[..8].reverse();
        uuid[8..].reverse();
        self.write_slice(&uuid);
    }
}
