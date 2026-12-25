use std::collections::BTreeMap;

use xo_binary::{Reader, Writer};

use crate::error::NbtError;
use crate::tag::{
    NbtEncoding, NbtTag, TAG_BYTE, TAG_BYTE_ARRAY, TAG_COMPOUND, TAG_DOUBLE, TAG_END, TAG_FLOAT,
    TAG_INT, TAG_INT_ARRAY, TAG_LIST, TAG_LONG, TAG_LONG_ARRAY, TAG_SHORT, TAG_STRING,
};

pub const MAX_NBT_DEPTH: usize = 64;
pub const MAX_NBT_STRING_LEN: usize = i16::MAX as usize;
pub const MAX_NBT_LIST_LEN: usize = 65_536;
pub const MAX_NBT_COMPOUND_FIELDS: usize = 4_096;
pub const MAX_NBT_TOTAL_TAGS: usize = 65_536;
pub const MAX_NBT_TOTAL_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_STORED_NBT_TOTAL_TAGS: usize = 1_048_576;
pub const MAX_STORED_NBT_TOTAL_BYTES: usize = 32 * 1024 * 1024;

const MAX_RESERVED_ITEMS: usize = 256;

struct DecodeBudget {
    start_remaining: usize,
    tags_read: usize,
    max_tags: usize,
    max_items: usize,
    max_bytes: usize,
}

impl DecodeBudget {
    const fn new(reader: &Reader<'_>) -> Self {
        Self {
            start_remaining: reader.remaining(),
            tags_read: 0,
            max_tags: MAX_NBT_TOTAL_TAGS,
            max_items: MAX_NBT_LIST_LEN,
            max_bytes: MAX_NBT_TOTAL_BYTES,
        }
    }

    const fn stored(reader: &Reader<'_>) -> Self {
        Self {
            max_tags: MAX_STORED_NBT_TOTAL_TAGS,
            max_items: MAX_STORED_NBT_TOTAL_TAGS,
            max_bytes: MAX_STORED_NBT_TOTAL_BYTES,
            ..Self::new(reader)
        }
    }

    const fn bytes_consumed(&self, reader: &Reader<'_>) -> usize {
        self.start_remaining.saturating_sub(reader.remaining())
    }

    fn check_bytes(&self, reader: &Reader<'_>) -> Result<(), NbtError> {
        if self.bytes_consumed(reader) > self.max_bytes {
            return Err(NbtError::TotalBytesLimitExceeded {
                max: self.max_bytes,
            });
        }
        Ok(())
    }

    fn check_additional_bytes(
        &self,
        reader: &Reader<'_>,
        additional: usize,
    ) -> Result<(), NbtError> {
        if self.bytes_consumed(reader).saturating_add(additional) > self.max_bytes {
            return Err(NbtError::TotalBytesLimitExceeded {
                max: self.max_bytes,
            });
        }
        Ok(())
    }

    fn record_tag(&mut self, reader: &Reader<'_>) -> Result<(), NbtError> {
        self.check_bytes(reader)?;
        self.tags_read = self.tags_read.saturating_add(1);
        if self.tags_read > self.max_tags {
            return Err(NbtError::TotalTagsLimitExceeded { max: self.max_tags });
        }
        Ok(())
    }
}

pub fn decode(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
) -> Result<(String, NbtTag), NbtError> {
    let budget = DecodeBudget::new(reader);
    decode_within(reader, encoding, budget)
}

pub fn decode_stored(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
) -> Result<(String, NbtTag), NbtError> {
    let budget = DecodeBudget::stored(reader);
    decode_within(reader, encoding, budget)
}

fn decode_within(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
    mut budget: DecodeBudget,
) -> Result<(String, NbtTag), NbtError> {
    let root_tag = reader.read_u8()?;
    if root_tag != TAG_COMPOUND {
        return Err(NbtError::RootNotCompound(root_tag));
    }
    decode_compound_root(reader, encoding, &mut budget)
}

pub fn decode_optional(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
) -> Result<Option<(String, NbtTag)>, NbtError> {
    let mut budget = DecodeBudget::new(reader);
    let root_tag = reader.read_u8()?;
    if root_tag == TAG_END {
        return Ok(None);
    }
    if root_tag != TAG_COMPOUND {
        return Err(NbtError::RootNotCompound(root_tag));
    }
    decode_compound_root(reader, encoding, &mut budget).map(Some)
}

