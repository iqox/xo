#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod access;
pub mod api;
mod console;
mod shutdown;

use std::collections::BTreeMap;
use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use xo_auth::{OidcKeys, RefresherConfig, spawn_key_refresher};
use xo_config::{AccessList, DEFAULT_FILE, ServerConfig};
use xo_nethernet::{MAX_PEERS, NetherNetConnection, ServerIdentity, ServerStatus, Signaling};
use xo_player::{
    AccountKey, JournalEntry, Level, LevelEvent, LevelSettings, LoadedPlayer, MAX_LOADING_COLUMNS,
    MAX_LOADING_PLAYERS, Modules, PlayerId, PlayerProfile, PlayerRecord, SavedPlayer,
    TICKS_PER_SECOND, UnsavedLevel, UnsavedPlayer, clean_message, keep_last_movements,
    vanilla_commands,
};
use xo_protocol::{
    BATCH_BUDGET_CAPACITY, BATCH_BUDGET_PER_SECOND, BatchCodec, BatchLimits, BatchMode,
    CompressionAlgorithm, DEFAULT_COMPRESSION_THRESHOLD, DISCONNECT_BAD_PACKET,
    DISCONNECT_SHUTDOWN, DISCONNECT_SKIN_ISSUE, DISCONNECT_TIMEOUT, Disconnect, GAME_VERSION,
    GamePacket, HandshakePacket, ID_DISCONNECT, LoginAction, LoginSequence, LoginSettings,
    LoginVerifier, NetworkSettings, PACKET_BUDGET_CAPACITY, PACKET_BUDGET_PER_SECOND,
    PROTOCOL_VERSION, PacketBudget, SctpRecoveryProfile, Skin, SpawnCatalog, StackOutcome,
    VerifiedLogin, public_key_spki_from_scalar,
};
use xo_raknet::{Connection, ListenerConfig, RakNetListener, ServerAdvertisement};
use xo_storage::{LevelData, Storage, StoredPlayer};
use xo_world::{BlockUpgrades, Column, MAX_Y, MIN_Y, SavedColumn, World};

const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
const SPAWN_TIMEOUT: Duration = Duration::from_secs(30);
const DISCONNECT_FLUSH_DELAY: Duration = Duration::from_millis(250);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
const CLOSING_SAVE_ATTEMPTS: u32 = 5;
const CLOSING_SAVE_DELAY: Duration = Duration::from_secs(2);
const MESSAGE_SHUTDOWN: &str = "Server closed";
const PACKETS_PER_BATCH: usize = 256;
const BATCH_BYTES: usize = 1024 * 1024;
const LEVEL_COMMANDS: usize = 4_096;
const PLAYER_EVENTS: usize = 256;
const TICK_INTERVAL: Duration = Duration::from_millis(1_000 / TICKS_PER_SECOND as u64);
const AIR_BLOCK: &str = "minecraft:air";
const FLAT_LAYERS: [&str; 4] = [
    "minecraft:bedrock",
    "minecraft:dirt",
    "minecraft:dirt",
    "minecraft:grass_block",
];
const WORLD_NAME: &str = "xo";
const NOON: i64 = 6_000;
const CONFIG_PATH: &str = "xo.toml";
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const ALLOWLIST_WITHOUT_ACCOUNTS: &str = "the allowlist in access.toml is on, but it needs `xbox_auth = true` in xo.toml to know who joins";
const USAGE: &str = "usage: xo [import <world folder>]";
const MAX_RAW_PAYLOAD: usize = 65_536;
const STORAGE_REQUESTS: usize = MAX_LOADING_COLUMNS + MAX_LOADING_PLAYERS + 1;
const IDENTITY_KEY_PATH: &str = "nethernet_identity.key";
const IDENTITY_DOMAIN: &str = "self";

type BoxError = Box<dyn Error + Send + Sync>;

enum LevelCommand {
    Join {
        id: PlayerId,
        profile: Box<PlayerProfile>,
        events: mpsc::Sender<LevelEvent>,
    },
    Packet {
        id: PlayerId,
        packet: GamePacket,
    },
    Latency {
        id: PlayerId,
        latency: Duration,
    },
    Leave {
        id: PlayerId,
    },
    Console(String),
    Close,
}

enum StorageRequest {
    Load([i32; 2]),
    LoadPlayer(PlayerId, AccountKey),
    Save(UnsavedLevel),
}

enum StorageReply {
    Loaded([i32; 2], Option<Box<Column>>),
    Unreadable([i32; 2]),
    PlayerLoaded(PlayerId, LoadedPlayer),
    Saved(Vec<SavedColumn>, Vec<SavedPlayer>),
    NotSaved,
}

enum Link {
    RakNet(Connection),
    NetherNet(NetherNetConnection),
}

impl Link {
    fn peer(&self) -> SocketAddr {
        match self {
            Self::RakNet(connection) => connection.peer(),
            Self::NetherNet(connection) => connection.peer(),
        }
    }

