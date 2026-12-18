#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::error::Error;
use std::io;
use std::net::SocketAddr;
use std::pin::pin;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use xo_auth::{OidcKeys, RefresherConfig, spawn_key_refresher};
use xo_nethernet::ServerStatus;
use xo_protocol::{
    BatchCodec, BatchLimits, BatchMode, CompressionAlgorithm, DEFAULT_COMPRESSION_THRESHOLD,
    DISCONNECT_REASON_NO_REASON, Disconnect, GAME_VERSION, HandshakePacket, LoginAction,
    LoginSequence, LoginSettings, LoginVerifier, NetworkSettings, PROTOCOL_VERSION,
    SctpRecoveryProfile, VerifiedLogin, public_key_spki_from_scalar,
};
use xo_raknet::{Connection, ListenerConfig, RakNetListener, ServerAdvertisement};

const SERVER_PORT: u16 = 19132;
const SERVER_GUID: i64 = 0x424242424242;
const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
const DISCONNECT_FLUSH_DELAY: Duration = Duration::from_millis(250);
const REQUIRE_XBOX_AUTH: bool = true;

type BoxError = Box<dyn Error + Send + Sync>;

struct Wire {
    connection: Connection,
    codec: BatchCodec,
}

impl Wire {
    async fn send(&mut self, packet: &HandshakePacket) -> Result<(), BoxError> {
        let mut raw = BytesMut::new();
        packet.encode(&mut raw)?;
        let mut frame = BytesMut::new();
        self.codec.encode(&[&raw], &mut frame)?;
        self.connection.send_reliable(frame.freeze()).await?;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<(), io::Error> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let advertisement = ServerAdvertisement {
        motd: "xo".to_owned(),
        protocol: PROTOCOL_VERSION.unsigned_abs(),
        version: GAME_VERSION.to_owned(),
        online_players: 0,
        max_players: 20,
        server_guid: SERVER_GUID,
        sub_motd: "xo".to_owned(),
        gamemode: "Survival".to_owned(),
        port_v4: SERVER_PORT,
        port_v6: 19133,
    };

    let (keys, refresher) = spawn_key_refresher(RefresherConfig::mojang(GAME_VERSION))
        .await
        .map_err(io::Error::other)?;
    let server_scalar = random_server_scalar()?;

    let config = ListenerConfig::new(advertisement);
    let bind_addr = SocketAddr::from(([0, 0, 0, 0], SERVER_PORT));
    let mut listener = RakNetListener::bind(bind_addr, config).await?;

    tracing::info!(addr = %listener.local_addr(), "raknet listening");

    let (_status_publisher, status) = watch::channel(ServerStatus {
        name: "xo".to_owned(),
        protocol: PROTOCOL_VERSION.unsigned_abs(),
        version: GAME_VERSION.to_owned(),
        level: "xo".to_owned(),
        players: 0,
        max_players: 20,
        game_type: 0,
    });
    let signaling = xo_nethernet::bind(bind_addr).await?;
    tracing::info!(addr = %signaling.local_addr()?, "nethernet signaling listening");
    let signaling_task = tokio::spawn(xo_nethernet::serve(signaling, status));

    let mut sessions = JoinSet::new();
    let mut shutdown = pin!(tokio::signal::ctrl_c());

    loop {
        tokio::select! {
            conn = listener.accept() => {
                let Some(conn) = conn else {
                    break;
                };
                let mut salt = [0_u8; 16];
                getrandom::fill(&mut salt).map_err(io::Error::other)?;
                sessions.spawn(serve_connection(conn, keys.clone(), server_scalar, salt));
            }
            Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
            signal = &mut shutdown => {
                signal?;
                tracing::info!("shutdown signal received");
                break;
            }
        }
    }

    signaling_task.abort();
    sessions.shutdown().await;
    refresher.abort();
    listener.close().await;
    tracing::info!("listener closed");
    Ok(())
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

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

fn login_settings() -> LoginSettings {
    LoginSettings {
        network_settings: NetworkSettings {
            compression_threshold: u16::try_from(DEFAULT_COMPRESSION_THRESHOLD).unwrap_or(256),
            compression_algorithm: CompressionAlgorithm::Flate,
            client_throttle: false,
            client_throttle_threshold: 0,
            client_throttle_scalar: 0.0,
            sctp_recovery_profile: SctpRecoveryProfile::Fast,
        },
        require_xbox_auth: REQUIRE_XBOX_AUTH,
    }
}

async fn serve_connection(
    connection: Connection,
    keys: OidcKeys,
    server_scalar: [u8; 48],
    salt: [u8; 16],
) {
    let peer = connection.peer();
    tracing::info!(%peer, mtu = connection.mtu(), "connection accepted");
    let mut wire = Wire {
        connection,
        codec: BatchCodec::new(BatchMode::RakNet, BatchLimits::default()),
    };

    let login = timeout(
        LOGIN_TIMEOUT,
        run_login(&mut wire, keys, server_scalar, salt),
    )
    .await;
    match login {
        Ok(Ok(Some(login))) => {
            let name = &login.identity.display_name;
            tracing::info!(%peer, %name, "player authenticated");
            let farewell = HandshakePacket::Disconnect(Disconnect {
                reason: DISCONNECT_REASON_NO_REASON,
                hide_disconnection_screen: false,
                message: format!("xo: authenticated as {name}"),
                filtered_message: format!("xo: authenticated as {name}"),
            });
            if let Err(err) = wire.send(&farewell).await {
                tracing::warn!(%peer, %err, "farewell failed");
            }
            sleep(DISCONNECT_FLUSH_DELAY).await;
        }
        Ok(Ok(None)) => sleep(DISCONNECT_FLUSH_DELAY).await,
        Ok(Err(err)) => tracing::warn!(%peer, %err, "login failed"),
        Err(_) => tracing::warn!(%peer, "login timed out"),
    }
    wire.connection.close().await;
}

async fn run_login(
    wire: &mut Wire,
    keys: OidcKeys,
    server_scalar: [u8; 48],
    salt: [u8; 16],
) -> Result<Option<VerifiedLogin>, BoxError> {
    let verifier = LoginVerifier::new(keys)?;
    let mut sequence = LoginSequence::new(login_settings(), server_scalar, salt);
    let mut payloads: Vec<Bytes> = Vec::new();
    let mut actions = Vec::new();

    loop {
        let Some(frame) = wire.connection.recv().await else {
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
                        tracing::warn!(peer = %wire.connection.peer(), ?rejection, "login rejected");
                        return Ok(None);
                    }
                }
            }
        }
    }
}