fn decode_compound_root(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
    budget: &mut DecodeBudget,
) -> Result<(String, NbtTag), NbtError> {
    budget.record_tag(reader)?;
    let root_name = read_string(reader, encoding, budget)?;
    let root = read_compound(reader, encoding, 0, budget)?;
    Ok((root_name, root))
}

pub fn encode(
    writer: &mut Writer<'_>,
    encoding: NbtEncoding,
    root_name: &str,
    root: &NbtTag,
) -> Result<(), NbtError> {
    let NbtTag::Compound(fields) = root else {
        return Err(NbtError::RootNotCompound(root.tag_id()));
    };
    writer.write_u8(TAG_COMPOUND);
    write_string(writer, encoding, root_name)?;
    write_compound(writer, encoding, fields, 0)
}

fn read_int(reader: &mut Reader<'_>, encoding: NbtEncoding) -> Result<i32, NbtError> {
    match encoding {
        NbtEncoding::LittleEndian => Ok(reader.read_i32_le()?),
        NbtEncoding::NetworkLittleEndian => Ok(reader.read_var_i32()?),
    }
}

fn write_int(writer: &mut Writer<'_>, encoding: NbtEncoding, value: i32) {
    match encoding {
        NbtEncoding::LittleEndian => writer.write_i32_le(value),
        NbtEncoding::NetworkLittleEndian => writer.write_var_i32(value),
    }
}

fn read_long(reader: &mut Reader<'_>, encoding: NbtEncoding) -> Result<i64, NbtError> {
    match encoding {
        NbtEncoding::LittleEndian => Ok(reader.read_i64_le()?),
        NbtEncoding::NetworkLittleEndian => Ok(reader.read_var_i64()?),
    }
}

fn write_long(writer: &mut Writer<'_>, encoding: NbtEncoding, value: i64) {
    match encoding {
        NbtEncoding::LittleEndian => writer.write_i64_le(value),
        NbtEncoding::NetworkLittleEndian => writer.write_var_i64(value),
    }
}

fn read_string(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
    budget: &DecodeBudget,
) -> Result<String, NbtError> {
    let text = match encoding {
        NbtEncoding::LittleEndian => reader.read_str_u16_le(MAX_NBT_STRING_LEN)?,
        NbtEncoding::NetworkLittleEndian => reader.read_str(MAX_NBT_STRING_LEN)?,
    };
    budget.check_bytes(reader)?;
    Ok(text.to_owned())
}

fn write_string(
    writer: &mut Writer<'_>,
    encoding: NbtEncoding,
    value: &str,
) -> Result<(), NbtError> {
    if value.len() > MAX_NBT_STRING_LEN {
        return Err(NbtError::CollectionLimitExceeded {
            max: MAX_NBT_STRING_LEN,
            got: value.len(),
        });
    }
    match encoding {
        NbtEncoding::LittleEndian => writer.write_str_u16_le(value)?,
        NbtEncoding::NetworkLittleEndian => writer.write_str(value)?,
    }
    Ok(())
}

fn read_length(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
    max: usize,
) -> Result<usize, NbtError> {
    let raw = read_int(reader, encoding)?;
    if raw < 0 {
        return Err(NbtError::NegativeLength(raw));
    }
    let len = raw as usize;
    if len > max {
        return Err(NbtError::CollectionLimitExceeded { max, got: len });
    }
    Ok(len)
}

fn write_length(
    writer: &mut Writer<'_>,
    encoding: NbtEncoding,
    len: usize,
    max: usize,
) -> Result<(), NbtError> {
    if len > max {
        return Err(NbtError::CollectionLimitExceeded { max, got: len });
    }
    let raw =
        i32::try_from(len).map_err(|_| NbtError::CollectionLimitExceeded { max, got: len })?;
    write_int(writer, encoding, raw);
    Ok(())
}

