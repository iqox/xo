use bytes::Bytes;
use xo_binary::{Reader, Writer};

use crate::error::ProtocolError;
use crate::game::MAX_PACK_ID_BYTES;
use crate::item::write_len;

pub const ID_RESOURCE_PACK_DATA_INFO: u16 = 82;
pub const ID_RESOURCE_PACK_CHUNK_DATA: u16 = 83;
pub const ID_RESOURCE_PACK_CHUNK_REQUEST: u16 = 84;

const PACK_TYPE_RESOURCES: u8 = 6;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OfferedPack {
    pub uuid: [u8; 16],
    pub version: String,
    pub size: u64,
    pub key: String,
    pub address: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PackOffer {
    pub is_required: bool,
    pub packs: Vec<OfferedPack>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourcePackDataInfo {
    pub id: String,
    pub chunk_size: u32,
    pub chunk_count: u32,
    pub size: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourcePackChunkData {
    pub id: String,
    pub index: u32,
    pub offset: u64,
    pub data: Bytes,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourcePackChunkRequest {
    pub id: String,
    pub index: i32,
}

impl ResourcePackChunkRequest {
    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut reader = Reader::new(payload);
        let id = reader.read_str(MAX_PACK_ID_BYTES)?.to_owned();
        let index = reader.read_i32_le()?;
        match reader.remaining() {
            0 => Ok(Self { id, index }),
            remaining => Err(ProtocolError::TrailingBytes { remaining }),
        }
    }
}

#[must_use]
pub fn uuid_text(uuid: [u8; 16]) -> String {
    let digits = format!("{:032x}", u128::from_be_bytes(uuid));
    let parts = [0..8, 8..12, 12..16, 16..20, 20..32];
    parts.map(|part| &digits[part]).join("-")
}

pub(crate) fn write_resource_packs_info(
    writer: &mut Writer<'_>,
    offer: &PackOffer,
) -> Result<(), ProtocolError> {
    writer.write_bool(offer.is_required);
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_bool(false);
    writer.write_uuid([0; 16]);
    writer.write_str("")?;
    write_len(writer, offer.packs.len())?;
    for pack in &offer.packs {
        writer.write_uuid(pack.uuid);
        writer.write_str(&pack.version)?;
        writer.write_u64_le(pack.size);
        writer.write_str(&pack.key)?;
        writer.write_str("")?;
        if pack.key.is_empty() {
            writer.write_str("")?;
        } else {
            writer.write_str(&uuid_text(pack.uuid))?;
        }
        writer.write_bool(false);
        writer.write_bool(false);
        writer.write_bool(false);
        writer.write_str(&pack.address)?;
    }
    Ok(())
}

pub(crate) fn write_stacked_packs(
    writer: &mut Writer<'_>,
    offer: &PackOffer,
) -> Result<(), ProtocolError> {
    write_len(writer, offer.packs.len())?;
    for pack in &offer.packs {
        writer.write_str(&uuid_text(pack.uuid))?;
        writer.write_str(&pack.version)?;
        writer.write_str("")?;
    }
    Ok(())
}

pub(crate) fn write_resource_pack_data_info(
    writer: &mut Writer<'_>,
    info: &ResourcePackDataInfo,
) -> Result<(), ProtocolError> {
    writer.write_str(&info.id)?;
    writer.write_u32_le(info.chunk_size);
    writer.write_u32_le(info.chunk_count);
    writer.write_u64_le(info.size);
    writer.write_byte_array(&info.sha256)?;
    writer.write_bool(false);
    writer.write_u8(PACK_TYPE_RESOURCES);
    Ok(())
}

pub(crate) fn write_resource_pack_chunk_data(
    writer: &mut Writer<'_>,
    chunk: &ResourcePackChunkData,
) -> Result<(), ProtocolError> {
    writer.write_str(&chunk.id)?;
    writer.write_u32_le(chunk.index);
    writer.write_u64_le(chunk.offset);
    writer.write_byte_array(&chunk.data)?;
    Ok(())
}
