use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use xo_protocol::OidcTokenVerifier;

use crate::discovery::{
    DISCOVERY_PORT, Discovery, DiscoveryAction, LAN_CONNECTION_TYPE, MAX_DISCOVERY_PACKET_BYTES,
    ServerData, Signal, SignalKind,
};
use crate::edge::{
    MAX_SIGNALING_CONNECTIONS, Route, SIGNALING_TIMEOUT, Shared, Signaling, SlotRequest, negotiate,
};
use crate::http::ServerStatus;
use crate::peer::{PeerSlots, network_of, release};

const MAX_CACHED_LOCAL_IPS: usize = 256;
const MAX_CONSECUTIVE_SOCKET_ERRORS: u32 = 100;
const SOCKET_RETRY_DELAY: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LanConfig {
    pub network_id: u64,
    pub discovery_nonce: u64,
}

pub struct LanSockets {
    listener: UdpSocket,
    sender: UdpSocket,
    local_addr: SocketAddr,
}

impl LanSockets {
    pub async fn bind() -> io::Result<Self> {
        Self::bind_at(SocketAddr::from((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT))).await
    }

    pub async fn bind_at(addr: SocketAddr) -> io::Result<Self> {
        let domain = match addr {
            SocketAddr::V4(_) => Domain::IPV4,
            SocketAddr::V6(_) => Domain::IPV6,
        };
        let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
        socket.set_reuse_address(true)?;
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd"
        ))]
        let _ = socket.set_reuse_port(true);
        socket.set_broadcast(true)?;
        socket.set_nonblocking(true)?;
        socket.bind(&addr.into())?;
        let std_listener: std::net::UdpSocket = socket.into();
        let listener = UdpSocket::from_std(std_listener)?;
        let local_addr = listener.local_addr()?;

        let sender_bind = match addr {
            SocketAddr::V4(v4) => SocketAddr::from((*v4.ip(), 0)),
            SocketAddr::V6(v6) => SocketAddr::from((*v6.ip(), 0)),
        };
        let sender = UdpSocket::bind(sender_bind).await?;
        sender.set_broadcast(true)?;

        Ok(Self {
            listener,
            sender,
            local_addr,
        })
    }

    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn sender_addr(&self) -> io::Result<SocketAddr> {
        self.sender.local_addr()
    }
}

pub async fn bind_lan() -> io::Result<LanSockets> {
    LanSockets::bind().await
}

pub async fn serve_lan<V>(sockets: LanSockets, signaling: Signaling<V>, config: LanConfig)
where
    V: OidcTokenVerifier + Send + Sync + 'static,
{
    let mut status = signaling.status.clone();
    let max_connections_per_ip = signaling.max_connections_per_ip;
    let mut discovery = Discovery::new(config.network_id, config.discovery_nonce, Instant::now());
    let initial = build_server_data(&status.borrow_and_update());
    if let Err(err) = discovery.set_server_data(Some(&initial)) {
        tracing::warn!(%err, "failed to encode initial lan server data");
    }

    let (slot_tx, mut slot_requests) = mpsc::channel::<SlotRequest>(MAX_SIGNALING_CONNECTIONS);
    let (mut slots, mut slot_releases) = PeerSlots::new(max_connections_per_ip);
    let shared = Arc::new(Shared {
        signaling,
        slots: slot_tx,
    });
    let mut negotiations = JoinSet::new();
    let mut per_ip: HashMap<IpAddr, usize> = HashMap::new();
    let mut listener_buf = vec![0_u8; MAX_DISCOVERY_PACKET_BYTES];
    let mut sender_buf = vec![0_u8; MAX_DISCOVERY_PACKET_BYTES];
    let mut actions = Vec::new();
    let mut local_addresses = LocalAddresses::new();
    let mut status_open = true;
    let mut socket_errors = 0_u32;

    loop {
        let wake = discovery.next_wake();
        tokio::select! {
            received = sockets.listener.recv_from(&mut listener_buf) => {
                match received {
                    Ok((len, from)) => {
                        socket_errors = 0;
                        if let Some(bytes) = listener_buf.get(..len)
                            && let Err(err) = discovery.receive(bytes, from, Instant::now(), &mut actions)
                        {
                            tracing::debug!(%from, %err, "ignored lan discovery packet");
                        }
                    }
                    Err(err) if is_transient_udp_error(&err) => {}
                    Err(err) => {
                        socket_errors += 1;
                        if socket_errors >= MAX_CONSECUTIVE_SOCKET_ERRORS {
                            tracing::error!(%err, "lan discovery listener failed, stopping");
                            break;
                        }
                        tracing::warn!(%err, "lan discovery listener error");
                        sleep(SOCKET_RETRY_DELAY).await;
                    }
                }
            }
            received = sockets.sender.recv_from(&mut sender_buf) => {
                match received {
                    Ok((len, from)) => {
                        socket_errors = 0;
                        if let Some(bytes) = sender_buf.get(..len)
                            && let Err(err) = discovery.receive(bytes, from, Instant::now(), &mut actions)
                        {
                            tracing::debug!(%from, %err, "ignored lan signaling packet");
                        }
                    }
                    Err(err) if is_transient_udp_error(&err) => {}
                    Err(err) => {
                        socket_errors += 1;
                        if socket_errors >= MAX_CONSECUTIVE_SOCKET_ERRORS {
                            tracing::error!(%err, "lan discovery sender socket failed, stopping");
                            break;
                        }
                        tracing::warn!(%err, "lan discovery sender socket error");
                        sleep(SOCKET_RETRY_DELAY).await;
                    }
                }
            }
            changed = status.changed(), if status_open => {
                if changed.is_ok() {
                    let updated = build_server_data(&status.borrow_and_update());
                    if let Err(err) = discovery.set_server_data(Some(&updated)) {
                        tracing::warn!(%err, "failed to encode updated lan server data");
                    }
                } else {
                    status_open = false;
                }
            }
            Some(request) = slot_requests.recv() => {
                while let Ok(network) = slot_releases.try_recv() {
                    slots.release(network);
                }
                if let Some(slot) = slots.take(request.ip) {
                    let _ = request.grant.send(slot);
                }
            }
            Some(network) = slot_releases.recv() => slots.release(network),
            Some(finished) = negotiations.join_next(), if !negotiations.is_empty() => {
                if let Ok((ip, reply)) = finished {
                    release(&mut per_ip, ip);
                    if let Err(err) = discovery.send_signal(&reply, Instant::now(), &mut actions) {
                        tracing::debug!(peer_id = reply.network_id, %err, "failed to send lan signal reply");
                    }
                }
            }
            () = sleep_until_wake(wake) => {
                discovery.advance(Instant::now(), &mut actions);
            }
        }

        for action in actions.drain(..) {
            match action {
                DiscoveryAction::Send { to, packet } => {
                    let dest = if to.port() == DISCOVERY_PORT
                        && local_addresses.is_local_non_loopback(to.ip())
                    {
                        match to {
                            SocketAddr::V4(_) => {
                                SocketAddr::from((Ipv4Addr::BROADCAST, DISCOVERY_PORT))
                            }
                            SocketAddr::V6(_) => to,
                        }
                    } else {
                        to
                    };
                    let _ = sockets.sender.send_to(&packet, dest).await;
                }
                DiscoveryAction::Signal { from, signal } => {
                    if signal.kind == SignalKind::Offer {
                        let ip = network_of(from.ip());
                        let held = per_ip.get(&ip).copied().unwrap_or(0);
                        if negotiations.len() < MAX_SIGNALING_CONNECTIONS
                            && held < max_connections_per_ip
                        {
                            per_ip.insert(ip, held + 1);
                            let shared = Arc::clone(&shared);
                            negotiations.spawn(async move {
                                let local_ip = shared
                                    .signaling
                                    .listen_address
                                    .or_else(|| local_ip_for(from))
                                    .unwrap_or(from.ip());
                                let route = if is_on_this_network(from.ip()) {
                                    Route::Lan
                                } else {
                                    Route::Internet
                                };
                                let result = timeout(
                                    SIGNALING_TIMEOUT,
                                    negotiate(
                                        signal.data.as_bytes(),
                                        local_ip,
                                        from,
                                        route,
                                        &shared,
                                    ),
                                )
                                .await;
                                let reply = match result {
                                    Ok(Ok(answer)) => Signal {
                                        kind: SignalKind::Answer,
                                        connection_id: signal.connection_id,
                                        data: answer,
                                        network_id: signal.network_id,
                                    },
                                    Ok(Err(_)) | Err(_) => Signal {
                                        kind: SignalKind::Error,
                                        connection_id: signal.connection_id,
                                        data: "1".to_owned(),
                                        network_id: signal.network_id,
                                    },
                                };
                                (ip, reply)
                            });
                        }
                    }
                }
                DiscoveryAction::Response { .. } => {}
            }
        }
    }
}