    fn latency(&self) -> watch::Receiver<Option<Duration>> {
        match self {
            Self::RakNet(connection) => connection.latency(),
            Self::NetherNet(connection) => connection.latency(),
        }
    }

    async fn recv(&mut self) -> Option<Bytes> {
        match self {
            Self::RakNet(connection) => connection.recv().await,
            Self::NetherNet(connection) => connection.recv().await,
        }
    }

    async fn send(&self, frame: Bytes) -> Result<(), BoxError> {
        match self {
            Self::RakNet(connection) => connection.send_reliable(frame).await?,
            Self::NetherNet(connection) => connection.send(frame).await?,
        }
        Ok(())
    }

    async fn close(self) {
        if let Self::RakNet(connection) = self {
            connection.close().await;
        }
    }
}

struct Wire {
    link: Link,
    codec: BatchCodec,
}

impl Wire {
    async fn send(&mut self, packet: &HandshakePacket) -> Result<(), BoxError> {
        let mut raw = BytesMut::new();
        packet.encode(&mut raw)?;
        let mut frame = BytesMut::new();
        self.codec.encode(&[&raw], &mut frame)?;
        self.link.send(frame.freeze()).await
    }

    async fn send_game(&mut self, packets: &[GamePacket]) -> Result<(), BoxError> {
        let mut raw = BytesMut::new();
        let mut ends = Vec::with_capacity(packets.len().min(PACKETS_PER_BATCH));
        for packet in packets {
            let start = raw.len();
            packet.encode(&mut raw)?;
            let full = ends.len() >= PACKETS_PER_BATCH || raw.len() > BATCH_BYTES;
            if full && !ends.is_empty() {
                let next = raw.split_off(start);
                self.send_batch(&raw, &ends).await?;
                raw = next;
                ends.clear();
            }
            ends.push(raw.len());
        }
        if ends.is_empty() {
            return Ok(());
        }
        self.send_batch(&raw, &ends).await
    }

    async fn send_batch(&mut self, raw: &[u8], ends: &[usize]) -> Result<(), BoxError> {
        let mut start = 0;
        let slices: Vec<&[u8]> = ends
            .iter()
            .map(|&end| {
                let slice = &raw[start..end];
                start = end;
                slice
            })
            .collect();
        let mut frame = BytesMut::new();
        self.codec.encode(&slices, &mut frame)?;
        self.link.send(frame.freeze()).await
    }
}

