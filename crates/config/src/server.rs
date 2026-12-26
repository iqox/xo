use std::collections::BTreeMap;
use std::net::IpAddr;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use xo_protocol::GameMode;

use crate::error::ConfigError;
use crate::options::{Options, OtherWorldOptions};
use crate::world_name::WorldName;

pub const DEFAULT_FILE: &str = include_str!("../default.toml");
pub const NAME_CHARACTERS: RangeInclusive<usize> = 1..=64;
pub const DESCRIPTION_CHARACTERS: RangeInclusive<usize> = 0..=64;
pub const GENERATOR_CHARACTERS: RangeInclusive<usize> = 1..=32;
pub const PORTS: RangeInclusive<u16> = 1..=u16::MAX;
pub const MAX_PEER_PORTS: usize = 1_024;
pub const PLAYERS: RangeInclusive<u16> = 1..=256;
pub const CONNECTIONS_PER_ADDRESS: RangeInclusive<u16> = 1..=256;
pub const MAX_COPIES: u16 = 512;
pub const COPIES: RangeInclusive<u16> = 0..=MAX_COPIES;
pub const BACKUP_MINUTES: RangeInclusive<u16> = 0..=10_080;
pub const BACKUPS_KEPT: RangeInclusive<u16> = 1..=1_000;
pub const LOGS_KEPT: RangeInclusive<u16> = 0..=1_000;
pub const CHUNK_RADIUS: RangeInclusive<u16> = 4..=12;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LandConfig {
    pub generator: Option<String>,
    pub seed: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorldConfig {
    pub name: WorldName,
    pub file: Option<PathBuf>,
    pub game_mode: GameMode,
    pub land: LandConfig,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PacksConfig {
    pub is_required: bool,
    pub order: Vec<String>,
    pub addresses: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct GameplayConfig {
    pub combat: bool,
    pub projectiles: bool,
    pub hunger: bool,
    pub hazards: bool,
    pub meals: bool,
    pub experience: bool,
    pub crafting: bool,
    pub furnaces: bool,
    pub enchanting: bool,
    pub anvils: bool,
    pub liquids: bool,
    pub gravity: bool,
    pub plants: bool,
    pub beds: bool,
    pub frames: bool,
    pub paintings: bool,
}

impl Default for GameplayConfig {
    fn default() -> Self {
        Self {
            combat: true,
            projectiles: true,
            hunger: true,
            hazards: true,
            meals: true,
            experience: true,
            crafting: true,
            furnaces: true,
            enchanting: true,
            anvils: true,
            liquids: true,
            gravity: true,
            plants: true,
            beds: true,
            frames: true,
            paintings: true,
        }
    }
}

pub const WORLDS_FOLDER: &str = "worlds";
pub const WORLD_EXTENSION: &str = "redb";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    pub description: String,
    pub port: u16,
    pub listen_address: Option<IpAddr>,
    pub public_address: Option<IpAddr>,
    pub peer_ports: Option<RangeInclusive<u16>>,
    pub max_players: u16,
    pub require_xbox_auth: bool,
    pub lan: bool,
    pub max_connections_per_address: u16,
    pub max_copies: u16,
    pub world_file: PathBuf,
    pub game_mode: GameMode,
    pub land: LandConfig,
    pub worlds: Vec<WorldConfig>,
    pub gameplay: GameplayConfig,
    pub max_chunk_radius: u16,
    pub backup_minutes: u16,
    pub backups_kept: u16,
    pub logs_kept: u16,
    pub packs: PacksConfig,
}

impl ServerConfig {
    #[must_use]
    pub fn file_of(&self, name: &WorldName) -> PathBuf {
        if name.is_main() {
            return self.world_file.clone();
        }
        let configured = self.worlds.iter().find(|world| world.name == *name);
        let file = configured.and_then(|world| world.file.clone());
        file.unwrap_or_else(|| Path::new(WORLDS_FOLDER).join(format!("{name}.{WORLD_EXTENSION}")))
    }

    #[must_use]
    pub fn reload(&self, written: Self) -> (Self, bool) {
        let current = self.clone();
        let reloaded = Self {
            name: written.name.clone(),
            description: written.description.clone(),
            max_players: written.max_players,
            backup_minutes: written.backup_minutes,
            backups_kept: written.backups_kept,
            logs_kept: written.logs_kept,
            ..current
        };
        let needs_restart = reloaded != written;
        (reloaded, needs_restart)
    }

    pub fn parse(source: &str) -> Result<Self, ConfigError> {
        let Options {
            server,
            world,
            worlds,
            gameplay,
            view,
            backups,
            logs,
            packs,
        } = toml::from_str(source)?;
        if world.file.is_empty() {
            return Err(ConfigError::NoWorldFile);
        }
        let main_mode = game_mode(world.game_mode)?;
        let port = number("server.port", server.port, &PORTS)?;
        Ok(Self {
            name: text("server.name", server.name, &NAME_CHARACTERS)?,
            description: text(
                "server.description",
                server.description,
                &DESCRIPTION_CHARACTERS,
            )?,
            port,
            listen_address: listen_address(server.listen_address)?,
            public_address: public_address(server.public_address)?,
            peer_ports: peer_ports(server.peer_ports, port)?,
            max_players: number("server.max_players", server.max_players, &PLAYERS)?,
            require_xbox_auth: server.xbox_auth,
            lan: server.lan,
            max_connections_per_address: number(
                "server.max_connections_per_address",
                server.max_connections_per_address,
                &CONNECTIONS_PER_ADDRESS,
            )?,
            max_copies: number("server.max_copies", server.max_copies, &COPIES)?,
            world_file: world.file.into(),
            game_mode: main_mode,
            land: land(world.generator, world.seed)?,
            worlds: other_worlds(worlds, main_mode)?,
            gameplay,
            max_chunk_radius: number(
                "view.max_chunk_radius",
                view.max_chunk_radius,
                &CHUNK_RADIUS,
            )?,
            backup_minutes: number("backups.interval", backups.interval, &BACKUP_MINUTES)?,
            backups_kept: number("backups.keep", backups.keep, &BACKUPS_KEPT)?,
            logs_kept: number("logs.keep", logs.keep, &LOGS_KEPT)?,
            packs: PacksConfig {
                is_required: packs.required,
                order: packs.order,
                addresses: packs.urls,
            },
        })
    }
}

fn other_worlds(
    options: Vec<OtherWorldOptions>,
    main_mode: GameMode,
) -> Result<Vec<WorldConfig>, ConfigError> {
    let mut worlds: Vec<WorldConfig> = Vec::new();
    for world in options {
        let name = WorldName::parse(&world.name)?;
        if name.is_main() {
            return Err(ConfigError::MainWorldName);
        }
        if worlds.iter().any(|known| known.name == name) {
            return Err(ConfigError::RepeatedWorld(world.name));
        }
        if world.file.as_ref().is_some_and(String::is_empty) {
            return Err(ConfigError::NoWorldFile);
        }
        worlds.push(WorldConfig {
            name,
            file: world.file.map(PathBuf::from),
            game_mode: world.game_mode.map_or(Ok(main_mode), game_mode)?,
            land: land(world.generator, world.seed)?,
        });
    }
    Ok(worlds)
}

fn land(generator: Option<String>, seed: Option<i64>) -> Result<LandConfig, ConfigError> {
    let generator = generator.map(|name| text("world.generator", name, &GENERATOR_CHARACTERS));
    Ok(LandConfig {
        generator: generator.transpose()?,
        seed,
    })
}

fn number(
    option: &'static str,
    value: i64,
    allowed: &RangeInclusive<u16>,
) -> Result<u16, ConfigError> {
    u16::try_from(value)
        .ok()
        .filter(|value| allowed.contains(value))
        .ok_or_else(|| ConfigError::OutOfRange {
            option,
            value,
            min: i64::from(*allowed.start()),
            max: i64::from(*allowed.end()),
        })
}

pub(crate) fn text(
    option: &'static str,
    value: String,
    allowed: &RangeInclusive<usize>,
) -> Result<String, ConfigError> {
    let length = value.chars().count();
    if !allowed.contains(&length) {
        return Err(ConfigError::WrongLength {
            option,
            length,
            min: *allowed.start(),
            max: *allowed.end(),
        });
    }
    if value.chars().any(char::is_control) {
        return Err(ConfigError::ControlCharacter(option));
    }
    Ok(value)
}

fn listen_address(value: String) -> Result<Option<IpAddr>, ConfigError> {
    if value.is_empty() {
        return Ok(None);
    }
    match value.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(ip) if !is_unusable_address(ip) => Ok(Some(ip)),
        _ => Err(ConfigError::InvalidListenAddress(value)),
    }
}

fn public_address(value: String) -> Result<Option<IpAddr>, ConfigError> {
    if value.is_empty() {
        return Ok(None);
    }
    match value.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(ip) if !is_unusable_address(ip) => Ok(Some(ip)),
        _ => Err(ConfigError::InvalidPublicAddress(value)),
    }
}

