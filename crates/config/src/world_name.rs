use std::fmt;
use std::ops::RangeInclusive;

use crate::error::ConfigError;

pub const WORLD_NAME_CHARACTERS: RangeInclusive<usize> = 1..=32;
const MAIN: &str = "main";
const COPY_MARK: char = '#';
const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
const NUMBERED_DEVICES: [&str; 2] = ["com", "lpt"];

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct WorldName(String);

impl WorldName {
    #[must_use]
    pub fn main() -> Self {
        Self(MAIN.to_owned())
    }

    pub fn parse(name: &str) -> Result<Self, ConfigError> {
        let is_plain = |sign: char| matches!(sign, 'a'..='z' | '0'..='9' | '-' | '_');
        if !WORLD_NAME_CHARACTERS.contains(&name.len())
            || !name.chars().all(is_plain)
            || is_device(name)
        {
            return Err(ConfigError::InvalidWorldName(name.to_owned()));
        }
        Ok(Self(name.to_owned()))
    }

    #[must_use]
    pub fn copy(&self, number: u64) -> Self {
        Self(format!("{self}{COPY_MARK}{number}"))
    }

    #[must_use]
    pub fn template(&self) -> Option<Self> {
        let (template, _) = self.0.split_once(COPY_MARK)?;
        Some(Self(template.to_owned()))
    }

    #[must_use]
    pub fn is_copy(&self) -> bool {
        self.0.contains(COPY_MARK)
    }

    #[must_use]
    pub fn is_main(&self) -> bool {
        self.0 == MAIN
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorldName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn is_device(name: &str) -> bool {
    let mut numbered = NUMBERED_DEVICES.iter();
    DEVICES.contains(&name)
        || numbered.any(|device| {
            let number = name.strip_prefix(device);
            number.is_some_and(|number| number.len() == 1)
        })
}