pub async fn run(modules: Modules) -> ExitCode {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
    match serve(modules).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("{err}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(modules: Modules) -> Result<(), io::Error> {
    let world_to_import = world_to_import()?;
    let config = read_config(Path::new(CONFIG_PATH))?;
    if let Some(world) = world_to_import {
        return import_world(&world, &config.world_file);
    }
    let access_list = access::read_access()?;
    if !config.require_xbox_auth {
        if access_list.is_allowlist_enabled {
            return Err(io::Error::other(ALLOWLIST_WITHOUT_ACCOUNTS));
        }
        tracing::warn!(
            "xbox_auth is off: anyone can join under any name, without operators or bans"
        );
    }
    let max_players = u32::from(config.max_players);
    let max_connections_per_ip = usize::from(config.max_connections_per_address);
    let mut advertisement = ServerAdvertisement {
        motd: config.name.clone(),
        protocol: PROTOCOL_VERSION.unsigned_abs(),
        version: GAME_VERSION.to_owned(),
        online_players: 0,
        max_players,
        server_guid: random_guid()?,
        sub_motd: config.description.clone(),
        gamemode: config.game_mode.name().to_owned(),
        port_v4: config.port,
        port_v6: 19133,
    };

    let (keys, mut refresher) =
        spawn_key_refresher(RefresherConfig::mojang(GAME_VERSION)).map_err(io::Error::other)?;
    let server_scalar = random_server_scalar()?;
    let catalog = xo_vanilla::load().map_err(io::Error::other)?;
    tracing::info!(
        items = catalog.items.len(),
        creative = catalog.creative.items.len(),
        shapes = catalog.voxel_shapes.shapes.len(),
        block_states = catalog.blocks.len(),
        "vanilla catalog loaded"
    );
    let block_hash = |name: &str| {
        catalog
            .blocks
            .default_state(name)
            .ok_or_else(|| io::Error::other(format!("unknown block {name}")))
    };
    let air = block_hash(AIR_BLOCK)?;
    let upgrades =
        BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT).map_err(io::Error::other)?;
    let blocks = Arc::clone(&catalog.blocks);
    let world_file = config.world_file.display();
    let mut storage = Storage::open(&config.world_file, air, blocks, upgrades)
        .map_err(|err| io::Error::other(format!("cannot open {world_file}: {err}")))?;
    let level_data = storage
        .level()
        .map_err(io::Error::other)?
        .unwrap_or_else(|| LevelData {
            name: WORLD_NAME.to_owned(),
            spawn: [0, MIN_Y + FLAT_LAYERS.len() as i32, 0],
            layers: FLAT_LAYERS.map(str::to_owned).to_vec(),
            time: NOON,
            daylight_cycle: true,
        });
    let time = storage
        .time()
        .map_err(io::Error::other)?
        .unwrap_or(level_data.time);
    let layers = level_data
        .layers
        .iter()
        .map(|name| block_hash(name))
        .collect::<Result<Vec<u32>, io::Error>>()?;
    let world = World::flat(air, &layers);
    let spawn = spawn_position(&mut storage, &world, level_data.spawn)?;
    tracing::info!(
        path = %world_file,
        name = level_data.name,
        ?spawn,
        time,
        "world opened"
    );
    let (storage_requests, requests) = mpsc::channel(STORAGE_REQUESTS);
    let (replies, storage_replies) = mpsc::channel(STORAGE_REQUESTS);
    let storage_catalog = catalog.clone();
    let storage_thread = std::thread::Builder::new()
        .name("storage".to_owned())
        .spawn(move || run_storage(&mut storage, &storage_catalog, requests, &replies))?;
    let (level, level_commands) = mpsc::channel(LEVEL_COMMANDS);
    let (online_tx, mut online) = watch::channel(0_u32);
    let (stop_tx, mut stop) = mpsc::channel(1);
    let mut shared_level = Level::new(
        world,
        catalog,
        LevelSettings {
            game_mode: config.game_mode,
            position: spawn,
            world_name: level_data.name,
            time,
            daylight_cycle: level_data.daylight_cycle,
            max_chunk_radius: i32::from(config.max_chunk_radius),
            max_players: usize::from(config.max_players),
        },
    );
    shared_level.set_commands(vanilla_commands().map_err(io::Error::other)?);
    modules
        .install_in(&mut shared_level)
        .map_err(io::Error::other)?;
    if config.require_xbox_auth {
        if access_list.operators.is_empty() {
            tracing::info!("no operators yet, type `op \"Player Name\"` here to add one");
        }
        shared_level.set_access(access_list.clone());
    }
    let (access_tx, access) = watch::channel(access_list);
    let access_task = tokio::spawn(access::keep_access(access));
    let mut level_task = tokio::spawn(run_level(
        shared_level,
        level_commands,
        storage_requests,
        storage_replies,
        online_tx,
        stop_tx,
        access_tx,
    ));
    console::read_console(level.downgrade())?;
    let mut next_id: PlayerId = 0;

    let mut listener_config = ListenerConfig::new(advertisement.clone());
    listener_config.max_connections_per_ip = max_connections_per_ip;
    let bind_addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let mut listener = RakNetListener::bind(bind_addr, listener_config).await?;

    tracing::info!(addr = %listener.local_addr(), "raknet listening");

    let (status_publisher, status) = watch::channel(ServerStatus {
        name: config.name,
        protocol: PROTOCOL_VERSION.unsigned_abs(),
        version: GAME_VERSION.to_owned(),
        level: config.description,
        players: 0,
        max_players,
        game_type: u8::try_from(config.game_mode.to_wire()).unwrap_or(0),
    });
    let identity_scalar = load_identity_key(Path::new(IDENTITY_KEY_PATH))?;
    let server_identity =
        ServerIdentity::new(&identity_scalar, IDENTITY_DOMAIN).map_err(io::Error::other)?;
    let verifier = LoginVerifier::new(keys.clone()).map_err(io::Error::other)?;
    let (nethernet_tx, mut nethernet_rx) = mpsc::channel(MAX_PEERS);
    let signaling = xo_nethernet::bind(bind_addr).await?;
    tracing::info!(addr = %signaling.local_addr()?, "nethernet signaling listening");
    let mut signaling_task = tokio::spawn(xo_nethernet::serve(
        signaling,
        Signaling {
            status,
            verifier: Arc::new(verifier),
            identity: Arc::new(server_identity),
            require_identity: config.require_xbox_auth,
            max_connections_per_ip,
            accept: nethernet_tx,
        },
    ));

    let mut sessions = JoinSet::new();
    let mut shutdown = pin!(shutdown::shutdown_requested());
    let mut raknet_open = true;
    let mut nethernet_open = true;
    let mut refreshing = true;

    let outcome = loop {
        if !raknet_open && !nethernet_open {
            break Err(io::Error::other("every transport stopped"));
        }
        let link = tokio::select! {
            connection = listener.accept(), if raknet_open => {
                let Some(connection) = connection else {
                    tracing::error!("raknet stopped, accepting nethernet players only");
                    raknet_open = false;
                    continue;
                };
                Link::RakNet(connection)
            }
            Some(connection) = nethernet_rx.recv() => Link::NetherNet(connection),
            ended = &mut signaling_task, if nethernet_open => {
                tracing::error!(?ended, "nethernet signaling stopped, accepting raknet players only");
                nethernet_open = false;
                continue;
            }
            ended = &mut refresher, if refreshing => {
                tracing::error!(?ended, "key refresher stopped, keeping the last keys");
                refreshing = false;
                continue;
            }
            ended = &mut level_task => {
                break Err(io::Error::other(format!("the level stopped: {ended:?}")));
            }
            Some(ended) = sessions.join_next(), if !sessions.is_empty() => {
                if let Err(err) = ended {
                    tracing::error!(%err, "player session failed");
                }
                continue;
            }
            Ok(()) = online.changed() => {
                let players = *online.borrow_and_update();
                advertisement.online_players = players;
                listener.set_advertisement(&advertisement);
                status_publisher.send_modify(|status| status.players = players);
                continue;
            }
            requested = &mut shutdown => break requested,
            Some(()) = stop.recv() => break Ok(()),
        };
        let salt = match random_salt() {
            Ok(salt) => salt,
            Err(err) => {
                tracing::error!(peer = %link.peer(), %err, "refused a connection without randomness");
                continue;
            }
        };
        next_id += 1;
        sessions.spawn(serve_connection(
            link,
            next_id,
            keys.clone(),
            server_scalar,
            salt,
            config.require_xbox_auth,
            level.clone(),
        ));
    };
    if let Err(err) = &outcome {
        tracing::error!(%err, "server stopping");
    }

    signaling_task.abort();
    let farewell = async {
        let _ = level.send(LevelCommand::Close).await;
        while sessions.join_next().await.is_some() {}
    };
    if timeout(SHUTDOWN_GRACE, farewell).await.is_err() {
        tracing::warn!("closing with unfinished connections");
    }
    sessions.shutdown().await;
    drop(level);
    if !level_task.is_finished() {
        tracing::info!("saving the world");
        if (&mut level_task).await.is_err() {
            tracing::error!("the level stopped before the world was saved");
        }
    }
    if access_task.await.is_err() {
        tracing::error!("the access list may not be saved");
    }
    if storage_thread.join().is_err() {
        tracing::error!("the storage stopped before the world was closed");
    }
    refresher.abort();
    listener.close().await;
    tracing::info!("listener closed");
    outcome
}

