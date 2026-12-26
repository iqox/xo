#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod access;
pub mod api;
mod backup_folder;
mod console;
mod generator;
mod halls;
mod import;
mod ledger;
mod level;
mod logs;
mod options;
mod packs;
mod plugins;
mod private_file;
mod shutdown;
mod stamp;
mod status;
mod storage;
mod upkeep;
mod worlds;

use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::pin::{Pin, pin};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use xo_auth::{OidcKeys, RefresherConfig, spawn_key_refresher};
use xo_config::{DEFAULT_FILE, GameplayConfig, ServerConfig};
use xo_gameplay::with_features;
use xo_nethernet::{
    DISCOVERY_PORT, LanConfig, MAX_PEERS, NetherNetConnection, ServerIdentity, ServerStatus,
    Signaling, bind_lan, serve_lan,
};
use xo_pack::PackSet;
use xo_player::{
    ChunkPace, Feature, LevelEvent, Modules, PlayerId, PlayerProfile, keep_last_movements,
};
use xo_protocol::{
    BATCH_BUDGET_CAPACITY, BATCH_BUDGET_PER_SECOND, BatchCodec, BatchLimits, BatchMode,
    CompressionAlgorithm, DEFAULT_COMPRESSION_THRESHOLD, DISCONNECT_BAD_PACKET,
    DISCONNECT_SHUTDOWN, DISCONNECT_SKIN_ISSUE, DISCONNECT_TIMEOUT, Disconnect, GAME_VERSION,
    GamePacket, HandshakePacket, ID_DISCONNECT, LoginAction, LoginSequence, LoginSettings,
    LoginVerifier, NetworkSettings, PACKET_BUDGET_CAPACITY, PACKET_BUDGET_PER_SECOND,
    PROTOCOL_VERSION, PacketBudget, SctpRecoveryProfile, Skin, StackOutcome,
    UNPACKED_KIB_BUDGET_CAPACITY, UNPACKED_KIB_BUDGET_PER_SECOND, VerifiedLogin,
    public_key_spki_from_scalar,
};
use xo_raknet::{Connection, ListenerConfig, RakNetListener, ServerAdvertisement};

pub use backup_folder::{BackupFolder, NewBackup};
pub use generator::{GeneratorPool, MAX_GENERATOR_THREADS, MAX_PENDING_GENERATIONS};
pub use halls::{Halls, MAX_WAITING_MESSAGES, OpenHalls};
pub use ledger::{DATA_PATH, LedgerOrder, LedgerThread};
pub use logs::{LogFolder, MAX_LOG_BYTES, one_entry, start_logs};
pub use packs::{MAX_PACKS_FOLDER_FILES, PACKS_FOLDER, read_packs};
pub use plugins::{PLUGINS_FOLDER, read_plugins, reload_plugins};
pub use status::{TickSummary, TickTimes, WorldStatus, uptime};

use crate::import::WorldToImport;
use crate::level::{Events, Hub, LEVEL_COMMANDS, LevelCommand, Route, start_main};
use crate::options::{OPTIONS_FOLDER, read_options};
use crate::packs::Download;
use crate::upkeep::{Upkeep, WAITING_REQUESTS};
use crate::worlds::WorldOpener;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
const SPAWN_TIMEOUT: Duration = Duration::from_secs(30);
const DISCONNECT_FLUSH_DELAY: Duration = Duration::from_millis(250);
const LAST_WORLDS_GRACE: Duration = Duration::from_secs(10);
const UPKEEP_GRACE: Duration = Duration::from_secs(5);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
const MESSAGE_SHUTDOWN: &str = "Server closed";
const PACKETS_PER_BATCH: usize = 256;
const CHUNKS_PER_BATCH: usize = 8;
const BATCH_BYTES: usize = 1024 * 1024;
const LONG_PACKET_BYTES: usize = 16 * 1024;
const PLAYER_EVENTS: usize = 256;
const HALL_ORDERS: usize = 256;
const CONFIG_PATH: &str = "xo.toml";
const LOGS_FOLDER: &str = "logs";
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const ALLOWLIST_WITHOUT_ACCOUNTS: &str = "the allowlist in access.toml is on, but it needs `xbox_auth = true` in xo.toml to know who joins";
const MAX_RAW_PAYLOAD: usize = 65_536;
const IDENTITY_KEY_PATH: &str = "nethernet_identity.key";
const IDENTITY_DOMAIN: &str = "self";

