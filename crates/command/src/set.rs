use std::collections::BTreeMap;
use std::sync::Arc;

use thiserror::Error;
use xo_protocol::{AvailableCommand, CommandParameter, CommandParameterType};

use crate::command::{Access, Command, Parameter, ParameterKind};
use crate::parse::{Call, CommandError, parse_arguments, split_name};

const ITEM_VALUES: &str = "Item";

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum CommandSetError {
    #[error("the command name {0:?} is empty or has characters other than a-z, 0-9, -, and ?")]
    InvalidName(&'static str),
    #[error("the command name {0:?} is used twice")]
    RepeatedName(&'static str),
    #[error("two parameters called {0:?} have different values")]
    RepeatedChoice(&'static str),
    #[error("the command {0:?} has no way to call it")]
    NoOverloads(&'static str),
    #[error("the parameter {parameter:?} of {command:?} cannot be followed by another one")]
    MisplacedParameter {
        command: &'static str,
        parameter: &'static str,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CommandSet {
    commands: Vec<Command>,
}

impl CommandSet {
    pub fn new(commands: Vec<Command>) -> Result<Self, CommandSetError> {
        let mut names = Vec::new();
        let mut choices = BTreeMap::new();
        for command in &commands {
            for name in command.names() {
                let is_valid = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'?');
                if name.is_empty() || !name.bytes().all(is_valid) {
                    return Err(CommandSetError::InvalidName(name));
                }
                if names.contains(&name) {
                    return Err(CommandSetError::RepeatedName(name));
                }
                names.push(name);
            }
            if command.overloads.is_empty() {
                return Err(CommandSetError::NoOverloads(command.name));
            }
            for overload in &command.overloads {
                for parameter in overload {
                    if let ParameterKind::Choice { name, values } = parameter.kind
                        && *choices.entry(name).or_insert(values) != values
                    {
                        return Err(CommandSetError::RepeatedChoice(name));
                    }
                }
                for (parameter, next) in overload.iter().zip(overload.iter().skip(1)) {
                    let takes_the_rest = parameter.kind == ParameterKind::Text;
                    if takes_the_rest || (parameter.is_optional && !next.is_optional) {
                        return Err(CommandSetError::MisplacedParameter {
                            command: command.name,
                            parameter: parameter.name,
                        });
                    }
                }
            }
        }
        Ok(Self { commands })
    }

    pub fn with(&self, more: Vec<Command>) -> Result<Self, CommandSetError> {
        Self::new(self.commands.iter().cloned().chain(more).collect())
    }

    pub fn commands(&self, access: Access) -> impl Iterator<Item = &Command> {
        self.commands
            .iter()
            .filter(move |command| command.access <= access)
    }

    pub fn parse(&self, line: &str, access: Access) -> Result<Call, CommandError> {
        let (name, start) = split_name(line);
        let command = self
            .commands(access)
            .find(|command| command.is_called(name))
            .ok_or_else(|| CommandError::Unknown(name.to_owned()))?;
        let arguments = parse_arguments(line, start, &command.overloads)?;
        Ok(Call {
            command: command.name,
            arguments,
        })
    }

    #[must_use]
    pub fn available(&self, access: Access, items: &Arc<[String]>) -> Vec<AvailableCommand> {
        let describe = |parameter: &Parameter| CommandParameter {
            name: parameter.name.to_owned(),
            kind: match &parameter.kind {
                ParameterKind::Integer(_) => CommandParameterType::Integer,
                ParameterKind::Decimal => CommandParameterType::Decimal,
                ParameterKind::Player => CommandParameterType::Target,
                ParameterKind::Position => CommandParameterType::Position,
                ParameterKind::Item => CommandParameterType::Suggested {
                    name: ITEM_VALUES.to_owned(),
                    values: Arc::clone(items),
                },
                ParameterKind::Choice { name, values } => CommandParameterType::OneOf {
                    name: (*name).to_owned(),
                    values: values.iter().map(|value| (*value).to_owned()).collect(),
                },
                ParameterKind::Word => CommandParameterType::Word,
                ParameterKind::Text => CommandParameterType::Text,
            },
            is_optional: parameter.is_optional,
        };
        self.commands(access)
            .map(|command| AvailableCommand {
                name: command.name.to_owned(),
                aliases: command
                    .aliases
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect(),
                description: command.description.to_owned(),
                overloads: command
                    .overloads
                    .iter()
                    .map(|overload| overload.iter().map(describe).collect())
                    .collect(),
            })
            .collect()
    }
}