fn world_to_import() -> Result<Option<PathBuf>, io::Error> {
    let mut arguments = std::env::args_os().skip(1);
    let Some(command) = arguments.next() else {
        return Ok(None);
    };
    match (command.to_str(), arguments.next(), arguments.next()) {
        (Some("import"), Some(world), None) => Ok(Some(PathBuf::from(world))),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, USAGE)),
    }
}

fn read_config(path: &Path) -> Result<ServerConfig, io::Error> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(DEFAULT_FILE.as_bytes())?;
            tracing::info!(path = %path.display(), "settings file created");
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    ServerConfig::parse(&read_settings(path, MAX_CONFIG_BYTES)?)
        .map_err(|err| io::Error::other(format!("{}: {err}", path.display())))
}

fn read_settings(path: &Path, max_bytes: u64) -> Result<String, io::Error> {
    let mut source = String::new();
    File::open(path)?
        .take(max_bytes + 1)
        .read_to_string(&mut source)?;
    if source.len() as u64 > max_bytes {
        return Err(io::Error::other(format!("{} is too large", path.display())));
    }
    Ok(source)
}

fn import_world(world: &Path, destination: &Path) -> Result<(), io::Error> {
    let blocks =
        xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).map_err(io::Error::other)?;
    let upgrades =
        BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT).map_err(io::Error::other)?;
    tracing::info!(world = %world.display(), "importing, the original is only read");
    let report = xo_storage::import(world, destination, &blocks, &upgrades)
        .map_err(|err| io::Error::other(err.to_string()))?;
    tracing::info!(
        name = report.level.name,
        columns = report.columns,
        other_records = report.other_records,
        path = %destination.display(),
        "world imported"
    );
    if report.outdated > 0 {
        tracing::warn!(
            columns = report.outdated,
            "columns older than Minecraft 1.18 are kept but shown empty"
        );
    }
    for (reason, columns) in &report.unreadable {
        tracing::warn!(
            columns,
            reason,
            "unreadable columns are kept but shown empty"
        );
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn spawn_position(
    storage: &mut Storage,
    world: &World,
    [x, y, z]: [i32; 3],
) -> Result<[f32; 3], io::Error> {
    let y = if (MIN_Y..=MAX_Y).contains(&y) {
        y
    } else {
        let position = [x >> 4, z >> 4];
        let column = storage
            .load(position)
            .unwrap_or_default()
            .unwrap_or_else(|| world.generate(position));
        column
            .highest_block(x, z)
            .map_or(MAX_Y, |highest| highest + 1)
    };
    Ok([x as f32 + 0.5, y as f32, z as f32 + 0.5])
}

fn random_guid() -> Result<i64, io::Error> {
    let mut guid = [0_u8; 8];
    getrandom::fill(&mut guid).map_err(io::Error::other)?;
    Ok(i64::from_le_bytes(guid) & i64::MAX)
}

fn random_server_scalar() -> Result<[u8; 48], io::Error> {
    loop {
        let mut scalar = [0_u8; 48];
        getrandom::fill(&mut scalar).map_err(io::Error::other)?;
        if public_key_spki_from_scalar(&scalar).is_ok() {
            return Ok(scalar);
        }
    }
}

fn random_salt() -> Result<[u8; 16], io::Error> {
    let mut salt = [0_u8; 16];
    getrandom::fill(&mut salt).map_err(io::Error::other)?;
    Ok(salt)
}

fn load_identity_key(path: &Path) -> Result<[u8; 48], io::Error> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let scalar = <[u8; 48]>::try_from(bytes.as_slice())
                .map_err(|_| io::Error::other("nethernet identity key must be 48 bytes"))?;
            public_key_spki_from_scalar(&scalar).map_err(io::Error::other)?;
            Ok(scalar)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let scalar = random_server_scalar()?;
            std::fs::write(path, scalar)?;
            tracing::info!(path = %path.display(), "generated nethernet identity key");
            Ok(scalar)
        }
        Err(err) => Err(err),
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

