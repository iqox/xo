use xo_binary::{Reader, Writer};
use xo_protocol::{
    MAX_ANIMATION_TYPE, MAX_EXPRESSION_TYPE, MAX_PERSONA_PIECES, MAX_PIECE_TINTS,
    MAX_SKIN_ANIMATIONS, MAX_SKIN_SIDE, PersonaPiece, PieceTint, Skin, SkinAnimation, SkinImage,
};

use crate::replay::{MAX_REPLAY_BYTES, ReplayError};

const INVALID: ReplayError = ReplayError::Invalid("skin");

pub(crate) fn write_skin(writer: &mut Writer<'_>, skin: &Skin) -> Result<(), ReplayError> {
    for text in [&skin.skin_id, &skin.cape_id, &skin.full_id] {
        writer.write_str(text)?;
    }
    for bytes in [
        &skin.resource_patch,
        &skin.geometry,
        &skin.geometry_engine_version,
        &skin.animation_data,
    ] {
        writer.write_byte_array(bytes)?;
    }
    write_image(writer, &skin.image)?;
    write_image(writer, &skin.cape)?;
    for flag in [
        skin.slim_arms,
        skin.premium,
        skin.persona,
        skin.cape_on_classic,
    ] {
        writer.write_bool(flag);
    }
    writer.write_slice(&skin.colour);
    write_count(writer, skin.animations.len())?;
    for animation in &skin.animations {
        write_image(writer, &animation.image)?;
        writer.write_var_u32(animation.animation_type);
        writer.write_f32_le(animation.frame_count);
        writer.write_var_u32(animation.expression_type);
    }
    write_count(writer, skin.persona_pieces.len())?;
    for piece in &skin.persona_pieces {
        writer.write_str(&piece.piece_id)?;
        writer.write_var_u32(piece.piece_type);
        writer.write_slice(&piece.pack_id);
        writer.write_bool(piece.default);
        writer.write_str(&piece.product_id)?;
    }
    write_count(writer, skin.piece_tints.len())?;
    for tint in &skin.piece_tints {
        writer.write_str(&tint.piece_type)?;
        writer.write_slice(tint.colours.as_flattened());
    }
    Ok(())
}

pub(crate) fn read_skin(reader: &mut Reader<'_>) -> Result<Skin, ReplayError> {
    let mut skin = Skin::default();
    for text in [&mut skin.skin_id, &mut skin.cape_id, &mut skin.full_id] {
        *text = read_text(reader)?;
    }
    for bytes in [
        &mut skin.resource_patch,
        &mut skin.geometry,
        &mut skin.geometry_engine_version,
        &mut skin.animation_data,
    ] {
        *bytes = reader.read_byte_array(MAX_REPLAY_BYTES)?.to_vec();
    }
    skin.image = read_image(reader)?;
    skin.cape = read_image(reader)?;
    for flag in [
        &mut skin.slim_arms,
        &mut skin.premium,
        &mut skin.persona,
        &mut skin.cape_on_classic,
    ] {
        *flag = reader.read_bool()?;
    }
    skin.colour = reader.read_array()?;
    skin.animations.clear();
    for _ in 0..read_count(reader, MAX_SKIN_ANIMATIONS)? {
        let animation = SkinAnimation {
            image: read_image(reader)?,
            animation_type: reader.read_var_u32()?,
            frame_count: reader.read_f32_le()?,
            expression_type: reader.read_var_u32()?,
        };
        if animation.animation_type > MAX_ANIMATION_TYPE
            || animation.expression_type > MAX_EXPRESSION_TYPE
            || !animation.frame_count.is_finite()
        {
            return Err(INVALID);
        }
        skin.animations.push(animation);
    }
    skin.persona_pieces.clear();
    for _ in 0..read_count(reader, MAX_PERSONA_PIECES)? {
        skin.persona_pieces.push(PersonaPiece {
            piece_id: read_text(reader)?,
            piece_type: reader.read_var_u32()?,
            pack_id: reader.read_array()?,
            default: reader.read_bool()?,
            product_id: read_text(reader)?,
        });
    }
    skin.piece_tints.clear();
    for _ in 0..read_count(reader, MAX_PIECE_TINTS)? {
        let piece_type = read_text(reader)?;
        let mut colours = [[0; 4]; 4];
        for colour in &mut colours {
            *colour = reader.read_array()?;
        }
        skin.piece_tints.push(PieceTint {
            piece_type,
            colours,
        });
    }
    Ok(skin)
}

fn write_count(writer: &mut Writer<'_>, count: usize) -> Result<(), ReplayError> {
    writer.write_u8(u8::try_from(count).map_err(|_| INVALID)?);
    Ok(())
}

fn read_count(reader: &mut Reader<'_>, max: usize) -> Result<usize, ReplayError> {
    let count = usize::from(reader.read_u8()?);
    (count <= max).then_some(count).ok_or(INVALID)
}

fn read_text(reader: &mut Reader<'_>) -> Result<String, ReplayError> {
    Ok(reader.read_str(MAX_REPLAY_BYTES)?.to_owned())
}

fn write_image(writer: &mut Writer<'_>, image: &SkinImage) -> Result<(), ReplayError> {
    writer.write_u32_le(image.width);
    writer.write_u32_le(image.height);
    writer.write_byte_array(&image.data)?;
    Ok(())
}

fn read_image(reader: &mut Reader<'_>) -> Result<SkinImage, ReplayError> {
    let (width, height) = (reader.read_u32_le()?, reader.read_u32_le()?);
    let data = reader.read_byte_array(MAX_REPLAY_BYTES)?.to_vec();
    let is_valid = width <= MAX_SKIN_SIDE
        && height <= MAX_SKIN_SIDE
        && u64::try_from(data.len()) == Ok(u64::from(width) * u64::from(height) * 4);
    let image = SkinImage {
        width,
        height,
        data,
    };
    is_valid.then_some(image).ok_or(INVALID)
}