fn build_server_data(status: &ServerStatus) -> ServerData {
    ServerData {
        server_name: status.name.clone(),
        protocol: i32::try_from(status.protocol).unwrap_or(i32::MAX),
        version: status.version.clone(),
        level_name: status.level.clone(),
        player_count: i32::try_from(status.players).unwrap_or(i32::MAX),
        max_player_count: i32::try_from(status.max_players).unwrap_or(i32::MAX),
        game_type: i32::from(status.game_type),
        editor_world: false,
        hardcore: false,
        accepts_online_auth: true,
        accepts_self_signed_auth: status.accepts_self_signed,
        nonce: status.nonce.clone(),
        connection_type: LAN_CONNECTION_TYPE,
    }
}

fn is_on_this_network(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

struct LocalAddresses {
    known: HashMap<IpAddr, bool>,
}

impl LocalAddresses {
    fn new() -> Self {
        Self {
            known: HashMap::new(),
        }
    }

    fn is_local_non_loopback(&mut self, ip: IpAddr) -> bool {
        if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
            return false;
        }
        if let IpAddr::V4(v4) = ip
            && v4.is_broadcast()
        {
            return false;
        }
        if let Some(&local) = self.known.get(&ip) {
            return local;
        }
        if self.known.len() >= MAX_CACHED_LOCAL_IPS {
            self.known.clear();
        }
        let local = std::net::UdpSocket::bind(SocketAddr::new(ip, 0)).is_ok();
        self.known.insert(ip, local);
        local
    }
}

fn local_ip_for(peer: SocketAddr) -> Option<IpAddr> {
    let unspecified = match peer {
        SocketAddr::V4(_) => SocketAddr::from(([0, 0, 0, 0], 0)),
        SocketAddr::V6(_) => SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 0], 0)),
    };
    let socket = std::net::UdpSocket::bind(unspecified).ok()?;
    socket.connect(peer).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

async fn sleep_until_wake(wake: Option<Instant>) {
    match wake {
        Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
        None => std::future::pending().await,
    }
}

fn is_transient_udp_error(err: &io::Error) -> bool {
    let is_transient_kind = matches!(
        err.kind(),
        ErrorKind::ConnectionReset
            | ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionAborted
            | ErrorKind::WouldBlock
            | ErrorKind::Interrupted
    );
    let is_transient_code = matches!(
        err.raw_os_error(),
        Some(10040 | 10051 | 10052 | 10053 | 10054 | 10061 | 10065)
    );
    is_transient_kind || (cfg!(windows) && is_transient_code)
}
