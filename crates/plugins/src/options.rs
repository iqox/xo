use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};

use thiserror::Error;
use xo_contract::{OptionEntry, OptionValue, Reply};

pub const MAX_OPTIONS: usize = 128;
pub const MAX_OPTION_NAME_BYTES: usize = 64;
pub const MAX_OPTION_COMMENT_BYTES: usize = 512;
pub const MAX_OPTION_TEXT_BYTES: usize = 4_096;
pub const MAX_OPTIONS_FILE_BYTES: usize = 64 * 1_024;

#[derive(Debug, Error)]
pub enum OptionError {
    #[error("config/{plugin}.toml: {error}")]
    Syntax {
        plugin: String,
        error: toml::de::Error,
    },
    #[error("config/{plugin}.toml: unknown option `{option}`, expected one of: {expected}")]
    Unknown {
        plugin: String,
        option: String,
        expected: String,
    },
    #[error("config/{plugin}.toml: unknown option `{option}`, this plugin has no options")]
    NoOptions { plugin: String, option: String },
    #[error("config/{plugin}.toml: `{option}` must be {expected}")]
    WrongKind {
        plugin: String,
        option: String,
        expected: &'static str,
    },
    #[error("config/{plugin}.toml: `{option}` is {value}, but it must be {expected}")]
    OutOfRange {
        plugin: String,
        option: String,
        value: String,
        expected: &'static str,
    },
    #[error(
        "config/{plugin}.toml: `{option}` is {length} bytes, but it can be at most {MAX_OPTION_TEXT_BYTES} bytes"
    )]
    TextTooLong {
        plugin: String,
        option: String,
        length: usize,
    },
    #[error("config/{plugin}.toml: the options together are too large")]
    TooLarge { plugin: String },
}

pub(crate) fn validate_entries(entries: Vec<OptionEntry>) -> Result<Vec<OptionEntry>, String> {
    if entries.len() > MAX_OPTIONS {
        return Err(format!("more than {MAX_OPTIONS} options"));
    }
    let mut seen = BTreeSet::new();
    for entry in &entries {
        let is_valid_name = !entry.name.is_empty()
            && entry.name.len() <= MAX_OPTION_NAME_BYTES
            && entry
                .name
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'));
        if !is_valid_name {
            let shown: String = entry.name.chars().take(MAX_OPTION_NAME_BYTES).collect();
            return Err(format!(
                "`{}` is not a valid option name",
                shown.escape_debug()
            ));
        }
        if !seen.insert(entry.name.as_str()) {
            return Err(format!("option `{}` is declared twice", entry.name));
        }
        if entry.comment.len() > MAX_OPTION_COMMENT_BYTES || !is_valid_comment(&entry.comment) {
            return Err(format!("option `{}` has an invalid comment", entry.name));
        }
        match &entry.default {
            OptionValue::F32(value) if !value.is_finite() => {
                return Err(format!("option `{}` has a non-finite default", entry.name));
            }
            OptionValue::Text(text) if text.len() > MAX_OPTION_TEXT_BYTES => {
                return Err(format!(
                    "option `{}` default text is longer than {MAX_OPTION_TEXT_BYTES} bytes",
                    entry.name
                ));
            }
            _ => {}
        }
    }
    if !entries.is_empty() && format_toml(&entries).len() > MAX_OPTIONS_FILE_BYTES {
        return Err("the default options file is too large".to_owned());
    }
    Ok(entries)
}

fn is_valid_comment(comment: &str) -> bool {
    let bytes = comment.as_bytes();
    for (index, ch) in comment.char_indices() {
        if ch == '\r' {
            if bytes.get(index + 1) != Some(&b'\n') {
                return false;
            }
        } else if ch.is_control() && !matches!(ch, '\t' | '\n') {
            return false;
        }
    }
    true
}

pub(crate) fn format_toml(entries: &[OptionEntry]) -> String {
    let mut out = String::new();
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        for line in entry.comment.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            out.push_str("# ");
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(&entry.name);
        out.push_str(" = ");
        write_value(&mut out, &entry.default);
        out.push('\n');
    }
    out
}

