use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Deserialize;

use crate::error::ConfigError;
use crate::server::{NAME_CHARACTERS, text};

const HEADER: &str = "\
# Players with special access. The server writes this file, so stop it before editing.
# To add an operator, type `op \"Player Name\"` in the window of the server.
";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AccessList {
    pub operators: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct StoredAccess {
    operators: Vec<StoredPlayer>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPlayer {
    xuid: String,
    name: String,
}

impl AccessList {
    pub fn parse(source: &str) -> Result<Self, ConfigError> {
        let stored: StoredAccess = toml::from_str(source)?;
        let mut operators = BTreeMap::new();
        for StoredPlayer { xuid, name } in stored.operators {
            let is_number = xuid.bytes().all(|byte| byte.is_ascii_digit());
            if !is_number || xuid.starts_with('0') || xuid.parse::<u64>().is_err() {
                return Err(ConfigError::InvalidXuid(xuid));
            }
            let name = text("operators.name", name, &NAME_CHARACTERS)?;
            if operators.contains_key(&xuid) {
                return Err(ConfigError::RepeatedOperator(xuid));
            }
            operators.insert(xuid, name);
        }
        Ok(Self { operators })
    }

    #[must_use]
    pub fn to_toml(&self) -> String {
        let mut source = HEADER.to_owned();
        for (xuid, name) in &self.operators {
            let name = name.replace('\\', "\\\\").replace('"', "\\\"");
            let _ = write!(
                source,
                "\n[[operators]]\nxuid = \"{xuid}\"\nname = \"{name}\"\n"
            );
        }
        source
    }
}
