use std::ops::Range;

use thiserror::Error;

use crate::command::{Parameter, ParameterKind};

const CONTEXT_CHARACTERS: usize = 10;
const BLOCK_CENTRE: f32 = 0.5;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    Caller,
    Everyone,
    Named(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coordinate {
    pub value: f32,
    pub is_relative: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Argument {
    Integer(i32),
    Decimal(f32),
    Player(Target),
    Position([Coordinate; 3]),
    Item(String),
    Choice(&'static str),
    Word(String),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub command: &'static str,
    pub arguments: Vec<Argument>,
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum CommandError {
    #[error("Unknown command: {0}")]
    Unknown(String),
    #[error("Unexpected {found:?} at \"{before}>>{found}<<{after}\"")]
    Unexpected {
        before: String,
        found: String,
        after: String,
    },
    #[error("The number {value} is too small, it must be at least {min}")]
    TooSmall { value: i64, min: i32 },
    #[error("The number {value} is too big, it must be at most {max}")]
    TooBig { value: i64, max: i32 },
}

struct Failure {
    position: usize,
    error: CommandError,
}

pub(crate) fn split_name(line: &str) -> (&str, usize) {
    let word = next_word(line, 0);
    let text = &line[word.clone()];
    (text.strip_prefix('/').unwrap_or(text), word.end)
}

pub(crate) fn parse_arguments(
    line: &str,
    start: usize,
    overloads: &[Vec<Parameter>],
) -> Result<Vec<Argument>, CommandError> {
    let mut furthest: Option<Failure> = None;
    for overload in overloads {
        match parse_overload(line, start, overload) {
            Ok(arguments) => return Ok(arguments),
            Err(failure) => {
                let is_further = furthest
                    .as_ref()
                    .is_none_or(|known| failure.position > known.position);
                if is_further {
                    furthest = Some(failure);
                }
            }
        }
    }
    Err(furthest.map_or_else(
        || unexpected(line, next_word(line, start)).error,
        |failure| failure.error,
    ))
}

fn parse_overload(
    line: &str,
    mut position: usize,
    overload: &[Parameter],
) -> Result<Vec<Argument>, Failure> {
    let mut arguments = Vec::with_capacity(overload.len());
    for parameter in overload {
        let is_missing = next_word(line, position).is_empty();
        if is_missing && parameter.is_optional {
            return Ok(arguments);
        }
        arguments.push(parse_argument(line, &mut position, &parameter.kind)?);
    }
    let rest = next_word(line, position);
    if rest.is_empty() {
        Ok(arguments)
    } else {
        Err(unexpected(line, rest))
    }
}

fn parse_argument(
    line: &str,
    position: &mut usize,
    kind: &ParameterKind,
) -> Result<Argument, Failure> {
    let word = next_word(line, *position);
    if word.is_empty() {
        return Err(unexpected(line, word));
    }
    let text = &line[word.clone()];
    *position = word.end;
    let argument = match kind {
        ParameterKind::Integer(range) => {
            let value: i64 = text.parse().map_err(|_| unexpected(line, word.clone()))?;
            let error = if value < i64::from(*range.start()) {
                CommandError::TooSmall {
                    value,
                    min: *range.start(),
                }
            } else if value > i64::from(*range.end()) {
                CommandError::TooBig {
                    value,
                    max: *range.end(),
                }
            } else {
                let value = i32::try_from(value).map_err(|_| unexpected(line, word))?;
                return Ok(Argument::Integer(value));
            };
            return Err(Failure {
                position: word.start,
                error,
            });
        }
        ParameterKind::Decimal => {
            Argument::Decimal(decimal(text).ok_or_else(|| unexpected(line, word))?)
        }
        ParameterKind::Player => match text {
            "@s" => Argument::Player(Target::Caller),
            "@a" => Argument::Player(Target::Everyone),
            _ if text.starts_with('@') => return Err(unexpected(line, word)),
            _ => Argument::Player(Target::Named(unquoted(line, word)?)),
        },
        ParameterKind::Position => {
            let x = coordinate(line, word, BLOCK_CENTRE)?;
            let mut next = |centre| {
                let word = next_word(line, *position);
                *position = word.end;
                coordinate(line, word, centre)
            };
            Argument::Position([x, next(0.0)?, next(BLOCK_CENTRE)?])
        }
        ParameterKind::Choice { values, .. } => values
            .iter()
            .find(|value| value.eq_ignore_ascii_case(text))
            .map(|value| Argument::Choice(value))
            .ok_or_else(|| unexpected(line, word))?,
        ParameterKind::Item => Argument::Item(unquoted(line, word)?),
        ParameterKind::Word => Argument::Word(unquoted(line, word)?),
        ParameterKind::Text => {
            *position = line.len();
            Argument::Text(line[word.start..].trim_end().to_owned())
        }
    };
    Ok(argument)
}

fn coordinate(line: &str, word: Range<usize>, centre: f32) -> Result<Coordinate, Failure> {
    let text = &line[word.clone()];
    let (number, is_relative) = match text.strip_prefix('~') {
        Some(number) => (number, true),
        None => (text, false),
    };
    if number.is_empty() && is_relative {
        return Ok(Coordinate {
            value: 0.0,
            is_relative,
        });
    }
    let value = decimal(number).ok_or_else(|| unexpected(line, word))?;
    let is_whole = !is_relative && !number.contains('.');
    Ok(Coordinate {
        value: if is_whole { value + centre } else { value },
        is_relative,
    })
}

fn decimal(text: &str) -> Option<f32> {
    let is_plain = text
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+'));
    let value: Option<f32> = text.parse().ok();
    value.filter(|value| is_plain && value.is_finite())
}

fn next_word(line: &str, position: usize) -> Range<usize> {
    let rest = &line[position..];
    let start = position + (rest.len() - rest.trim_start().len());
    let mut is_quoted = false;
    let mut is_escaped = false;
    for (offset, letter) in line[start..].char_indices() {
        match letter {
            _ if is_escaped => is_escaped = false,
            '\\' if is_quoted => is_escaped = true,
            '"' if is_quoted => return start..start + offset + 1,
            '"' if offset == 0 => is_quoted = true,
            _ if letter.is_whitespace() && !is_quoted => return start..start + offset,
            _ => {}
        }
    }
    start..line.len()
}

fn unquoted(line: &str, word: Range<usize>) -> Result<String, Failure> {
    let text = &line[word.clone()];
    let Some(quoted) = text.strip_prefix('"') else {
        return Ok(text.to_owned());
    };
    let mut content = String::with_capacity(quoted.len());
    let mut letters = quoted.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if !content.is_empty() => return Ok(content),
            '\\' => content.extend(letters.next()),
            '"' => break,
            _ => content.push(letter),
        }
    }
    Err(unexpected(line, word))
}

fn unexpected(line: &str, word: Range<usize>) -> Failure {
    let before = &line[..word.start];
    let skipped = before.chars().count().saturating_sub(CONTEXT_CHARACTERS);
    Failure {
        position: word.start,
        error: CommandError::Unexpected {
            before: before.chars().skip(skipped).collect(),
            found: line[word.clone()].to_owned(),
            after: line[word.end..].chars().take(CONTEXT_CHARACTERS).collect(),
        },
    }
}