fn is_unusable_address(ip: IpAddr) -> bool {
    ip.is_unspecified() || ip.is_multicast() || matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
}

fn peer_ports(value: String, server_port: u16) -> Result<Option<RangeInclusive<u16>>, ConfigError> {
    if value.is_empty() {
        return Ok(None);
    }
    let Some((start_text, end_text)) = value.split_once('-') else {
        return Err(ConfigError::InvalidPeerPorts(value));
    };
    let (Some(start), Some(end)) = (parse_port(start_text), parse_port(end_text)) else {
        return Err(ConfigError::InvalidPeerPorts(value));
    };
    if start > end {
        return Err(ConfigError::PeerPortsOrder { start, end });
    }
    let count = usize::from(end - start) + 1;
    if count > MAX_PEER_PORTS {
        return Err(ConfigError::TooManyPeerPorts {
            count,
            max: MAX_PEER_PORTS,
        });
    }
    let range = start..=end;
    if range.contains(&server_port) {
        return Err(ConfigError::PeerPortsContainServerPort(server_port));
    }
    Ok(Some(range))
}

fn parse_port(value: &str) -> Option<u16> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value
        .parse::<u16>()
        .ok()
        .filter(|port| PORTS.contains(port))
}

fn game_mode(name: String) -> Result<GameMode, ConfigError> {
    match name.as_str() {
        "creative" => Ok(GameMode::Creative),
        "survival" => Ok(GameMode::Survival),
        "adventure" => Ok(GameMode::Adventure),
        "spectator" => Ok(GameMode::Spectator),
        _ => Err(ConfigError::UnknownGameMode(name)),
    }
}
