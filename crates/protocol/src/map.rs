use xo_binary::{Reader, Writer};

use crate::error::ProtocolError;
use crate::item::write_len;

pub const MAP_SIDE: usize = 128;
pub const MAX_CLIENT_MAP_PIXELS: usize = MAP_SIDE * MAP_SIDE;

const CLIENT_PIXEL_BYTES: usize = 6;
const OVERWORLD: u8 = 0;
const SMALLEST_SCALE: u8 = 0;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MapItemData {
    pub id: i64,
    pub is_new: bool,
    pub start: [u8; 2],
    pub width: u8,
    pub pixels: Vec<[u8; 4]>,
}

pub(crate) fn write_map_item_data(
    writer: &mut Writer<'_>,
    map: &MapItemData,
) -> Result<(), ProtocolError> {
    let width = usize::from(map.width);
    let height = map.pixels.len().checked_div(width).unwrap_or(0);
    let [x, y] = map.start.map(usize::from);
    let is_inside =
        x + width <= MAP_SIDE && y.checked_add(height).is_some_and(|end| end <= MAP_SIDE);
    if !is_inside || height == 0 || map.pixels.len() != width * height {
        return Err(ProtocolError::InvalidMapArea);
    }
    writer.write_var_i64(map.id);
    writer.write_u8(OVERWORLD);
    writer.write_bool(false);
    for _ in 0..3 {
        writer.write_var_i32(0);
    }
    writer.write_bool(map.is_new);
    if map.is_new {
        writer.write_var_u32(1);
        writer.write_var_i64(map.id);
    }
    writer.write_bool(true);
    writer.write_u8(SMALLEST_SCALE);
    writer.write_bool(false);
    writer.write_bool(false);
    for side in [width, height, x, y] {
        writer.write_bool(true);
        writer.write_var_i32(i32::try_from(side).map_err(|_| ProtocolError::InvalidMapArea)?);
    }
    writer.write_bool(true);
    write_len(writer, map.pixels.len())?;
    for pixel in &map.pixels {
        writer.write_u32_le(u32::from_le_bytes(*pixel));
    }
    Ok(())
}

pub(crate) fn read_map_info_request(reader: &mut Reader<'_>) -> Result<i64, ProtocolError> {
    let id = reader.read_var_i64()?;
    let count = usize::try_from(reader.read_u32_le()?).unwrap_or(usize::MAX);
    if count > MAX_CLIENT_MAP_PIXELS {
        return Err(ProtocolError::CollectionLimitExceeded {
            len: count,
            limit: MAX_CLIENT_MAP_PIXELS,
        });
    }
    reader.skip(count * CLIENT_PIXEL_BYTES)?;
    Ok(id)
}