fn read_compound(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
    depth: usize,
    budget: &mut DecodeBudget,
) -> Result<NbtTag, NbtError> {
    if depth > MAX_NBT_DEPTH {
        return Err(NbtError::DepthLimitExceeded { max: MAX_NBT_DEPTH });
    }
    let mut fields = BTreeMap::new();
    loop {
        let tag_id = reader.read_u8()?;
        if tag_id == TAG_END {
            budget.check_bytes(reader)?;
            return Ok(NbtTag::Compound(fields));
        }
        if tag_id > TAG_LONG_ARRAY {
            return Err(NbtError::UnknownTag(tag_id));
        }
        if fields.len() >= MAX_NBT_COMPOUND_FIELDS {
            return Err(NbtError::CollectionLimitExceeded {
                max: MAX_NBT_COMPOUND_FIELDS,
                got: fields.len() + 1,
            });
        }
        budget.record_tag(reader)?;
        let key = read_string(reader, encoding, budget)?;
        let value = read_payload(reader, encoding, tag_id, depth + 1, budget)?;
        fields.insert(key, value);
    }
}

fn read_list(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
    depth: usize,
    budget: &mut DecodeBudget,
) -> Result<NbtTag, NbtError> {
    if depth > MAX_NBT_DEPTH {
        return Err(NbtError::DepthLimitExceeded { max: MAX_NBT_DEPTH });
    }
    let elem_tag = reader.read_u8()?;
    let len = read_length(reader, encoding, budget.max_items)?;
    if elem_tag > TAG_LONG_ARRAY {
        return Err(NbtError::UnknownTag(elem_tag));
    }
    if len == 0 {
        budget.check_bytes(reader)?;
        return Ok(NbtTag::List(Vec::new()));
    }
    if elem_tag == TAG_END {
        return Err(NbtError::InvalidListElementTag);
    }
    if budget.tags_read.saturating_add(len) > budget.max_tags {
        return Err(NbtError::TotalTagsLimitExceeded {
            max: budget.max_tags,
        });
    }
    budget.check_additional_bytes(reader, len)?;
    let mut items = Vec::with_capacity(len.min(MAX_RESERVED_ITEMS));
    for _ in 0..len {
        budget.record_tag(reader)?;
        items.push(read_payload(reader, encoding, elem_tag, depth + 1, budget)?);
    }
    Ok(NbtTag::List(items))
}

fn read_payload(
    reader: &mut Reader<'_>,
    encoding: NbtEncoding,
    tag_id: u8,
    depth: usize,
    budget: &mut DecodeBudget,
) -> Result<NbtTag, NbtError> {
    let tag = match tag_id {
        TAG_BYTE => NbtTag::Byte(reader.read_i8()?),
        TAG_SHORT => NbtTag::Short(reader.read_i16_le()?),
        TAG_INT => NbtTag::Int(read_int(reader, encoding)?),
        TAG_LONG => NbtTag::Long(read_long(reader, encoding)?),
        TAG_FLOAT => NbtTag::Float(reader.read_f32_le()?),
        TAG_DOUBLE => NbtTag::Double(reader.read_f64_le()?),
        TAG_BYTE_ARRAY => {
            let len = read_length(reader, encoding, MAX_NBT_LIST_LEN)?;
            budget.check_additional_bytes(reader, len)?;
            NbtTag::ByteArray(reader.read_slice(len)?.to_vec())
        }
        TAG_STRING => NbtTag::String(read_string(reader, encoding, budget)?),
        TAG_LIST => return read_list(reader, encoding, depth, budget),
        TAG_COMPOUND => return read_compound(reader, encoding, depth, budget),
        TAG_INT_ARRAY => {
            let len = read_length(reader, encoding, MAX_NBT_LIST_LEN)?;
            let min_elem_bytes = match encoding {
                NbtEncoding::LittleEndian => 4,
                NbtEncoding::NetworkLittleEndian => 1,
            };
            budget.check_additional_bytes(reader, len.saturating_mul(min_elem_bytes))?;
            let mut items = Vec::with_capacity(len.min(MAX_RESERVED_ITEMS));
            for _ in 0..len {
                items.push(read_int(reader, encoding)?);
            }
            NbtTag::IntArray(items)
        }
        TAG_LONG_ARRAY => {
            let len = read_length(reader, encoding, MAX_NBT_LIST_LEN)?;
            let min_elem_bytes = match encoding {
                NbtEncoding::LittleEndian => 8,
                NbtEncoding::NetworkLittleEndian => 1,
            };
            budget.check_additional_bytes(reader, len.saturating_mul(min_elem_bytes))?;
            let mut items = Vec::with_capacity(len.min(MAX_RESERVED_ITEMS));
            for _ in 0..len {
                items.push(read_long(reader, encoding)?);
            }
            NbtTag::LongArray(items)
        }
        other => return Err(NbtError::UnknownTag(other)),
    };
    budget.check_bytes(reader)?;
    Ok(tag)
}

