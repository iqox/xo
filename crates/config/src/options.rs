use std::collections::BTreeMap;

use serde::Deserialize;

use crate::server::GameplayConfig;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Options {
    pub(crate) server: ServerOptions,
    pub(crate) world: WorldOptions,
    pub(crate) worlds: Vec<OtherWorldOptions>,
    pub(crate) gameplay: GameplayConfig,
    pub(crate) view: ViewOptions,
    pub(crate) backups: BackupOptions,
    pub(crate) logs: LogOptions,
    pub(crate) panel: PanelOptions,
    pub(crate) packs: PackOptions,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct PackOptions {
    pub(crate) required: bool,
    pub(crate) order: Vec<String>,
    pub(crate) urls: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ServerOptions {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) port: i64,
    pub(crate) public_address: String,
    pub(crate) peer_ports: String,
    pub(crate) max_players: i64,
    pub(crate) xbox_auth: bool,
    pub(crate) lan: bool,
    pub(crate) max_connections_per_address: i64,
    pub(crate) max_copies: i64,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            name: "A xo server".to_owned(),
            description: concat!("https:/", "/github.com/iqox/xo").to_owned(),
            port: 19_132,
            public_address: String::new(),
            peer_ports: String::new(),
            max_players: 20,
            xbox_auth: true,
            lan: true,
            max_connections_per_address: 8,
            max_copies: 128,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct WorldOptions {
    pub(crate) file: String,
    pub(crate) game_mode: String,
    pub(crate) generator: Option<String>,
    pub(crate) seed: Option<i64>,
}

impl Default for WorldOptions {
    fn default() -> Self {
        Self {
            file: "world.redb".to_owned(),
            game_mode: "creative".to_owned(),
            generator: None,
            seed: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OtherWorldOptions {
    pub(crate) name: String,
    pub(crate) file: Option<String>,
    pub(crate) game_mode: Option<String>,
    pub(crate) generator: Option<String>,
    pub(crate) seed: Option<i64>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ViewOptions {
    pub(crate) max_chunk_radius: i64,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            max_chunk_radius: 8,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct BackupOptions {
    pub(crate) interval: i64,
    pub(crate) keep: i64,
}

impl Default for BackupOptions {
    fn default() -> Self {
        Self {
            interval: 360,
            keep: 10,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct PanelOptions {
    pub(crate) port: i64,
}

impl Default for PanelOptions {
    fn default() -> Self {
        Self { port: 19_190 }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LogOptions {
    pub(crate) keep: i64,
}

impl Default for LogOptions {
    fn default() -> Self {
        Self { keep: 14 }
    }
}