fn write_value(out: &mut String, value: &OptionValue) {
    match value {
        OptionValue::Bool(v) => {
            let _ = write!(out, "{v}");
        }
        OptionValue::U8(v) => {
            let _ = write!(out, "{v}");
        }
        OptionValue::U16(v) => {
            let _ = write!(out, "{v}");
        }
        OptionValue::U32(v) => {
            let _ = write!(out, "{v}");
        }
        OptionValue::I32(v) => {
            let _ = write!(out, "{v}");
        }
        OptionValue::F32(v) => {
            let text = v.to_string();
            out.push_str(&text);
            if !text.contains(['.', 'e', 'E']) {
                out.push_str(".0");
            }
        }
        OptionValue::Text(text) => {
            out.push('"');
            for ch in text.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\u{0008}' => out.push_str("\\b"),
                    '\t' => out.push_str("\\t"),
                    '\n' => out.push_str("\\n"),
                    '\u{000C}' => out.push_str("\\f"),
                    '\r' => out.push_str("\\r"),
                    c if u32::from(c) < 0x20 || c == '\u{007F}' => {
                        let _ = write!(out, "\\u{:04X}", u32::from(c));
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
        }
    }
}

pub(crate) fn parse_options(
    plugin: &str,
    entries: &[OptionEntry],
    written: &str,
) -> Result<Vec<(String, OptionValue)>, OptionError> {
    if written.len() > MAX_OPTIONS_FILE_BYTES {
        return Err(OptionError::TooLarge {
            plugin: plugin.to_owned(),
        });
    }
    let mut table: toml::Table = toml::from_str(written).map_err(|error| OptionError::Syntax {
        plugin: plugin.to_owned(),
        error,
    })?;
    let mut values = Vec::with_capacity(entries.len());
    for entry in entries {
        let value = match table.remove(&entry.name) {
            Some(raw) => parse_value(plugin, entry, raw)?,
            None => entry.default.clone(),
        };
        values.push((entry.name.clone(), value));
    }
    if let Some((unknown, _)) = table.into_iter().next() {
        if entries.is_empty() {
            return Err(OptionError::NoOptions {
                plugin: plugin.to_owned(),
                option: unknown,
            });
        }
        let expected = entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(OptionError::Unknown {
            plugin: plugin.to_owned(),
            option: unknown,
            expected,
        });
    }
    if xo_contract::write(&Reply::Options(values.clone())).is_none() {
        return Err(OptionError::TooLarge {
            plugin: plugin.to_owned(),
        });
    }
    Ok(values)
}

fn parse_value(
    plugin: &str,
    entry: &OptionEntry,
    raw: toml::Value,
) -> Result<OptionValue, OptionError> {
    let wrong_kind = |expected: &'static str| OptionError::WrongKind {
        plugin: plugin.to_owned(),
        option: entry.name.clone(),
        expected,
    };
    let out_of_range = |value: String, expected: &'static str| OptionError::OutOfRange {
        plugin: plugin.to_owned(),
        option: entry.name.clone(),
        value,
        expected,
    };
    match &entry.default {
        OptionValue::Bool(_) => match raw {
            toml::Value::Boolean(value) => Ok(OptionValue::Bool(value)),
            _ => Err(wrong_kind("true or false")),
        },
        OptionValue::U8(_) => match raw {
            toml::Value::Integer(number) => u8::try_from(number)
                .map(OptionValue::U8)
                .map_err(|_| out_of_range(number.to_string(), "a whole number from 0 to 255")),
            _ => Err(wrong_kind("a whole number from 0 to 255")),
        },
        OptionValue::U16(_) => match raw {
            toml::Value::Integer(number) => u16::try_from(number)
                .map(OptionValue::U16)
                .map_err(|_| out_of_range(number.to_string(), "a whole number from 0 to 65535")),
            _ => Err(wrong_kind("a whole number from 0 to 65535")),
        },
        OptionValue::U32(_) => match raw {
            toml::Value::Integer(number) => {
                u32::try_from(number).map(OptionValue::U32).map_err(|_| {
                    out_of_range(number.to_string(), "a whole number from 0 to 4294967295")
                })
            }
            _ => Err(wrong_kind("a whole number from 0 to 4294967295")),
        },
        OptionValue::I32(_) => match raw {
            toml::Value::Integer(number) => {
                i32::try_from(number).map(OptionValue::I32).map_err(|_| {
                    out_of_range(
                        number.to_string(),
                        "a whole number from -2147483648 to 2147483647",
                    )
                })
            }
            _ => Err(wrong_kind("a whole number from -2147483648 to 2147483647")),
        },
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        OptionValue::F32(_) => {
            let number = match raw {
                toml::Value::Float(number) => number,
                toml::Value::Integer(number) => number as f64,
                _ => return Err(wrong_kind("a finite decimal number")),
            };
            let value = number as f32;
            if !value.is_finite() {
                return Err(out_of_range(number.to_string(), "a finite decimal number"));
            }
            Ok(OptionValue::F32(value))
        }
        OptionValue::Text(_) => match raw {
            toml::Value::String(text) => {
                if text.len() > MAX_OPTION_TEXT_BYTES {
                    return Err(OptionError::TextTooLong {
                        plugin: plugin.to_owned(),
                        option: entry.name.clone(),
                        length: text.len(),
                    });
                }
                Ok(OptionValue::Text(text))
            }
            _ => Err(wrong_kind("text")),
        },
    }
}

pub(crate) fn hash_fingerprint(code_fingerprint: u64, values: &[(&str, &OptionValue)]) -> u64 {
    let mut hasher = DefaultHasher::new();
    code_fingerprint.hash(&mut hasher);
    values.len().hash(&mut hasher);
    for (name, value) in values {
        name.hash(&mut hasher);
        match value {
            OptionValue::Bool(v) => {
                0_u8.hash(&mut hasher);
                v.hash(&mut hasher);
            }
            OptionValue::U8(v) => {
                1_u8.hash(&mut hasher);
                v.hash(&mut hasher);
            }
            OptionValue::U16(v) => {
                2_u8.hash(&mut hasher);
                v.hash(&mut hasher);
            }
            OptionValue::U32(v) => {
                3_u8.hash(&mut hasher);
                v.hash(&mut hasher);
            }
            OptionValue::I32(v) => {
                4_u8.hash(&mut hasher);
                v.hash(&mut hasher);
            }
            OptionValue::F32(v) => {
                5_u8.hash(&mut hasher);
                v.to_bits().hash(&mut hasher);
            }
            OptionValue::Text(v) => {
                6_u8.hash(&mut hasher);
                v.hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}
