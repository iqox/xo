use xo_binary::{Reader, Writer};

use crate::error::ProtocolError;

pub const MAX_TEXT_BYTES: usize = 4_096;
pub const MAX_TEXT_NAME_BYTES: usize = 256;
pub const MAX_TEXT_XUID_BYTES: usize = 64;
pub const MAX_TEXT_PLATFORM_BYTES: usize = 256;

const TYPE_RAW: u8 = 0;
const TYPE_CHAT: u8 = 1;
const TYPE_TRANSLATION: u8 = 2;
const TYPE_POPUP: u8 = 3;
const TYPE_JUKEBOX_POPUP: u8 = 4;
const TYPE_TIP: u8 = 5;
const TYPE_SYSTEM: u8 = 6;
const TYPE_WHISPER: u8 = 7;
const TYPE_ANNOUNCEMENT: u8 = 8;

const MESSAGE_ONLY: u8 = 0;
const AUTHOR_AND_MESSAGE: u8 = 1;
const MESSAGE_AND_PARAMETERS: u8 = 2;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthoredText {
    pub name: String,
    pub xuid: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Text {
    Chat(AuthoredText),
    Whisper(AuthoredText),
    System(String),
    Tip(String),
    Popup(String),
    JukeboxPopup(String),
    Translation {
        key: &'static str,
        parameters: Vec<String>,
    },
}

pub(crate) fn write_text(writer: &mut Writer<'_>, text: &Text) -> Result<(), ProtocolError> {
    writer.write_bool(matches!(text, Text::Translation { .. }));
    let xuid = match text {
        Text::Chat(authored) => write_authored(writer, TYPE_CHAT, authored)?,
        Text::Whisper(authored) => write_authored(writer, TYPE_WHISPER, authored)?,
        Text::System(message) => write_message(writer, TYPE_SYSTEM, message)?,
        Text::Tip(message) => write_message(writer, TYPE_TIP, message)?,
        Text::Popup(message) => write_with_parameters(writer, TYPE_POPUP, message, &[])?,
        Text::JukeboxPopup(message) => {
            write_with_parameters(writer, TYPE_JUKEBOX_POPUP, message, &[])?
        }
        Text::Translation { key, parameters } => {
            write_with_parameters(writer, TYPE_TRANSLATION, key, parameters)?
        }
    };
    writer.write_str(xuid)?;
    writer.write_str("")?;
    writer.write_bool(false);
    Ok(())
}

fn write_message(
    writer: &mut Writer<'_>,
    kind: u8,
    message: &str,
) -> Result<&'static str, ProtocolError> {
    writer.write_slice(&[MESSAGE_ONLY, kind]);
    writer.write_str(message)?;
    Ok("")
}

fn write_with_parameters(
    writer: &mut Writer<'_>,
    kind: u8,
    message: &str,
    parameters: &[String],
) -> Result<&'static str, ProtocolError> {
    writer.write_slice(&[MESSAGE_AND_PARAMETERS, kind]);
    writer.write_str(message)?;
    let count = u32::try_from(parameters.len())
        .map_err(|_| ProtocolError::CollectionTooLarge(parameters.len()))?;
    writer.write_var_u32(count);
    for parameter in parameters {
        writer.write_str(parameter)?;
    }
    writer.write_bool(false);
    Ok("")
}

fn write_authored<'a>(
    writer: &mut Writer<'_>,
    kind: u8,
    authored: &'a AuthoredText,
) -> Result<&'a str, ProtocolError> {
    writer.write_slice(&[AUTHOR_AND_MESSAGE, kind]);
    writer.write_str(&authored.name)?;
    writer.write_str(&authored.message)?;
    Ok(&authored.xuid)
}

pub(crate) fn read_text(reader: &mut Reader<'_>) -> Result<Text, ProtocolError> {
    reader.read_bool()?;
    let layout = reader.read_u8()?;
    let kind = reader.read_u8()?;
    let mut text = match (layout, kind) {
        (AUTHOR_AND_MESSAGE, TYPE_CHAT | TYPE_WHISPER | TYPE_ANNOUNCEMENT) => {
            let authored = AuthoredText {
                name: reader.read_str(MAX_TEXT_NAME_BYTES)?.to_owned(),
                xuid: String::new(),
                message: reader.read_str(MAX_TEXT_BYTES)?.to_owned(),
            };
            match kind {
                TYPE_CHAT => Text::Chat(authored),
                _ => Text::Whisper(authored),
            }
        }
        (MESSAGE_ONLY, TYPE_RAW | TYPE_TIP | TYPE_SYSTEM) => {
            Text::System(reader.read_str(MAX_TEXT_BYTES)?.to_owned())
        }
        _ => return Err(ProtocolError::UnexpectedTextType { layout, kind }),
    };
    let sender = reader.read_str(MAX_TEXT_XUID_BYTES)?;
    if let Text::Chat(authored) | Text::Whisper(authored) = &mut text {
        sender.clone_into(&mut authored.xuid);
    }
    reader.read_str(MAX_TEXT_PLATFORM_BYTES)?;
    if reader.read_bool()? {
        reader.read_str(MAX_TEXT_BYTES)?;
    }
    Ok(text)
}