fn login_settings(encryption: bool, require_xbox_auth: bool) -> LoginSettings {
    LoginSettings {
        network_settings: NetworkSettings {
            compression_threshold: u16::try_from(DEFAULT_COMPRESSION_THRESHOLD).unwrap_or(256),
            compression_algorithm: CompressionAlgorithm::Flate,
            client_throttle: false,
            client_throttle_threshold: 0,
            client_throttle_scalar: 0.0,
            sctp_recovery_profile: SctpRecoveryProfile::Fast,
        },
        require_xbox_auth,
        encryption,
    }
}

async fn serve_connection(
    link: Link,
    id: PlayerId,
    keys: OidcKeys,
    server_scalar: [u8; 48],
    salt: [u8; 16],
    require_xbox_auth: bool,
    level: mpsc::Sender<LevelCommand>,
) {
    let peer = link.peer();
    let mode = match &link {
        Link::RakNet(connection) => {
            tracing::info!(%peer, mtu = connection.mtu(), "raknet connection accepted");
            BatchMode::RakNet
        }
        Link::NetherNet(_) => {
            tracing::info!(%peer, "nethernet connection accepted");
            BatchMode::NetherNet
        }
    };
    let mut wire = Wire {
        link,
        codec: BatchCodec::new(mode, BatchLimits::default()),
    };

    let login = timeout(
        LOGIN_TIMEOUT,
        run_login(&mut wire, keys, server_scalar, salt, require_xbox_auth),
    )
    .await;
    match login {
        Ok(Ok(Some(login))) => {
            let name = login.identity.display_name.clone();
            tracing::info!(%peer, %name, id, "player authenticated");
            let skin = match Skin::from_client_data(&login.client_data) {
                Ok(skin) => skin,
                Err(err) => {
                    tracing::warn!(%peer, %err, "rejected skin");
                    kick(
                        &mut wire,
                        Disconnect::new(DISCONNECT_SKIN_ISSUE, "invalid skin"),
                    )
                    .await;
                    wire.link.close().await;
                    return;
                }
            };
            let profile = PlayerProfile {
                name: login.identity.display_name,
                uuid: login.identity.uuid,
                xuid: login.identity.xuid.unwrap_or_default(),
                play_fab_id: login.identity.play_fab_id.unwrap_or_default(),
                skin: Arc::new(skin),
            };
            let (events_tx, events) = mpsc::channel(PLAYER_EVENTS);
            let join = LevelCommand::Join {
                id,
                profile: Box::new(profile),
                events: events_tx,
            };
            if level.send(join).await.is_ok() {
                play(&mut wire, id, &level, events, &name).await;
            } else {
                kick(&mut wire, server_closed()).await;
            }
            let _ = level.send(LevelCommand::Leave { id }).await;
            tracing::info!(%peer, %name, "player left");
        }
        Ok(Ok(None)) => sleep(DISCONNECT_FLUSH_DELAY).await,
        Ok(Err(err)) => {
            tracing::warn!(%peer, %err, "login failed");
            kick(
                &mut wire,
                Disconnect::new(DISCONNECT_BAD_PACKET, "login failed"),
            )
            .await;
        }
        Err(_) => {
            kick(
                &mut wire,
                Disconnect::new(DISCONNECT_TIMEOUT, "login timed out"),
            )
            .await
        }
    }
    wire.link.close().await;
}