fn write_compound(
    writer: &mut Writer<'_>,
    encoding: NbtEncoding,
    fields: &BTreeMap<String, NbtTag>,
    depth: usize,
) -> Result<(), NbtError> {
    if depth > MAX_NBT_DEPTH {
        return Err(NbtError::DepthLimitExceeded { max: MAX_NBT_DEPTH });
    }
    if fields.len() > MAX_NBT_COMPOUND_FIELDS {
        return Err(NbtError::CollectionLimitExceeded {
            max: MAX_NBT_COMPOUND_FIELDS,
            got: fields.len(),
        });
    }
    for (key, value) in fields {
        writer.write_u8(value.tag_id());
        write_string(writer, encoding, key)?;
        write_payload(writer, encoding, value, depth + 1)?;
    }
    writer.write_u8(TAG_END);
    Ok(())
}

fn write_list(
    writer: &mut Writer<'_>,
    encoding: NbtEncoding,
    items: &[NbtTag],
    depth: usize,
) -> Result<(), NbtError> {
    if depth > MAX_NBT_DEPTH {
        return Err(NbtError::DepthLimitExceeded { max: MAX_NBT_DEPTH });
    }
    let Some(first) = items.first() else {
        writer.write_u8(TAG_END);
        write_length(writer, encoding, 0, MAX_NBT_LIST_LEN)?;
        return Ok(());
    };
    let expected = first.tag_id();
    for item in items {
        let got = item.tag_id();
        if got != expected {
            return Err(NbtError::ListTypeMismatch { expected, got });
        }
    }
    let max = match encoding {
        NbtEncoding::LittleEndian => MAX_STORED_NBT_TOTAL_TAGS,
        NbtEncoding::NetworkLittleEndian => MAX_NBT_LIST_LEN,
    };
    if items.len() > max {
        return Err(NbtError::CollectionLimitExceeded {
            max,
            got: items.len(),
        });
    }
    writer.write_u8(expected);
    write_length(writer, encoding, items.len(), max)?;
    for item in items {
        write_payload(writer, encoding, item, depth + 1)?;
    }
    Ok(())
}

fn write_payload(
    writer: &mut Writer<'_>,
    encoding: NbtEncoding,
    tag: &NbtTag,
    depth: usize,
) -> Result<(), NbtError> {
    match tag {
        NbtTag::Byte(v) => writer.write_i8(*v),
        NbtTag::Short(v) => writer.write_i16_le(*v),
        NbtTag::Int(v) => write_int(writer, encoding, *v),
        NbtTag::Long(v) => write_long(writer, encoding, *v),
        NbtTag::Float(v) => writer.write_f32_le(*v),
        NbtTag::Double(v) => writer.write_f64_le(*v),
        NbtTag::ByteArray(bytes) => {
            write_length(writer, encoding, bytes.len(), MAX_NBT_LIST_LEN)?;
            writer.write_slice(bytes);
        }
        NbtTag::String(text) => write_string(writer, encoding, text)?,
        NbtTag::List(items) => write_list(writer, encoding, items, depth)?,
        NbtTag::Compound(fields) => write_compound(writer, encoding, fields, depth)?,
        NbtTag::IntArray(items) => {
            write_length(writer, encoding, items.len(), MAX_NBT_LIST_LEN)?;
            for &item in items {
                write_int(writer, encoding, item);
            }
        }
        NbtTag::LongArray(items) => {
            write_length(writer, encoding, items.len(), MAX_NBT_LIST_LEN)?;
            for &item in items {
                write_long(writer, encoding, item);
            }
        }
    }
    Ok(())
}