type BoxError = Box<dyn Error + Send + Sync>;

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

    fn delivered(&self) -> watch::Receiver<u64> {
        match self {
            Self::RakNet(connection) => connection.delivered(),
            Self::NetherNet(connection) => connection.delivered(),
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

#[derive(Clone)]
struct LoginRules {
    keys: OidcKeys,
    server_scalar: [u8; 48],
    require_xbox_auth: bool,
}

struct Wire {
    link: Link,
    codec: BatchCodec,
    pace: ChunkPace,
    opened_at: Instant,
    allowed_chunks: watch::Sender<u64>,
    sent: u64,
}

impl Wire {
    async fn send_frame(&mut self, frame: Bytes, chunks: usize) -> Result<(), BoxError> {
        self.sent += 1;
        self.pace.send(frame.len(), chunks, self.now_ms());
        self.allowed_chunks.send_replace(self.pace.allowed());
        self.link.send(frame).await
    }

    fn deliver(&mut self, messages: u64) {
        self.pace.deliver(messages, self.now_ms());
        self.allowed_chunks.send_replace(self.pace.allowed());
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.opened_at.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    async fn send(&mut self, packet: &HandshakePacket) -> Result<(), BoxError> {
        let mut raw = BytesMut::new();
        packet.encode(&mut raw)?;
        let mut frame = BytesMut::new();
        self.codec.encode(&[&raw], &mut frame)?;
        self.send_frame(frame.freeze(), 0).await
    }

    async fn send_game(&mut self, packets: &[GamePacket]) -> Result<(), BoxError> {
        let mut raw = BytesMut::new();
        let mut ends = Vec::with_capacity(packets.len().min(PACKETS_PER_BATCH));
        let mut chunks = 0;
        for packet in packets {
            let start = raw.len();
            let is_chunk = matches!(packet, GamePacket::LevelChunk(_));
            packet.encode(&mut raw)?;
            let full = ends.len() >= PACKETS_PER_BATCH
                || raw.len() > BATCH_BYTES
                || raw.len() - start > LONG_PACKET_BYTES
                || chunks >= CHUNKS_PER_BATCH
                || (chunks > 0) != is_chunk;
            if full && !ends.is_empty() {
                let next = raw.split_off(start);
                self.send_batch(&raw, &ends, chunks).await?;
                chunks = 0;
                raw = next;
                ends.clear();
            }
            ends.push(raw.len());
            chunks += usize::from(is_chunk);
        }
        if ends.is_empty() {
            return Ok(());
        }
        self.send_batch(&raw, &ends, chunks).await
    }

    async fn send_batch(
        &mut self,
        raw: &[u8],
        ends: &[usize],
        chunks: usize,
    ) -> Result<(), BoxError> {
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
        self.send_frame(frame.freeze(), chunks).await
    }
}

pub async fn run(modules: Modules) -> ExitCode {
    start_logs();
    let code = match serve_boxed(modules).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("{err}");
            ExitCode::FAILURE
        }
    };
    logs::finish();
    code
}

type Serving = Pin<Box<dyn Future<Output = Result<(), io::Error>>>>;

#[inline(never)]
fn serve_boxed(modules: Modules) -> Serving {
    Box::pin(serve(modules))
}

async fn serve(modules: Modules) -> Result<(), io::Error> {
    let world_to_import = WorldToImport::from_arguments()?;
    let config = read_config(Path::new(CONFIG_PATH))?;
    logs::write_files(LogFolder::new(LOGS_FOLDER.into(), config.logs_kept))?;
    if let Some(world) = world_to_import {
        return world.import(&config);
    }
    let interruptions = shutdown::listen_for_interruptions()?;
    let mut shutdown = pin!(shutdown::listen_for_shutdown()?);
    let access_list = access::read_access()?;
    if !config.require_xbox_auth {
        if access_list.is_allowlist_enabled {
            return Err(io::Error::other(ALLOWLIST_WITHOUT_ACCOUNTS));
        }
        tracing::warn!(
            "xbox_auth is off: anyone can join under any name, without operators or bans, and use the saved data of any other player"
        );
    }
    let mut setup = modules.prepare().map_err(io::Error::other)?;
    let taken_options = setup.option_names();
    let initial_plugins = read_plugins(
        Path::new(PLUGINS_FOLDER),
        Path::new(OPTIONS_FOLDER),
        &taken_options,
    )?;
    initial_plugins
        .prepare_in(&mut setup)
        .map_err(io::Error::other)?;
    let modules = initial_plugins.clone().add_to(modules);
    let is_wanted = |feature| is_wanted(&config.gameplay, feature);
    let modules = with_features(modules, &mut setup, is_wanted).map_err(io::Error::other)?;
    let packs = read_packs(Path::new(PACKS_FOLDER), &config.packs, &mut setup)?;
    let packs = Arc::new(packs);
    let plugins = setup.options_from(move || {
        Ok(reload_plugins(
            Path::new(PLUGINS_FOLDER),
            Path::new(OPTIONS_FOLDER),
            &taken_options,
            &initial_plugins,
        )?)
    });
    plugins.map_err(io::Error::other)?;
    let ledger = LedgerThread::start(Path::new(DATA_PATH), setup.take_ledger())?;
    let option_files = Arc::new(setup.take_options());
    let (options_tx, options) = watch::channel(read_options(&option_files)?);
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
        port_v6: config.port,
    };

    let (keys, mut refresher) =
        spawn_key_refresher(RefresherConfig::mojang(GAME_VERSION)).map_err(io::Error::other)?;
    let server_scalar = random_server_scalar()?;
    let mut catalog = xo_vanilla::load().map_err(io::Error::other)?;
    catalog.packs = Arc::clone(packs.offer());
    setup.complete(&mut catalog).map_err(io::Error::other)?;
    tracing::info!(
        items = catalog.items.len(),
        creative = catalog.creative.items.len(),
        shapes = catalog.voxel_shapes.shapes.len(),
        block_states = catalog.blocks.len(),
        "catalog loaded"
    );
    let opener = Arc::new(WorldOpener::new(catalog, &mut setup, modules, &config)?);
    let mut main_world = opener.open_main()?;
    main_world.level.limit_copies(config.max_copies);
    let halls = Halls::new(setup.take_halls());
    let copy_numbers = main_world.level.open_halls(halls.doors());
    let other_worlds = opener.open_known()?;
    if config.require_xbox_auth {
        if access_list.operators.is_empty() {
            tracing::info!("no operators yet, type `op \"Player Name\"` here to add one");
        }
        main_world.level.set_access(access_list.clone());
    }
    let (level, level_commands) = mpsc::channel(LEVEL_COMMANDS);
    let (online_tx, mut online) = watch::channel(0_u32);
    let (stop_tx, mut stop) = mpsc::channel(1);
    let (open_worlds, mut worlds_closed) = mpsc::channel(1);
    let (access_tx, access) = watch::channel(access_list);
    let access_task = tokio::spawn(access::keep_access(access));
    let (requests_tx, requests) = mpsc::channel(WAITING_REQUESTS);
    let (closing, is_closing) = watch::channel(false);
    let (settings_tx, mut settings) = watch::channel(config.clone());
    let upkeep = Upkeep {
        level: level.downgrade(),
        opener: Arc::clone(&opener),
        ledger: ledger.orders().downgrade(),
        settings: settings_tx,
        option_files,
        options: options_tx,
        is_closing,
    };
    let upkeep_task = tokio::spawn(upkeep.run(requests));
    let (hall_orders_tx, hall_orders) = mpsc::channel(HALL_ORDERS);
    let generators = GeneratorPool::start()?;
    let hub = Hub {
        mailboxes: halls.mailboxes(),
        hall_orders,
        opener,
        ledger: ledger.orders(),
        generators,
        requests: requests_tx,
        options: options.clone(),
        commands: level.clone(),
        online: online_tx,
        stop: stop_tx,
        access: access_tx,
        open_worlds,
    };
    let mut level_task = start_main(main_world, other_worlds, hub, level_commands)?;
    let halls = halls.start(&copy_numbers, &options, &ledger.orders(), &hall_orders_tx)?;
    drop(hall_orders_tx);
    console::read_console(level.downgrade())?;
    let mut next_id: PlayerId = 0;

    let mut listener_config = ListenerConfig::new(advertisement.clone());
    listener_config.max_connections_per_ip = max_connections_per_ip;
    let bind_ip = config
        .listen_address
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    let bind_addr = SocketAddr::new(bind_ip, config.port);
    let mut listener = RakNetListener::bind(bind_addr, listener_config)
        .await
        .map_err(|err| port_error(bind_addr, &err))?;

    tracing::info!(addr = %listener.local_addr(), "raknet listening");

    let (status_publisher, status) = watch::channel(ServerStatus {
        name: config.name,
        protocol: PROTOCOL_VERSION.unsigned_abs(),
        version: GAME_VERSION.to_owned(),
        level: config.description,
        players: 0,
        max_players,
        game_type: u8::try_from(config.game_mode.to_wire()).unwrap_or(0),
        accepts_self_signed: !config.require_xbox_auth,
        nonce: random_nonce()?,
    });
    let identity_scalar = load_identity_key(Path::new(IDENTITY_KEY_PATH))?;
    let server_identity =
        ServerIdentity::new(&identity_scalar, IDENTITY_DOMAIN).map_err(io::Error::other)?;
    let verifier = LoginVerifier::new(keys.clone()).map_err(io::Error::other)?;
    let (nethernet_tx, mut nethernet_rx) = mpsc::channel(MAX_PEERS);
    if let Some(public_address) = config.public_address
        && public_address.is_ipv6() != bind_addr.is_ipv6()
    {
        let family = if bind_addr.is_ipv6() { "IPv6" } else { "IPv4" };
        tracing::warn!(
            %public_address,
            %bind_addr,
            "public_address will not be advertised because the server listens on {family}"
        );
    }
    let signaling = xo_nethernet::bind(bind_addr)
        .await
        .map_err(|err| port_error(bind_addr, &err))?;
    tracing::info!(addr = %signaling.local_addr()?, "nethernet signaling listening");
    let lan_sockets = if !config.lan {
        None
    } else if bind_ip.is_loopback() {
        tracing::info!(
            addr = %bind_ip,
            "nethernet lan discovery is off because listen_address is loopback"
        );
        None
    } else {
        match bind_lan().await {
            Ok(sockets) => {
                tracing::info!(addr = %sockets.local_addr(), "nethernet lan discovery listening");
                Some(sockets)
            }
            Err(err) => {
                tracing::warn!(%err, port = DISCOVERY_PORT, "nethernet lan discovery unavailable, continuing without it");
                None
            }
        }
    };
    let nethernet = Signaling {
        status,
        verifier: Arc::new(verifier),
        identity: Arc::new(server_identity),
        require_identity: config.require_xbox_auth,
        max_connections_per_ip,
        listen_address: config.listen_address,
        public_address: config.public_address,
        peer_ports: config.peer_ports,
        accept: nethernet_tx,
    };
    let mut lan_task = match lan_sockets {
        Some(sockets) => {
            let lan_config = random_lan_config()?;
            Some(tokio::spawn(serve_lan(
                sockets,
                nethernet.clone(),
                lan_config,
            )))
        }
        None => None,
    };
    let mut signaling_task = tokio::spawn(xo_nethernet::serve(signaling, nethernet));

    let login_rules = LoginRules {
        keys,
        server_scalar,
        require_xbox_auth: config.require_xbox_auth,
    };
    let mut sessions = JoinSet::new();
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
            ended = async {
                match &mut lan_task {
                    Some(task) => task.await,
                    None => std::future::pending().await,
                }
            }, if lan_task.is_some() => {
                tracing::error!(?ended, "nethernet lan discovery stopped");
                lan_task = None;
                continue;
            }
            ended = &mut refresher, if refreshing => {
                tracing::error!(?ended, "key refresher stopped, keeping the last keys");
                refreshing = false;
                continue;
            }
            _ = &mut level_task => {
                break Err(io::Error::other("the main world stopped"));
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
            Ok(()) = settings.changed() => {
                let written = settings.borrow_and_update().clone();
                let max_players = u32::from(written.max_players);
                advertisement.motd.clone_from(&written.name);
                advertisement.sub_motd.clone_from(&written.description);
                advertisement.max_players = max_players;
                listener.set_advertisement(&advertisement);
                status_publisher.send_modify(|status| {
                    status.name = written.name;
                    status.level = written.description;
                    status.max_players = max_players;
                });
                continue;
            }
            () = &mut shutdown => break Ok(()),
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
            login_rules.clone(),
            salt,
            level.clone(),
            Arc::clone(&packs),
        ));
    };
    if let Err(err) = &outcome {
        tracing::error!(%err, "server stopping");
    }

    let close = async {
        signaling_task.abort();
        if let Some(task) = lan_task {
            task.abort();
        }
        closing.send_replace(true);
        let _ = level.send(LevelCommand::Close).await;
        if !level_task.is_terminated() {
            tokio::select! {
                _ = &mut level_task => {}
                () = async { while sessions.join_next().await.is_some() {} } => {}
            }
        }
        let farewell = async { while sessions.join_next().await.is_some() {} };
        if timeout(SHUTDOWN_GRACE, farewell).await.is_err() {
            tracing::warn!("closing with unfinished connections");
        }
        sessions.shutdown().await;
        drop(level);
        if !level_task.is_terminated() {
            tracing::info!("saving the world");
            if (&mut level_task).await.is_err() {
                tracing::error!("the level stopped before the world was saved");
            }
        }
        if timeout(LAST_WORLDS_GRACE, worlds_closed.recv())
            .await
            .is_err()
        {
            tracing::error!("closing before every world was saved");
        }
        if access_task.await.is_err() {
            tracing::error!("the access list may not be saved");
        }
        if timeout(UPKEEP_GRACE, upkeep_task).await.is_err() {
            tracing::error!("closing before the backup stopped");
        }
        halls.close().await;
        ledger.close().await;
        refresher.abort();
        listener.close().await;
        tracing::info!("listener closed");
    };
    tokio::select! {
        () = close => {}
        () = shutdown::give_up_closing(interruptions) => {
            return Err(io::Error::other("stopped before everything was saved"));
        }
    }
    outcome
}

