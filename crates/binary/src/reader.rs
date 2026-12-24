use crate::error::DecodeError;

const MAX_VAR_U32_BYTES: usize = 5;
const MAX_VAR_U64_BYTES: usize = 10;

#[derive(Clone, Debug)]
pub struct Reader<'a> {
    buf: &'a [u8],
    cursor: usize,
}

impl<'a> Reader<'a> {
    #[must_use]
    #[inline]
    pub const fn new(buf: &'a [u8]) -> Self {
        Self { buf, cursor: 0 }
    }

    #[must_use]
    #[inline]
    pub const fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.cursor)
    }

    #[must_use]
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    #[inline]
    pub fn peek_u8(&self) -> Result<u8, DecodeError> {
        self.buf
            .get(self.cursor)
            .copied()
            .ok_or(DecodeError::UnexpectedEof)
    }

    #[inline]
    pub fn skip(&mut self, len: usize) -> Result<(), DecodeError> {
        let _ = self.read_slice(len)?;
        Ok(())
    }

    #[inline]
    pub fn read_remaining(&mut self) -> &'a [u8] {
        let rest = &self.buf[self.cursor..];
        self.cursor = self.buf.len();
        rest
    }

    #[inline]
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

    #[inline]
    pub fn read_array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        self.read_slice(N)?
            .try_into()
            .map_err(|_| DecodeError::UnexpectedEof)
    }

    #[inline]
    pub fn read_u8(&mut self) -> Result<u8, DecodeError> {
        let [byte] = self.read_array()?;
        Ok(byte)
    }

    #[inline]
    pub fn read_i8(&mut self) -> Result<i8, DecodeError> {
        Ok(i8::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.read_u8()? != 0)
    }

    #[inline]
    pub fn read_u16_le(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_u16_be(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_be_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_i16_le(&mut self) -> Result<i16, DecodeError> {
        Ok(i16::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_u24_le(&mut self) -> Result<u32, DecodeError> {
        let [a, b, c] = self.read_array()?;
        Ok(u32::from(a) | (u32::from(b) << 8) | (u32::from(c) << 16))
    }

    #[inline]
    pub fn read_u32_le(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_u32_be(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_be_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_i32_le(&mut self) -> Result<i32, DecodeError> {
        Ok(i32::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_u64_le(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_u64_be(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_be_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_i64_le(&mut self) -> Result<i64, DecodeError> {
        Ok(i64::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_i64_be(&mut self) -> Result<i64, DecodeError> {
        Ok(i64::from_be_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_f32_le(&mut self) -> Result<f32, DecodeError> {
        Ok(f32::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_f64_le(&mut self) -> Result<f64, DecodeError> {
        Ok(f64::from_le_bytes(self.read_array()?))
    }

    #[inline]
    pub fn read_var_u32(&mut self) -> Result<u32, DecodeError> {
        let mut value = 0_u32;
        for index in 0..MAX_VAR_U32_BYTES {
            let byte = self.read_u8()?;
            if index == MAX_VAR_U32_BYTES - 1 && byte > 0x0f {
                return Err(DecodeError::VarIntTooLong);
            }
            value |= u32::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    #[inline]
    pub fn read_var_i32(&mut self) -> Result<i32, DecodeError> {
        let raw = self.read_var_u32()?;
        Ok(((raw >> 1) as i32) ^ -((raw & 1) as i32))
    }

    #[inline]
    pub fn read_var_u64(&mut self) -> Result<u64, DecodeError> {
        let mut value = 0_u64;
        for index in 0..MAX_VAR_U64_BYTES {
            let byte = self.read_u8()?;
            if index == MAX_VAR_U64_BYTES - 1 && byte > 0x01 {
                return Err(DecodeError::VarIntTooLong);
            }
            value |= u64::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    #[inline]
    pub fn read_var_i64(&mut self) -> Result<i64, DecodeError> {
        let raw = self.read_var_u64()?;
        Ok(((raw >> 1) as i64) ^ -((raw & 1) as i64))
    }

    #[inline]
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

    #[inline]
    pub fn read_str(&mut self, max_len: usize) -> Result<&'a str, DecodeError> {
        let bytes = self.read_byte_array(max_len)?;
        std::str::from_utf8(bytes).map_err(|_| DecodeError::InvalidUtf8)
    }

    #[inline]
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

    #[inline]
    pub fn read_uuid(&mut self) -> Result<[u8; 16], DecodeError> {
        let mut uuid = self.read_array::<16>()?;
        uuid[..8].reverse();
        uuid[8..].reverse();
        Ok(uuid)
    }
}
