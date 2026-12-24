use std::sync::Arc;

use xo_binary::{Reader, Writer};

use crate::error::ProtocolError;

pub const MAX_COMMAND_BYTES: usize = 4_000;
pub const MAX_COMMAND_ORIGIN_BYTES: usize = 32;
pub const MAX_COMMAND_REQUEST_ID_BYTES: usize = 64;
pub const MAX_COMMAND_VERSION_BYTES: usize = 256;

const PARAMETER_VALID: u32 = 0x10_0000;
const PARAMETER_ENUM: u32 = 0x20_0000;
const PARAMETER_SOFT_ENUM: u32 = 0x400_0000;
const NO_ALIASES: u32 = u32::MAX;
const ANYONE: &str = "any";
const EVERY_OUTPUT: &str = "alloutput";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandOrigin {
    pub kind: String,
    pub uuid: [u8; 16],
    pub request_id: String,
    pub player_id: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandRequest {
    pub line: String,
    pub origin: CommandOrigin,
    pub is_internal: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandMessage {
    pub is_success: bool,
    pub text: String,
    pub parameters: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandOutput {
    pub origin: CommandOrigin,
    pub messages: Vec<CommandMessage>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommandParameterType {
    Integer,
    Decimal,
    Target,
    Word,
    Position,
    Text,
    OneOf { name: String, values: Vec<String> },
    Suggested { name: String, values: Arc<[String]> },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandParameter {
    pub name: String,
    pub kind: CommandParameterType,
    pub is_optional: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AvailableCommand {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub overloads: Vec<Vec<CommandParameter>>,
}

#[derive(Default)]
struct CommandEnums<'a> {
    values: Vec<&'a str>,
    fixed: Vec<(String, Vec<u32>)>,
    suggested: Vec<(&'a str, &'a [String])>,
}

impl<'a> CommandEnums<'a> {
    fn fixed(
        &mut self,
        name: &str,
        values: impl Iterator<Item = &'a String>,
    ) -> Result<u32, ProtocolError> {
        if let Some(index) = self.fixed.iter().position(|(known, _)| known == name) {
            return count(index);
        }
        let mut indices = Vec::new();
        for value in values {
            let known = self.values.iter().position(|known| known == value);
            let index = known.unwrap_or(self.values.len());
            if known.is_none() {
                self.values.push(value);
            }
            indices.push(count(index)?);
        }
        self.fixed.push((name.to_owned(), indices));
        count(self.fixed.len() - 1)
    }

    fn suggested(&mut self, name: &'a str, values: &'a [String]) -> Result<u32, ProtocolError> {
        let known = self.suggested.iter().position(|(known, _)| *known == name);
        if known.is_none() {
            self.suggested.push((name, values));
        }
        count(known.unwrap_or(self.suggested.len() - 1))
    }

    fn symbol(&mut self, kind: &'a CommandParameterType) -> Result<u32, ProtocolError> {
        let symbol = match kind {
            CommandParameterType::Integer => 1,
            CommandParameterType::Decimal => 3,
            CommandParameterType::Target => 8,
            CommandParameterType::Word => 56,
            CommandParameterType::Position => 65,
            CommandParameterType::Text => 70,
            CommandParameterType::OneOf { name, values } => {
                PARAMETER_ENUM | self.fixed(name, values.iter())?
            }
            CommandParameterType::Suggested { name, values } => {
                PARAMETER_SOFT_ENUM | self.suggested(name, values)?
            }
        };
        Ok(PARAMETER_VALID | symbol)
    }
}

pub(crate) fn write_available_commands(
    writer: &mut Writer<'_>,
    commands: &[AvailableCommand],
) -> Result<(), ProtocolError> {
    let mut enums = CommandEnums::default();
    let mut symbols = Vec::new();
    let mut aliases = Vec::with_capacity(commands.len());
    for command in commands {
        aliases.push(if command.aliases.is_empty() {
            NO_ALIASES
        } else {
            let names = command.aliases.iter().chain([&command.name]);
            enums.fixed(&format!("{}Aliases", command.name), names)?
        });
        for parameter in command.overloads.iter().flatten() {
            symbols.push(enums.symbol(&parameter.kind)?);
        }
    }
    writer.write_var_u32(count(enums.values.len())?);
    for value in &enums.values {
        writer.write_str(value)?;
    }
    writer.write_slice(&[0, 0]);
    writer.write_var_u32(count(enums.fixed.len())?);
    for (name, values) in &enums.fixed {
        writer.write_str(name)?;
        writer.write_var_u32(count(values.len())?);
        for value in values {
            writer.write_u32_le(*value);
        }
    }
    writer.write_u8(0);
    writer.write_var_u32(count(commands.len())?);
    let mut symbols = symbols.into_iter();
    for (command, aliases) in commands.iter().zip(aliases) {
        writer.write_str(&command.name)?;
        writer.write_str(&command.description)?;
        writer.write_u16_le(0);
        writer.write_str(ANYONE)?;
        writer.write_u32_le(aliases);
        writer.write_u8(0);
        writer.write_var_u32(count(command.overloads.len())?);
        for overload in &command.overloads {
            writer.write_bool(false);
            writer.write_var_u32(count(overload.len())?);
            for (parameter, symbol) in overload.iter().zip(symbols.by_ref()) {
                writer.write_str(&parameter.name)?;
                writer.write_u32_le(symbol);
                writer.write_bool(parameter.is_optional);
                writer.write_u8(0);
            }
        }
    }
    writer.write_var_u32(count(enums.suggested.len())?);
    for (name, values) in &enums.suggested {
        writer.write_str(name)?;
        writer.write_var_u32(count(values.len())?);
        for value in *values {
            writer.write_str(value)?;
        }
    }
    writer.write_u8(0);
    Ok(())
}

pub(crate) fn read_command_request(
    reader: &mut Reader<'_>,
) -> Result<CommandRequest, ProtocolError> {
    let line = reader.read_str(MAX_COMMAND_BYTES)?.to_owned();
    let origin = CommandOrigin {
        kind: reader.read_str(MAX_COMMAND_ORIGIN_BYTES)?.to_owned(),
        uuid: reader.read_uuid()?,
        request_id: reader.read_str(MAX_COMMAND_REQUEST_ID_BYTES)?.to_owned(),
        player_id: reader.read_i64_le()?,
    };
    let is_internal = reader.read_bool()?;
    reader.read_str(MAX_COMMAND_VERSION_BYTES)?;
    Ok(CommandRequest {
        line,
        origin,
        is_internal,
    })
}

pub(crate) fn write_command_output(
    writer: &mut Writer<'_>,
    output: &CommandOutput,
) -> Result<(), ProtocolError> {
    writer.write_str(&output.origin.kind)?;
    writer.write_uuid(output.origin.uuid);
    writer.write_str(&output.origin.request_id)?;
    writer.write_i64_le(output.origin.player_id);
    writer.write_str(EVERY_OUTPUT)?;
    let successes = output.messages.iter().filter(|message| message.is_success);
    writer.write_u32_le(count(successes.count())?);
    writer.write_var_u32(count(output.messages.len())?);
    for message in &output.messages {
        writer.write_str(&message.text)?;
        writer.write_bool(message.is_success);
        writer.write_var_u32(count(message.parameters.len())?);
        for parameter in &message.parameters {
            writer.write_str(parameter)?;
        }
        writer.write_bool(false);
    }
    writer.write_bool(false);
    Ok(())
}

fn count(len: usize) -> Result<u32, ProtocolError> {
    u32::try_from(len).map_err(|_| ProtocolError::CollectionTooLarge(len))
}
