use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use xo_binary::Writer;

use crate::auth::parse_uuid;
use crate::error::ProtocolError;
use crate::item::write_len;
use crate::skin_model::skin_model;

pub const MAX_SKIN_SIDE: u32 = 512;
pub const MAX_SKIN_ANIMATIONS: usize = 64;
pub const MAX_PERSONA_PIECES: usize = 64;
pub const MAX_PIECE_TINTS: usize = 64;
pub const MAX_ANIMATION_TYPE: u32 = 3;
pub const MAX_EXPRESSION_TYPE: u32 = 1;

const MODEL_VERSION: &[u8] = b"0.0.0";

const PERSONA_PIECE_TYPES: [&str; 28] = [
    "skeleton",
    "body",
    "skin",
    "bottom",
    "feet",
    "dress",
    "top",
    "high_pants",
    "hand",
    "outerwear",
    "facial_hair",
    "mouth",
    "eyes",
    "hair",
    "hood",
    "back",
    "face_accessory",
    "head",
    "legs",
    "left_leg",
    "right_leg",
    "arms",
    "left_arm",
    "right_arm",
    "capes",
    "classic_skin",
    "emote",
    "unsupported",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkinAnimation {
    pub image: SkinImage,
    pub animation_type: u32,
    pub frame_count: f32,
    pub expression_type: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaPiece {
    pub piece_id: String,
    pub piece_type: u32,
    pub pack_id: [u8; 16],
    pub default: bool,
    pub product_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PieceTint {
    pub piece_type: String,
    pub colours: [[u8; 4]; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skin {
    pub skin_id: String,
    pub resource_patch: Vec<u8>,
    pub image: SkinImage,
    pub animations: Vec<SkinAnimation>,
    pub cape: SkinImage,
    pub geometry: Vec<u8>,
    pub geometry_engine_version: Vec<u8>,
    pub animation_data: Vec<u8>,
    pub cape_id: String,
    pub full_id: String,
    pub slim_arms: bool,
    pub colour: [u8; 4],
    pub persona_pieces: Vec<PersonaPiece>,
    pub piece_tints: Vec<PieceTint>,
    pub premium: bool,
    pub persona: bool,
    pub cape_on_classic: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawSkin {
    #[serde(rename = "SkinId")]
    skin_id: String,
    #[serde(default)]
    skin_resource_patch: String,
    skin_image_width: u32,
    skin_image_height: u32,
    skin_data: String,
    #[serde(default)]
    animated_image_data: Vec<RawAnimation>,
    #[serde(default)]
    cape_image_width: u32,
    #[serde(default)]
    cape_image_height: u32,
    #[serde(default)]
    cape_data: String,
    #[serde(default)]
    skin_geometry_data: String,
    #[serde(default)]
    skin_geometry_data_engine_version: String,
    #[serde(default)]
    skin_animation_data: String,
    #[serde(rename = "CapeId", default)]
    cape_id: String,
    #[serde(default)]
    arm_size: String,
    #[serde(rename = "SkinColor", default)]
    skin_colour: String,
    #[serde(default)]
    persona_pieces: Vec<RawPersonaPiece>,
    #[serde(rename = "PieceTintColors", default)]
    piece_tint_colours: Vec<RawPieceTint>,
    #[serde(default)]
    premium_skin: bool,
    #[serde(default)]
    persona_skin: bool,
    #[serde(default)]
    cape_on_classic_skin: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawAnimation {
    image: String,
    image_width: u32,
    image_height: u32,
    #[serde(rename = "Type")]
    animation_type: u32,
    frames: f64,
    #[serde(default)]
    animation_expression: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawPersonaPiece {
    #[serde(rename = "PieceId")]
    piece_id: String,
    piece_type: String,
    #[serde(rename = "PackId", default)]
    pack_id: String,
    #[serde(rename = "IsDefault", default)]
    default: bool,
    #[serde(rename = "ProductId", default)]
    product_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawPieceTint {
    piece_type: String,
    #[serde(rename = "Colors")]
    colours: [String; 4],
}

impl Skin {
    pub fn from_pixels(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        slim_arms: bool,
    ) -> Result<Self, ProtocolError> {
        let has_model = matches!((width, height), (64, 64) | (128, 128));
        let length = u64::from(width) * u64::from(height) * 4;
        if !has_model || u64::try_from(pixels.len()) != Ok(length) {
            return Err(ProtocolError::InvalidSkin("image size"));
        }
        let model = if slim_arms { "customSlim" } else { "custom" };
        let identifier = format!("geometry.humanoid.{model}");
        let patch = format!(r#"{{"geometry":{{"default":"{identifier}"}}}}"#);
        let digest = Sha256::digest(&pixels);
        let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let skin_id = format!("{digest}.{model}");
        Ok(Self {
            full_id: skin_id.clone(),
            skin_id,
            resource_patch: patch.into_bytes(),
            image: SkinImage {
                width,
                height,
                data: pixels,
            },
            geometry: skin_model(&identifier, slim_arms),
            geometry_engine_version: MODEL_VERSION.to_vec(),
            slim_arms,
            ..Self::default()
        })
    }

    pub fn from_client_data(client_data: &[u8]) -> Result<Self, ProtocolError> {
        let raw: RawSkin = serde_json::from_slice(client_data)
            .map_err(|_| ProtocolError::InvalidSkin("client data"))?;
        if raw.animated_image_data.len() > MAX_SKIN_ANIMATIONS {
            return Err(ProtocolError::InvalidSkin("too many animations"));
        }
        if raw.persona_pieces.len() > MAX_PERSONA_PIECES {
            return Err(ProtocolError::InvalidSkin("too many persona pieces"));
        }
        if raw.piece_tint_colours.len() > MAX_PIECE_TINTS {
            return Err(ProtocolError::InvalidSkin("too many piece tints"));
        }
        let image = image(raw.skin_image_width, raw.skin_image_height, &raw.skin_data)?;
        if image.data.is_empty() {
            return Err(ProtocolError::InvalidSkin("skin image"));
        }
        let animations = raw
            .animated_image_data
            .iter()
            .map(animation)
            .collect::<Result<Vec<_>, _>>()?;
        let persona_pieces = raw
            .persona_pieces
            .into_iter()
            .map(|piece| PersonaPiece {
                piece_type: persona_piece_type(&piece.piece_type),
                pack_id: parse_uuid(&piece.pack_id).unwrap_or([0; 16]),
                piece_id: piece.piece_id,
                default: piece.default,
                product_id: piece.product_id,
            })
            .collect();
        let piece_tints = raw
            .piece_tint_colours
            .into_iter()
            .map(|tint| PieceTint {
                colours: tint.colours.each_ref().map(|colour| hex_colour(colour)),
                piece_type: tint.piece_type,
            })
            .collect();
        let resource_patch = decode(&raw.skin_resource_patch)?;
        let named: Value = serde_json::from_slice(&resource_patch).unwrap_or_default();
        if !named["geometry"]["default"].is_string() {
            return Err(ProtocolError::InvalidSkin("geometry name"));
        }
        let geometry = decode(&raw.skin_geometry_data)?;
        if !geometry.is_empty()
            && serde_json::from_slice::<Value>(&without_comments(&geometry)).is_err()
        {
            return Err(ProtocolError::InvalidSkin("geometry"));
        }
        Ok(Self {
            full_id: raw.skin_id.clone(),
            skin_id: raw.skin_id,
            resource_patch,
            image,
            animations,
            cape: image_or_empty(raw.cape_image_width, raw.cape_image_height, &raw.cape_data)?,
            geometry,
            geometry_engine_version: decode(&raw.skin_geometry_data_engine_version)?,
            animation_data: decode(&raw.skin_animation_data)?,
            cape_id: raw.cape_id,
            slim_arms: raw.arm_size.eq_ignore_ascii_case("slim"),
            colour: hex_colour(&raw.skin_colour),
            persona_pieces,
            piece_tints,
            premium: raw.premium_skin,
            persona: raw.persona_skin,
            cape_on_classic: raw.cape_on_classic_skin,
        })
    }
}

fn decode(text: &str) -> Result<Vec<u8>, ProtocolError> {
    STANDARD
        .decode(text)
        .map_err(|_| ProtocolError::InvalidSkin("base64"))
}

fn image(width: u32, height: u32, data: &str) -> Result<SkinImage, ProtocolError> {
    if width > MAX_SKIN_SIDE || height > MAX_SKIN_SIDE {
        return Err(ProtocolError::InvalidSkin("image size"));
    }
    let expected = usize::try_from(u64::from(width) * u64::from(height) * 4)
        .map_err(|_| ProtocolError::InvalidSkin("image size"))?;
    if data.len() > expected.div_ceil(3) * 4 {
        return Err(ProtocolError::InvalidSkin("image size"));
    }
    let data = decode(data)?;
    if data.len() != expected {
        return Err(ProtocolError::InvalidSkin("image size"));
    }
    Ok(SkinImage {
        width,
        height,
        data,
    })
}

fn image_or_empty(width: u32, height: u32, data: &str) -> Result<SkinImage, ProtocolError> {
    if width == 0 && height == 0 && data.is_empty() {
        return Ok(SkinImage::default());
    }
    image(width, height, data)
}

fn animation(raw: &RawAnimation) -> Result<SkinAnimation, ProtocolError> {
    if raw.animation_type > MAX_ANIMATION_TYPE || raw.animation_expression > MAX_EXPRESSION_TYPE {
        return Err(ProtocolError::InvalidSkin("animation type"));
    }
    #[allow(clippy::cast_possible_truncation)]
    let frame_count = raw.frames as f32;
    if !frame_count.is_finite() || frame_count < 0.0 {
        return Err(ProtocolError::InvalidSkin("animation frames"));
    }
    Ok(SkinAnimation {
        image: image(raw.image_width, raw.image_height, &raw.image)?,
        animation_type: raw.animation_type,
        frame_count,
        expression_type: raw.animation_expression,
    })
}

fn persona_piece_type(text: &str) -> u32 {
    let name = text.strip_prefix("persona_").unwrap_or(text);
    PERSONA_PIECE_TYPES
        .iter()
        .position(|known| *known == name)
        .and_then(|index| u32::try_from(index + 1).ok())
        .unwrap_or(0)
}

fn tint_wire_type(piece_type: &str) -> &str {
    match piece_type {
        "persona_hand" => "hands",
        "persona_facial_hair" => "facialhair",
        "persona_face_accessory" => "faceaccessory",
        "persona_left_leg" => "leftleg",
        "persona_right_leg" => "rightleg",
        "persona_left_arm" => "leftarm",
        "persona_right_arm" => "rightarm",
        "persona_classic_skin" => "classicskin",
        other => other.strip_prefix("persona_").unwrap_or(other),
    }
}

fn hex_colour(text: &str) -> [u8; 4] {
    let digits = text.strip_prefix('#').unwrap_or(text);
    let Ok(value) = u32::from_str_radix(digits, 16) else {
        return [0; 4];
    };
    match digits.len() {
        6 => {
            let [_, r, g, b] = value.to_be_bytes();
            [r, g, b, 0xff]
        }
        8 => {
            let [a, r, g, b] = value.to_be_bytes();
            [r, g, b, a]
        }
        _ => [0; 4],
    }
}

fn write_colour(writer: &mut Writer<'_>, [r, g, b, a]: [u8; 4]) {
    writer.write_slice(&[b, g, r, a]);
}

fn write_image(writer: &mut Writer<'_>, image: &SkinImage) -> Result<(), ProtocolError> {
    writer.write_u32_le(image.width);
    writer.write_u32_le(image.height);
    writer.write_byte_array(&image.data)?;
    Ok(())
}

pub(crate) fn write_skin(writer: &mut Writer<'_>, skin: &Skin) -> Result<(), ProtocolError> {
    writer.write_str(&skin.skin_id)?;
    writer.write_byte_array(&skin.resource_patch)?;
    write_image(writer, &skin.image)?;
    write_len(writer, skin.animations.len())?;
    for animation in &skin.animations {
        write_image(writer, &animation.image)?;
        writer.write_var_u32(animation.animation_type);
        writer.write_f32_le(animation.frame_count);
        writer.write_var_u32(animation.expression_type);
    }
    write_image(writer, &skin.cape)?;
    writer.write_byte_array(&skin.geometry)?;
    writer.write_byte_array(&skin.geometry_engine_version)?;
    writer.write_byte_array(&skin.animation_data)?;
    writer.write_str(&skin.cape_id)?;
    writer.write_str(&skin.full_id)?;
    writer.write_u8(u8::from(!skin.slim_arms));
    write_colour(writer, skin.colour);
    write_len(writer, skin.persona_pieces.len())?;
    for piece in &skin.persona_pieces {
        writer.write_str(&piece.piece_id)?;
        writer.write_u32_le(piece.piece_type);
        writer.write_uuid(piece.pack_id);
        writer.write_bool(piece.default);
        writer.write_str(&piece.product_id)?;
    }
    write_len(writer, skin.piece_tints.len())?;
    for tint in &skin.piece_tints {
        writer.write_str(tint_wire_type(&tint.piece_type))?;
        for colour in tint.colours {
            write_colour(writer, colour);
        }
    }
    writer.write_bool(skin.premium);
    writer.write_bool(skin.persona);
    writer.write_bool(skin.cape_on_classic);
    writer.write_bool(true);
    writer.write_bool(true);
    writer.write_str("True")?;
    writer.write_str("")?;
    Ok(())
}

fn without_comments(json: &[u8]) -> Vec<u8> {
    let mut kept = Vec::with_capacity(json.len());
    let mut rest = json;
    let mut is_text = false;
    while let Some((&byte, after)) = rest.split_first() {
        let next = after.first();
        let is_comment = !is_text && byte == b'/' && matches!(next, Some(b'/' | b'*'));
        if is_comment {
            let end: &[u8] = if next == Some(&b'/') { b"\n" } else { b"*/" };
            let body = after.get(1..).unwrap_or_default();
            let end_at = body.windows(end.len()).position(|window| window == end);
            rest = end_at
                .and_then(|at| body.get(at + end.len()..))
                .unwrap_or_default();
            continue;
        }
        kept.push(byte);
        rest = after;
        if is_text && byte == b'\\' {
            kept.extend(next);
            rest = after.get(1..).unwrap_or_default();
        } else if byte == b'"' {
            is_text = !is_text;
        }
    }
    kept
}
