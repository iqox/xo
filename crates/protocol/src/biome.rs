use std::collections::BTreeMap;

use xo_binary::Writer;

use crate::error::ProtocolError;
use crate::item::write_len;

const BUILT_IN_BIOME: i16 = -1;

#[derive(Clone, Debug, PartialEq)]
pub struct BiomeDefinition {
    pub name: String,
    pub temperature: f32,
    pub downfall: f32,
    pub foliage_snow: f32,
    pub depth: f32,
    pub scale: f32,
    pub map_water_color: i32,
    pub rain: bool,
    pub tags: Vec<String>,
}

pub(crate) fn write_biome_definitions(
    writer: &mut Writer<'_>,
    biomes: &[BiomeDefinition],
) -> Result<(), ProtocolError> {
    let mut texts: Vec<&str> = Vec::new();
    let mut indices = BTreeMap::new();
    let mut index = |text| -> Result<u16, ProtocolError> {
        let next = texts.len();
        let found = *indices.entry(text).or_insert(next);
        if found == next {
            texts.push(text);
        }
        u16::try_from(found).map_err(|_| ProtocolError::TooManyBiomeTexts)
    };
    write_len(writer, biomes.len())?;
    for biome in biomes {
        writer.write_u16_le(index(&biome.name)?);
        writer.write_i16_le(BUILT_IN_BIOME);
        for value in [
            biome.temperature,
            biome.downfall,
            biome.foliage_snow,
            biome.depth,
            biome.scale,
        ] {
            writer.write_f32_le(value);
        }
        writer.write_i32_le(biome.map_water_color);
        writer.write_bool(biome.rain);
        writer.write_bool(true);
        write_len(writer, biome.tags.len())?;
        for tag in &biome.tags {
            writer.write_u16_le(index(tag)?);
        }
        writer.write_bool(false);
    }
    write_len(writer, texts.len())?;
    for text in texts {
        writer.write_str(text)?;
    }
    Ok(())
}