async fn run_login(
    wire: &mut Wire,
    keys: OidcKeys,
    server_scalar: [u8; 48],
    salt: [u8; 16],
    require_xbox_auth: bool,
) -> Result<Option<VerifiedLogin>, BoxError> {
    let verifier = LoginVerifier::new(keys)?;
    let mut sequence = match &wire.link {
        Link::RakNet(_) => {
            LoginSequence::new(login_settings(true, require_xbox_auth), server_scalar, salt)
        }
        Link::NetherNet(connection) => {
            let sequence = LoginSequence::new(
                login_settings(false, require_xbox_auth),
                server_scalar,
                salt,
            );
            match connection.identity() {
                Some(identity) => sequence.with_transport_key(identity.client_public_key.clone()),
                None => sequence,
            }
        }
    };
    let mut payloads: Vec<Bytes> = Vec::new();
    let mut actions = Vec::new();

    loop {
        let Some(frame) = wire.link.recv().await else {
            return Err("connection closed during login".into());
        };
        payloads.clear();
        wire.codec.decode(&frame, &mut payloads)?;

        for payload in &payloads {
            let (_, packet) = HandshakePacket::decode(payload)?;
            actions.clear();
            sequence.handle(&verifier, packet, unix_now(), &mut actions)?;
            for action in actions.drain(..) {
                match action {
                    LoginAction::Send(packet) => wire.send(&packet).await?,
                    LoginAction::EnableCompression(stage) => wire.codec.set_stage(stage),
                    LoginAction::EnableEncryption(key) => wire.codec.enable_encryption(key)?,
                    LoginAction::Authenticated(login) => return Ok(Some(login)),
                    LoginAction::Reject(rejection) => {
                        tracing::warn!(peer = %wire.link.peer(), ?rejection, "login rejected");
                        return Ok(None);
                    }
                }
            }
        }
    }
}

fn run_storage(
    storage: &mut Storage,
    catalog: &SpawnCatalog,
    mut requests: mpsc::Receiver<StorageRequest>,
    replies: &mpsc::Sender<StorageReply>,
) {
    while let Some(request) = requests.blocking_recv() {
        let reply = match request {
            StorageRequest::Load(position) => match storage.load(position) {
                Ok(column) => StorageReply::Loaded(position, column.map(Box::new)),
                Err(err) => {
                    tracing::error!(?position, %err, "unreadable column, protecting it");
                    StorageReply::Unreadable(position)
                }
            },
            StorageRequest::LoadPlayer(id, account) => {
                let loaded = load_player(storage, catalog, &account).unwrap_or_else(|err| {
                    tracing::error!(id, %err, "unreadable player, keeping the stored data");
                    LoadedPlayer::Unreadable
                });
                StorageReply::PlayerLoaded(id, loaded)
            }
            StorageRequest::Save(UnsavedLevel {
                columns,
                players,
                time,
            }) => {
                let (saved_players, players) = encode_players(&players, catalog);
                match storage.save(&columns, &players, time) {
                    Ok(report) => {
                        for (position, err) in &report.refused {
                            tracing::error!(?position, %err, "column not saved");
                        }
                        tracing::info!(
                            columns = report.saved.len(),
                            players = players.len(),
                            "world saved"
                        );
                        StorageReply::Saved(report.saved, saved_players)
                    }
                    Err(err) => {
                        tracing::error!(
                            %err,
                            columns = columns.len(),
                            players = players.len(),
                            "world not saved"
                        );
                        StorageReply::NotSaved
                    }
                }
            }
        };
        if replies.blocking_send(reply).is_err() {
            return;
        }
    }
}

fn load_player(
    storage: &mut Storage,
    catalog: &SpawnCatalog,
    account: &AccountKey,
) -> Result<LoadedPlayer, BoxError> {
    let Some(bytes) = storage.load_player(&account.to_bytes())? else {
        return Ok(LoadedPlayer::New);
    };
    let record = PlayerRecord::from_disk(&bytes, catalog)?;
    if !record.set_aside.is_empty() {
        tracing::warn!(
            ?account,
            items = record.set_aside.len(),
            "keeping items this version cannot use"
        );
    }
    Ok(LoadedPlayer::Saved(Box::new(record)))
}

fn encode_players(
    players: &[UnsavedPlayer],
    catalog: &SpawnCatalog,
) -> (Vec<SavedPlayer>, Vec<StoredPlayer>) {
    let encode = |player: &UnsavedPlayer| match player.record.to_disk(catalog) {
        Ok(value) => {
            let key = player.account.to_bytes();
            Some((player.saved(), StoredPlayer { key, value }))
        }
        Err(err) => {
            tracing::error!(account = ?player.account, %err, "player not saved");
            None
        }
    };
    players.iter().filter_map(encode).unzip()
}

