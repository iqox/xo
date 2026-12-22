use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use serde::Deserialize;

use crate::error::ConfigError;
use crate::server::text;

pub const PLAYER_NAME_CHARACTERS: RangeInclusive<usize> = 1..=64;
pub const BAN_REASON_CHARACTERS: RangeInclusive<usize> = 0..=256;
pub const MAX_LISTED_PLAYERS: usize = 10_000;

const HEADER: &str = "\
# Players with special access. The server writes this file, so stop it before editing.
# To add an operator, type `op \"Player Name\"` in the window of the server.
# A player without `xuid` is known only by name until it joins for the first time.
";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AccessList {
    pub operators: BTreeMap<String, String>,
    pub banned: Vec<BannedPlayer>,
    pub allowed: Vec<ListedPlayer>,
    pub is_allowlist_enabled: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListedPlayer {
    pub xuid: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BannedPlayer {
    pub player: ListedPlayer,
    pub reason: String,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct StoredAccess {
    allowlist_enabled: bool,
    operators: Vec<StoredOperator>,
    banned: Vec<StoredBan>,
    allowed: Vec<StoredAllowed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredOperator {
    xuid: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBan {
    xuid: Option<String>,
    name: String,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredAllowed {
    xuid: Option<String>,
    name: String,
}

impl AccessList {
    pub fn parse(source: &str) -> Result<Self, ConfigError> {
        let stored: StoredAccess = toml::from_str(source)?;
        let mut operators = BTreeMap::new();
        let mut known = Known::new("operators", "operators.name");
        for StoredOperator { xuid, name } in stored.operators {
            let player = known.player(Some(xuid), name)?;
            operators.extend(player.xuid.map(|xuid| (xuid, player.name)));
        }
        let mut known = Known::new("banned", "banned.name");
        let banned = stored.banned.into_iter().map(|ban| {
            Ok(BannedPlayer {
                player: known.player(ban.xuid, ban.name)?,
                reason: text("banned.reason", ban.reason, &BAN_REASON_CHARACTERS)?,
            })
        });
        let banned = banned.collect::<Result<Vec<_>, ConfigError>>()?;
        let mut known = Known::new("allowed", "allowed.name");
        let allowed = stored
            .allowed
            .into_iter()
            .map(|allowed| known.player(allowed.xuid, allowed.name));
        Ok(Self {
            operators,
            banned,
            allowed: allowed.collect::<Result<_, _>>()?,
            is_allowlist_enabled: stored.allowlist_enabled,
        })
    }

    #[must_use]
    pub fn to_toml(&self) -> String {
        let mut source = format!(
            "{HEADER}\nallowlist_enabled = {}\n",
            self.is_allowlist_enabled
        );
        for (xuid, name) in &self.operators {
            source.push_str("\n[[operators]]\n");
            write_value(&mut source, "xuid", xuid);
            write_value(&mut source, "name", name);
        }
        for BannedPlayer { player, reason } in &self.banned {
            source.push_str("\n[[banned]]\n");
            write_player(&mut source, player);
            write_value(&mut source, "reason", reason);
        }
        for player in &self.allowed {
            source.push_str("\n[[allowed]]\n");
            write_player(&mut source, player);
        }
        source
    }
}

struct Known {
    list: &'static str,
    name_option: &'static str,
    players: BTreeSet<String>,
}

impl Known {
    fn new(list: &'static str, name_option: &'static str) -> Self {
        Self {
            list,
            name_option,
            players: BTreeSet::new(),
        }
    }

    fn player(&mut self, xuid: Option<String>, name: String) -> Result<ListedPlayer, ConfigError> {
        if let Some(xuid) = &xuid {
            let is_number = xuid.bytes().all(|byte| byte.is_ascii_digit());
            if !is_number || xuid.parse::<u64>().is_err() {
                return Err(ConfigError::InvalidXuid(xuid.clone()));
            }
        }
        let name = text(self.name_option, name, &PLAYER_NAME_CHARACTERS)?;
        if self.players.len() >= MAX_LISTED_PLAYERS {
            return Err(ConfigError::TooManyPlayers(self.list));
        }
        let key = match &xuid {
            Some(xuid) => format!("XUID {xuid}"),
            None => format!("name {}", name.to_ascii_lowercase()),
        };
        if self.players.contains(&key) {
            return Err(ConfigError::RepeatedPlayer {
                list: self.list,
                player: key,
            });
        }
        self.players.insert(key);
        Ok(ListedPlayer { xuid, name })
    }
}

fn write_player(source: &mut String, player: &ListedPlayer) {
    if let Some(xuid) = &player.xuid {
        write_value(source, "xuid", xuid);
    }
    write_value(source, "name", &player.name);
}

fn write_value(source: &mut String, key: &str, value: &str) {
    source.push_str(key);
    source.push_str(" = \"");
    for letter in value.chars() {
        if matches!(letter, '\\' | '"') {
            source.push('\\');
        }
        source.push(letter);
    }
    source.push_str("\"\n");
}
