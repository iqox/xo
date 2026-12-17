use bytes::{BufMut, BytesMut};

use crate::error::EncodeError;

pub struct Writer<'a> {
    buf: &'a mut BytesMut,
}

impl<'a> Writer<'a> {
    #[must_use]
    #[inline]
    pub fn new(buf: &'a mut BytesMut) -> Self {
        Self { buf }
    }

    #[must_use]
    #[inline]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    #[must_use]
    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        self.buf.as_ref()
    }

    #[inline]
    pub fn write_slice(&mut self, bytes: &[u8]) {
        self.buf.put_slice(bytes);
    }

    #[inline]
    pub fn write_u8(&mut self, value: u8) {
        self.buf.put_u8(value);
    }

    #[inline]
    pub fn write_i8(&mut self, value: i8) {
        self.buf.put_i8(value);
    }

    #[inline]
    pub fn write_bool(&mut self, value: bool) {
        self.buf.put_u8(u8::from(value));
    }

    #[inline]
    pub fn write_u16_le(&mut self, value: u16) {
        self.buf.put_u16_le(value);
    }

    #[inline]
    pub fn write_u16_be(&mut self, value: u16) {
        self.buf.put_u16(value);
    }

    #[inline]
    pub fn write_i16_le(&mut self, value: i16) {
        self.buf.put_i16_le(value);
    }

    #[inline]
    pub fn write_u24_le(&mut self, value: u32) {
        self.buf
            .put_slice(&[value as u8, (value >> 8) as u8, (value >> 16) as u8]);
    }

    #[inline]
    pub fn write_u32_le(&mut self, value: u32) {
        self.buf.put_u32_le(value);
    }

    #[inline]
    pub fn write_u32_be(&mut self, value: u32) {
        self.buf.put_u32(value);
    }

    #[inline]
    pub fn write_i32_le(&mut self, value: i32) {
        self.buf.put_i32_le(value);
    }

    #[inline]
    pub fn write_u64_le(&mut self, value: u64) {
        self.buf.put_u64_le(value);
    }

    #[inline]
    pub fn write_u64_be(&mut self, value: u64) {
        self.buf.put_u64(value);
    }

    #[inline]
    pub fn write_i64_le(&mut self, value: i64) {
        self.buf.put_i64_le(value);
    }

    #[inline]
    pub fn write_i64_be(&mut self, value: i64) {
        self.buf.put_i64(value);
    }

    #[inline]
    pub fn write_f32_le(&mut self, value: f32) {
        self.buf.put_f32_le(value);
    }

    #[inline]
    pub fn write_f64_le(&mut self, value: f64) {
        self.buf.put_f64_le(value);
    }

    #[inline]
    pub fn write_var_u32(&mut self, mut value: u32) {
        let mut out = [0_u8; 5];
        let mut len = 0;
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out[len] = byte;
            len += 1;
            if value == 0 {
                break;
            }
        }
        self.buf.put_slice(&out[..len]);
    }

    #[inline]
    pub fn write_var_i32(&mut self, value: i32) {
        let encoded = ((value << 1) ^ (value >> 31)) as u32;
        self.write_var_u32(encoded);
    }

    #[inline]
    pub fn write_var_u64(&mut self, mut value: u64) {
        let mut out = [0_u8; 10];
        let mut len = 0;
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out[len] = byte;
            len += 1;
            if value == 0 {
                break;
            }
        }
        self.buf.put_slice(&out[..len]);
    }

    #[inline]
    pub fn write_var_i64(&mut self, value: i64) {
        let encoded = ((value << 1) ^ (value >> 63)) as u64;
        self.write_var_u64(encoded);
    }

    #[inline]
    pub fn write_byte_array(&mut self, bytes: &[u8]) -> Result<(), EncodeError> {
        let len = u32::try_from(bytes.len()).map_err(|_| EncodeError::LengthLimitExceeded {
            max: u32::MAX as usize,
            got: bytes.len(),
        })?;
        self.write_var_u32(len);
        self.write_slice(bytes);
        Ok(())
    }

    #[inline]
    pub fn write_str(&mut self, value: &str) -> Result<(), EncodeError> {
        self.write_byte_array(value.as_bytes())
    }

    #[inline]
    pub fn write_str_u16_le(&mut self, value: &str) -> Result<(), EncodeError> {
        let len = u16::try_from(value.len()).map_err(|_| EncodeError::LengthLimitExceeded {
            max: usize::from(u16::MAX),
            got: value.len(),
        })?;
        self.write_u16_le(len);
        self.write_slice(value.as_bytes());
        Ok(())
    }

    #[inline]
    pub fn write_uuid(&mut self, mut uuid: [u8; 16]) {
        uuid[..8].reverse();
        uuid[8..].reverse();
        self.write_slice(&uuid);
    }
}