async fn run_level(
    mut level: Level,
    mut commands: mpsc::Receiver<LevelCommand>,
    storage: mpsc::Sender<StorageRequest>,
    mut replies: mpsc::Receiver<StorageReply>,
    online: watch::Sender<u32>,
    stop: mpsc::Sender<()>,
    access: watch::Sender<AccessList>,
) {
    let mut players: BTreeMap<PlayerId, mpsc::Sender<LevelEvent>> = BTreeMap::new();
    let mut out = Vec::new();
    let mut ticker = interval(TICK_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut closing = false;
    let mut failed_saves = 0;
    level.start(&mut out);
    loop {
        tokio::select! {
            reply = replies.recv() => match reply {
                Some(StorageReply::Loaded(position, column)) => {
                    let column =
                        column.map_or_else(|| level.world().generate(position), |column| *column);
                    level.load(position, column, &mut out);
                }
                Some(StorageReply::Unreadable(position)) => {
                    let column = level.world().generate(position).protect();
                    level.load(position, column, &mut out);
                }
                Some(StorageReply::PlayerLoaded(id, loaded)) => {
                    level.load_player(id, loaded, &mut out);
                }
                Some(StorageReply::Saved(columns, players)) => {
                    level.finish_save(&columns, &players);
                }
                Some(StorageReply::NotSaved) => {
                    level.finish_save(&[], &[]);
                    if closing {
                        failed_saves += 1;
                        if failed_saves < CLOSING_SAVE_ATTEMPTS {
                            sleep(CLOSING_SAVE_DELAY).await;
                            level.request_save();
                        } else {
                            tracing::error!("closing without saving the latest changes");
                        }
                    }
                }
                None => {
                    tracing::error!("the storage stopped");
                    return;
                }
            },
            command = commands.recv(), if !closing => match command {
                Some(LevelCommand::Join { id, profile, events }) => {
                    players.insert(id, events);
                    level.join(id, *profile, &mut out);
                }
                Some(LevelCommand::Packet { id, packet }) => level.handle(id, packet, &mut out),
                Some(LevelCommand::Latency { id, latency }) => level.set_ping(id, latency),
                Some(LevelCommand::Leave { id }) => {
                    players.remove(&id);
                    level.leave(id, &mut out);
                }
                Some(LevelCommand::Console(line)) => {
                    for reply in level.run_console(&line, &mut out) {
                        let text = clean_message(&reply.in_english());
                        if reply.is_success {
                            tracing::info!("{text}");
                        } else {
                            tracing::warn!("{text}");
                        }
                    }
                }
                Some(LevelCommand::Close) | None => {
                    level.close(&server_closed(), &mut out);
                    closing = true;
                }
            },
            _ = ticker.tick(), if !closing => {
                let started = Instant::now();
                level.tick(&mut out);
                let elapsed = started.elapsed();
                if elapsed > TICK_INTERVAL {
                    tracing::warn!(?elapsed, players = level.len(), "level tick took too long");
                }
            }
        }
        while !out.is_empty() {
            let mut dropped = Vec::new();
            for (id, event) in out.drain(..) {
                let kicked = matches!(event, LevelEvent::Kick(_));
                let Some(events) = players.get(&id) else {
                    continue;
                };
                if events.try_send(event).is_err() || kicked {
                    players.remove(&id);
                    dropped.push(id);
                }
            }
            for id in dropped {
                level.leave(id, &mut out);
            }
        }
        for entry in level.take_journal() {
            match entry {
                JournalEntry::Said { name, message } => tracing::info!(%name, %message, "chat"),
                JournalEntry::Ran { name, line } => tracing::info!(%name, %line, "command"),
                JournalEntry::ModuleFailed { name } => {
                    tracing::error!(name, "a module failed, saving and stopping");
                }
            }
        }
        if let Some(changed) = level.take_changed_access() {
            access.send_replace(changed);
        }
        if level.take_stop() {
            let _ = stop.try_send(());
        }
        let mut requests: Vec<StorageRequest> = level
            .take_column_requests()
            .into_iter()
            .map(StorageRequest::Load)
            .collect();
        let players = level.take_player_requests();
        requests.extend(
            players
                .into_iter()
                .map(|(id, account)| StorageRequest::LoadPlayer(id, account)),
        );
        requests.extend(level.take_unsaved().map(StorageRequest::Save));
        for request in requests {
            if storage.try_send(request).is_err() {
                tracing::error!("the storage does not answer");
                return;
            }
        }
        let players = u32::try_from(level.len()).unwrap_or(u32::MAX);
        online.send_if_modified(|shown| std::mem::replace(shown, players) != players);
        if closing && !level.is_saving() {
            return;
        }
    }
}

async fn play(
    wire: &mut Wire,
    id: PlayerId,
    level: &mpsc::Sender<LevelCommand>,
    mut events: mpsc::Receiver<LevelEvent>,
    name: &str,
) {
    let peer = wire.link.peer();
    let mut latency = wire.link.latency();
    let started = Instant::now();
    let now_millis = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut batches = PacketBudget::new(BATCH_BUDGET_CAPACITY, BATCH_BUDGET_PER_SECOND, 0);
    let mut packets = PacketBudget::new(PACKET_BUDGET_CAPACITY, PACKET_BUDGET_PER_SECOND, 0);
    let mut spawn_deadline = pin!(sleep(SPAWN_TIMEOUT));
    let mut spawned = false;
    let mut outbound = Vec::new();
    let mut payloads: Vec<Bytes> = Vec::new();
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else {
                    kick(wire, Disconnect::new(DISCONNECT_TIMEOUT, "connection too slow")).await;
                    return;
                };
                let mut next = Some(event);
                while let Some(event) = next {
                    match event {
                        LevelEvent::Packets(packets) => {
                            for packet in &packets {
                                log_rejected_stacks(peer, packet);
                            }
                            outbound.extend(packets);
                        }
                        LevelEvent::Spawned => {
                            spawned = true;
                            tracing::info!(%peer, %name, "player spawned");
                        }
                        LevelEvent::Kick(reason) => {
                            if wire.send_game(&outbound).await.is_ok() {
                                kick(wire, reason).await;
                            }
                            return;
                        }
                    }
                    next = events.try_recv().ok();
                }
                keep_last_movements(&mut outbound);
                if let Err(err) = wire.send_game(&outbound).await {
                    tracing::warn!(%peer, %err, "send failed");
                    return;
                }
                outbound.clear();
            }
            frame = wire.link.recv() => {
                let Some(frame) = frame else {
                    return;
                };
                if !batches.admit(now_millis(), 1) {
                    kick(wire, Disconnect::new(DISCONNECT_BAD_PACKET, "too many packet batches")).await;
                    return;
                }
                payloads.clear();
                if let Err(err) = wire.codec.decode(&frame, &mut payloads) {
                    tracing::warn!(%peer, %err, "dropping undecodable batch");
                    return;
                }
                let count = u32::try_from(payloads.len()).unwrap_or(u32::MAX);
                if !packets.admit(now_millis(), count) {
                    kick(wire, Disconnect::new(DISCONNECT_BAD_PACKET, "too many packets")).await;
                    return;
                }
                for payload in &payloads {
                    match GamePacket::decode(payload) {
                        Ok(GamePacket::Raw(raw)) if raw.id == ID_DISCONNECT => {
                            match HandshakePacket::decode(payload) {
                                Ok((_, HandshakePacket::Disconnect(disconnect))) => {
                                    tracing::info!(%peer, reason = disconnect.reason, message = %disconnect.message, "client disconnected");
                                }
                                Ok(_) | Err(_) => tracing::info!(%peer, "client disconnected"),
                            }
                            return;
                        }
                        Ok(packet) => {
                            if let GamePacket::Raw(raw) = &packet {
                                if raw.payload.len() > MAX_RAW_PAYLOAD {
                                    tracing::debug!(%peer, id = raw.id, "ignored large packet");
                                    continue;
                                }
                            } else {
                                tracing::debug!(%peer, id = packet.packet_id(), "game packet");
                            }
                            if level.send(LevelCommand::Packet { id, packet }).await.is_err() {
                                kick(wire, server_closed()).await;
                                return;
                            }
                        }
                        Err(err) if !spawned => {
                            tracing::warn!(%peer, %err, "ignored malformed packet during spawn");
                        }
                        Err(err) => {
                            tracing::warn!(%peer, %err, "malformed packet");
                            kick(wire, Disconnect::new(DISCONNECT_BAD_PACKET, "malformed packet")).await;
                            return;
                        }
                    }
                }
            }
            Ok(()) = latency.changed() => {
                let measured = *latency.borrow_and_update();
                if let Some(latency) = measured
                    && level.send(LevelCommand::Latency { id, latency }).await.is_err()
                {
                    kick(wire, server_closed()).await;
                    return;
                }
            }
            () = &mut spawn_deadline, if !spawned => {
                kick(wire, Disconnect::new(DISCONNECT_TIMEOUT, "spawn timed out")).await;
                return;
            }
        }
    }
}

fn log_rejected_stacks(peer: SocketAddr, packet: &GamePacket) {
    if let GamePacket::ItemStackResponse(responses) = packet {
        for response in responses {
            if response.outcome == StackOutcome::Rejected {
                tracing::debug!(%peer, request = response.request_id, "stack request rejected");
            }
        }
    }
}

fn server_closed() -> Disconnect {
    Disconnect::new(DISCONNECT_SHUTDOWN, MESSAGE_SHUTDOWN)
}

async fn kick(wire: &mut Wire, reason: Disconnect) {
    tracing::warn!(peer = %wire.link.peer(), reason = reason.reason, message = %reason.message, "kicking player");
    if wire
        .send(&HandshakePacket::Disconnect(reason))
        .await
        .is_ok()
    {
        sleep(DISCONNECT_FLUSH_DELAY).await;
    }
}