fn read_config(path: &Path) -> Result<ServerConfig, io::Error> {
    write_defaults(path, DEFAULT_FILE)?;
    parse_config(path)
}

fn write_defaults(path: &Path, defaults: &str) -> Result<(), io::Error> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(defaults.as_bytes())?;
            tracing::info!(path = %path.display(), "settings file created");
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    Ok(())
}

fn parse_config(path: &Path) -> Result<ServerConfig, io::Error> {
    ServerConfig::parse(&read_settings(path, MAX_CONFIG_BYTES)?)
        .map_err(|err| io::Error::other(format!("{}: {err}", path.display())))
}

fn read_settings(path: &Path, max_bytes: u64) -> Result<String, io::Error> {
    let mut source = String::new();
    File::open(path)
        .and_then(|file| file.take(max_bytes + 1).read_to_string(&mut source))
        .map_err(|err| {
            let reason = match err.kind() {
                io::ErrorKind::InvalidData => "it must be saved as UTF-8 text".to_owned(),
                _ => err.to_string(),
            };
            io::Error::new(err.kind(), format!("{}: {reason}", path.display()))
        })?;
    if source.len() as u64 > max_bytes {
        return Err(io::Error::other(format!("{} is too large", path.display())));
    }
    Ok(source)
}

fn port_error(addr: SocketAddr, err: &io::Error) -> io::Error {
    let port = addr.port();
    if err.kind() == io::ErrorKind::AddrInUse {
        io::Error::other(format!(
            "port {port} is used by another program, often another copy of xo. Close it, or change `port` in {CONFIG_PATH}"
        ))
    } else if err.kind() == io::ErrorKind::AddrNotAvailable {
        io::Error::other(format!(
            "address {} is not on this computer. Change `listen_address` in {CONFIG_PATH}",
            addr.ip()
        ))
    } else {
        io::Error::other(format!("port {port} cannot be used: {err}"))
    }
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

fn random_nonce() -> Result<String, io::Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn random_lan_config() -> Result<LanConfig, io::Error> {
    let mut id_bytes = [0_u8; 8];
    getrandom::fill(&mut id_bytes).map_err(io::Error::other)?;
    let mut nonce_bytes = [0_u8; 8];
    getrandom::fill(&mut nonce_bytes).map_err(io::Error::other)?;
    Ok(LanConfig {
        network_id: u64::from_le_bytes(id_bytes).max(1),
        discovery_nonce: u64::from_le_bytes(nonce_bytes),
    })
}

fn load_identity_key(path: &Path) -> Result<[u8; 48], io::Error> {
    private_file::protect(path)?;
    match std::fs::read(path) {
        Ok(bytes) => {
            let scalar = <[u8; 48]>::try_from(bytes.as_slice())
                .map_err(|_| io::Error::other("nethernet identity key must be 48 bytes"))?;
            public_key_spki_from_scalar(&scalar).map_err(io::Error::other)?;
            Ok(scalar)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let scalar = random_server_scalar()?;
            private_file::write(path, &scalar)?;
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
    rules: LoginRules,
    salt: [u8; 16],
    level: mpsc::Sender<LevelCommand>,
    packs: Arc<PackSet>,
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
    let (allowed_chunks, chunks) = watch::channel(ChunkPace::default().allowed());
    let mut wire = Wire {
        link,
        codec: BatchCodec::new(mode, BatchLimits::default()),
        pace: ChunkPace::default(),
        opened_at: Instant::now(),
        allowed_chunks,
        sent: 0,
    };

    let login = timeout(LOGIN_TIMEOUT, run_login(&mut wire, rules, salt)).await;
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
            let (route_tx, route) = watch::channel(None);
            let join = LevelCommand::Join {
                id,
                profile: Box::new(profile),
                events: Events::new(events_tx, chunks),
                route: route_tx,
            };
            if level.send(join).await.is_ok() {
                let download = Download::new(packs);
                play(&mut wire, id, &level, &route, events, &name, download).await;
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
    LoginRules {
        keys,
        server_scalar,
        require_xbox_auth,
    }: LoginRules,
    salt: [u8; 16],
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
            let sequence = match connection.identity() {
                Some(identity) => sequence.with_transport_key(identity.client_public_key.clone()),
                None => sequence,
            };
            match connection.expected_nonce() {
                Some(nonce) => sequence.with_expected_nonce(nonce.to_owned()),
                None => sequence,
            }
        }
    };
    let mut actions = Vec::new();

    loop {
        let Some(frame) = wire.link.recv().await else {
            return Err("connection closed during login".into());
        };
        sequence.receive(&mut wire.codec, &frame, &verifier, unix_now(), &mut actions)?;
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

async fn play(
    wire: &mut Wire,
    id: PlayerId,
    level: &mpsc::Sender<LevelCommand>,
    route: &watch::Receiver<Route>,
    mut events: mpsc::Receiver<LevelEvent>,
    name: &str,
    mut download: Download,
) {
    let peer = wire.link.peer();
    let mut latency = wire.link.latency();
    let mut delivered = wire.link.delivered();
    let started = Instant::now();
    let now_millis = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut batches = PacketBudget::new(BATCH_BUDGET_CAPACITY, BATCH_BUDGET_PER_SECOND, 0);
    let mut packets = PacketBudget::new(PACKET_BUDGET_CAPACITY, PACKET_BUDGET_PER_SECOND, 0);
    let mut unpacked = PacketBudget::new(
        UNPACKED_KIB_BUDGET_CAPACITY,
        UNPACKED_KIB_BUDGET_PER_SECOND,
        0,
    );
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
                download.see(&outbound);
                if let Some(deadline) = download.take_new_deadline() {
                    spawn_deadline.as_mut().reset(deadline);
                }
                keep_last_movements(&mut outbound);
                if let Err(err) = wire.send_game(&outbound).await {
                    tracing::warn!(%peer, %err, "send failed");
                    return;
                }
                outbound.clear();
            }
            Ok(()) = delivered.changed() => {
                let messages = *delivered.borrow_and_update();
                wire.deliver(messages);
                download.deliver(messages);
                if let Some(deadline) = download.take_new_deadline() {
                    spawn_deadline.as_mut().reset(deadline);
                }
            }
            () = sleep_until(started + download.due_in()), if download.is_waiting() => {
                if let Err(err) = download.send_next(wire, now_millis()).await {
                    tracing::warn!(%peer, %err, "send failed");
                    return;
                }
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
                let bytes: usize = payloads.iter().map(Bytes::len).sum();
                let kib = u32::try_from(bytes.div_ceil(1_024)).unwrap_or(u32::MAX);
                if !unpacked.admit(now_millis(), kib) {
                    kick(wire, Disconnect::new(DISCONNECT_BAD_PACKET, "too much data")).await;
                    return;
                }
                for payload in &payloads {
                    match GamePacket::decode(payload) {
                        Ok(GamePacket::Raw(raw)) if raw.id == ID_DISCONNECT => {
                            match HandshakePacket::decode(payload) {
                                Ok((_, HandshakePacket::Disconnect(disconnect))) => {
                                    tracing::info!(%peer, reason = %disconnect, "client disconnected");
                                }
                                Ok(_) | Err(_) => tracing::info!(%peer, "client disconnected"),
                            }
                            return;
                        }
                        Ok(packet) => {
                            let heard = if spawned {
                                Ok(Some(packet))
                            } else {
                                download.hear(wire, packet).await
                            };
                            if let Some(deadline) = download.take_new_deadline() {
                                spawn_deadline.as_mut().reset(deadline);
                            }
                            let packet = match heard {
                                Ok(Some(packet)) => packet,
                                Ok(None) => continue,
                                Err(err) => {
                                    tracing::warn!(%peer, %err, "resource packs not sent");
                                    let reason = "wrong request for resource packs";
                                    kick(wire, Disconnect::new(DISCONNECT_BAD_PACKET, reason)).await;
                                    return;
                                }
                            };
                            if let GamePacket::Raw(raw) = &packet {
                                if raw.payload.len() > MAX_RAW_PAYLOAD {
                                    tracing::debug!(%peer, id = raw.id, "ignored large packet");
                                    continue;
                                }
                            } else {
                                tracing::debug!(%peer, id = packet.packet_id(), "game packet");
                            }
                            let packet = LevelCommand::Packet { id, packet };
                            if !send_to_world(level, route, packet).await {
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
                    && !send_to_world(level, route, LevelCommand::Latency { id, latency }).await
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

async fn send_to_world(
    main: &mpsc::Sender<LevelCommand>,
    route: &watch::Receiver<Route>,
    command: LevelCommand,
) -> bool {
    let route = route.borrow().clone();
    match route {
        Some(world) => {
            let _ = world.send(command).await;
            true
        }
        None => main.send(command).await.is_ok(),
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

fn is_wanted(gameplay: &GameplayConfig, feature: Feature) -> bool {
    match feature {
        Feature::Combat => gameplay.combat,
        Feature::Projectiles => gameplay.projectiles,
        Feature::Hunger => gameplay.hunger,
        Feature::Hazards => gameplay.hazards,
        Feature::Meals => gameplay.meals,
        Feature::Experience => gameplay.experience,
        Feature::Crafting => gameplay.crafting,
        Feature::Furnaces => gameplay.furnaces,
        Feature::Enchanting => gameplay.enchanting,
        Feature::Anvils => gameplay.anvils,
        Feature::Liquids => gameplay.liquids,
        Feature::Gravity => gameplay.gravity,
        Feature::Plants => gameplay.plants,
        Feature::Beds => gameplay.beds,
        Feature::Frames => gameplay.frames,
        Feature::Paintings => gameplay.paintings,
    }
}

fn server_closed() -> Disconnect {
    Disconnect::new(DISCONNECT_SHUTDOWN, MESSAGE_SHUTDOWN)
}

async fn kick(wire: &mut Wire, reason: Disconnect) {
    tracing::warn!(peer = %wire.link.peer(), %reason, "kicking player");
    if wire
        .send(&HandshakePacket::Disconnect(reason))
        .await
        .is_ok()
    {
        sleep(DISCONNECT_FLUSH_DELAY).await;
    }
}
