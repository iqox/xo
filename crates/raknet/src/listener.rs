use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use socket2::SockRef;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, sleep};
use xo_binary::Writer;

use crate::cookie::CookieJar;
use crate::error::RakNetError;
use crate::frame::{MAX_ORDER_CHANNELS, Reliability};
use crate::offline::{
    MAX_MTU, OfflinePacket, RAKNET_PROTOCOL_VERSION, ServerAdvertisement, clamp_mtu,
    decode_offline, encode_offline,
};
use crate::rate::{Admission, DEFAULT_GLOBAL_PACKET_LIMIT, DEFAULT_PACKET_LIMIT, RateLimiter};
use crate::session::{Session, SessionEvent, SessionState};

pub const DEFAULT_MAX_CONNECTIONS: usize = 256;
pub const DEFAULT_MAX_CONNECTIONS_PER_IP: usize = 8;
pub const DEFAULT_ACCEPT_BACKLOG: usize = 64;
pub const DEFAULT_SESSION_QUEUE: usize = 256;
pub const DEFAULT_TICK_MS: u64 = 10;
pub const DEFAULT_HANDSHAKE_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_BLOCK_DURATION_MS: u64 = 10_000;
pub const DEFAULT_SOCKET_BUFFER_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_BLOCKED_IPS: usize = 4_096;

const MAX_UDP_PACKET_BYTES: usize = 2_048;
const RECV_BUFFER_BYTES: usize = 65_535;
const MAX_CONSECUTIVE_SOCKET_ERRORS: u32 = 100;
const SOCKET_RETRY_DELAY: Duration = Duration::from_millis(10);
const ID_UNCONNECTED_PING: u8 = 0x01;
const ID_UNCONNECTED_PING_OPEN: u8 = 0x02;
const ID_OPEN_CONNECTION_REQUEST_1: u8 = 0x05;
const ID_OPEN_CONNECTION_REQUEST_2: u8 = 0x07;
const MALFORMED_STRIKE_LIMIT: u8 = 8;
const PINGS_PER_WINDOW: u32 = 4;
const SESSION_BURST_WINDOWS: u32 = 100;
const IPV6_NETWORK_MASK: u128 = u128::MAX << 64;

#[derive(Debug, Clone)]
pub struct ListenerConfig {
    pub server_guid: i64,
    pub advertisement: ServerAdvertisement,
    pub max_connections: usize,
    pub max_connections_per_ip: usize,
    pub max_mtu: u16,
    pub enable_cookies: bool,
    pub handshake_timeout_ms: u64,
    pub block_duration_ms: u64,
    pub accept_backlog: usize,
    pub session_queue: usize,
    pub tick_interval_ms: u64,
    pub socket_buffer_bytes: usize,
    pub packet_limit: u32,
    pub global_packet_limit: u32,
}

impl ListenerConfig {
    #[must_use]
    pub const fn new(advertisement: ServerAdvertisement) -> Self {
        let server_guid = advertisement.server_guid;
        Self {
            server_guid,
            advertisement,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            max_connections_per_ip: DEFAULT_MAX_CONNECTIONS_PER_IP,
            max_mtu: MAX_MTU,
            enable_cookies: true,
            handshake_timeout_ms: DEFAULT_HANDSHAKE_TIMEOUT_MS,
            block_duration_ms: DEFAULT_BLOCK_DURATION_MS,
            accept_backlog: DEFAULT_ACCEPT_BACKLOG,
            session_queue: DEFAULT_SESSION_QUEUE,
            tick_interval_ms: DEFAULT_TICK_MS,
            socket_buffer_bytes: DEFAULT_SOCKET_BUFFER_BYTES,
            packet_limit: DEFAULT_PACKET_LIMIT,
            global_packet_limit: DEFAULT_GLOBAL_PACKET_LIMIT,
        }
    }
}

enum DriverCommand {
    Send {
        peer: SocketAddr,
        session: u64,
        payload: Bytes,
        reliability: Reliability,
        order_channel: u8,
    },
    Disconnect {
        peer: SocketAddr,
        session: u64,
    },
}

pub struct Connection {
    peer: SocketAddr,
    session: u64,
    mtu: u16,
    client_guid: i64,
    recv_rx: mpsc::Receiver<Bytes>,
    cmd_tx: mpsc::Sender<DriverCommand>,
    latency: watch::Receiver<Option<Duration>>,
    delivered: watch::Receiver<u64>,
    closed: bool,
}

impl Connection {
    #[must_use]
    #[inline]
    pub const fn peer(&self) -> SocketAddr {
        self.peer
    }

    #[must_use]
    #[inline]
    pub const fn mtu(&self) -> u16 {
        self.mtu
    }

    #[must_use]
    #[inline]
    pub const fn client_guid(&self) -> i64 {
        self.client_guid
    }

    #[must_use]
    pub fn latency(&self) -> watch::Receiver<Option<Duration>> {
        self.latency.clone()
    }

    #[must_use]
    pub fn delivered(&self) -> watch::Receiver<u64> {
        self.delivered.clone()
    }

    pub async fn recv(&mut self) -> Option<Bytes> {
        self.recv_rx.recv().await
    }

    pub async fn send(
        &self,
        payload: Bytes,
        reliability: Reliability,
        order_channel: u8,
    ) -> Result<(), RakNetError> {
        if self.closed {
            return Err(RakNetError::SessionDisconnected);
        }
        if payload.is_empty() {
            return Err(RakNetError::InvalidFrameBitLength(0));
        }
        if order_channel >= MAX_ORDER_CHANNELS {
            return Err(RakNetError::InvalidOrderChannel(order_channel));
        }
        self.cmd_tx
            .send(DriverCommand::Send {
                peer: self.peer,
                session: self.session,
                payload,
                reliability,
                order_channel,
            })
            .await
            .map_err(|_| RakNetError::SessionDisconnected)
    }

    pub async fn send_reliable(&self, payload: Bytes) -> Result<(), RakNetError> {
        self.send(payload, Reliability::ReliableOrdered, 0).await
    }

    const fn farewell(&self) -> DriverCommand {
        DriverCommand::Disconnect {
            peer: self.peer,
            session: self.session,
        }
    }

    pub async fn close(mut self) {
        self.closed = true;
        let _ = self.cmd_tx.send(self.farewell()).await;
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.cmd_tx.try_send(self.farewell());
        }
    }
}

pub struct RakNetListener {
    local_addr: SocketAddr,
    accept_rx: mpsc::Receiver<Connection>,
    ad_tx: watch::Sender<String>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl RakNetListener {
    pub async fn bind(addr: SocketAddr, config: ListenerConfig) -> Result<Self, std::io::Error> {
        let socket = UdpSocket::bind(addr).await?;
        if config.socket_buffer_bytes > 0 {
            let sock_ref = SockRef::from(&socket);
            let _ = sock_ref.set_recv_buffer_size(config.socket_buffer_bytes);
            let _ = sock_ref.set_send_buffer_size(config.socket_buffer_bytes);
        }
        let local_addr = socket.local_addr()?;
        let accept_cap = config.accept_backlog.max(1);
        let cmd_cap = config.max_connections.max(1).saturating_mul(16).max(64);
        let (accept_tx, accept_rx) = mpsc::channel(accept_cap);
        let (cmd_tx, cmd_rx) = mpsc::channel(cmd_cap);
        let (ad_tx, ad_rx) = watch::channel(config.advertisement.format());
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        let driver = Driver::new(socket, config, accept_tx, cmd_tx, cmd_rx, ad_rx);
        let task = tokio::spawn(driver.run(shutdown_rx));

        Ok(Self {
            local_addr,
            accept_rx,
            ad_tx,
            shutdown_tx: Some(shutdown_tx),
            task: Some(task),
        })
    }

    #[must_use]
    #[inline]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn set_advertisement(&self, advertisement: &ServerAdvertisement) {
        let _ = self.ad_tx.send(advertisement.format());
    }

    pub async fn accept(&mut self) -> Option<Connection> {
        self.accept_rx.recv().await
    }

    pub async fn close(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for RakNetListener {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

struct BlockList {
    blocked_until_ms: HashMap<IpAddr, u64>,
}

impl BlockList {
    fn new() -> Self {
        Self {
            blocked_until_ms: HashMap::new(),
        }
    }

    fn is_blocked(&mut self, ip: IpAddr, now_ms: u64) -> bool {
        let Some(&until_ms) = self.blocked_until_ms.get(&ip) else {
            return false;
        };
        if now_ms >= until_ms {
            self.blocked_until_ms.remove(&ip);
            return false;
        }
        true
    }

    fn block(&mut self, ip: IpAddr, now_ms: u64, duration_ms: u64) {
        if duration_ms == 0 {
            return;
        }
        self.make_room(ip, now_ms);
        self.blocked_until_ms
            .insert(ip, now_ms.saturating_add(duration_ms));
    }

    fn make_room(&mut self, ip: IpAddr, now_ms: u64) {
        if !self.blocked_until_ms.contains_key(&ip)
            && self.blocked_until_ms.len() >= MAX_BLOCKED_IPS
        {
            self.blocked_until_ms
                .retain(|_, until_ms| *until_ms > now_ms);
            if self.blocked_until_ms.len() >= MAX_BLOCKED_IPS
                && let Some(evict) = self.blocked_until_ms.keys().next().copied()
            {
                self.blocked_until_ms.remove(&evict);
            }
        }
    }
}

struct SessionEntry {
    id: u64,
    session: Session,
    client_guid: i64,
    created_at_ms: u64,
    strikes: u8,
    payload_tx: Option<mpsc::Sender<Bytes>>,
    latency: watch::Sender<Option<Duration>>,
    delivered: watch::Sender<u64>,
}

impl SessionEntry {
    fn show_delivered(&self) {
        let delivered = self.session.delivered();
        self.delivered
            .send_if_modified(|shown| std::mem::replace(shown, delivered) != delivered);
    }
}

struct Driver {
    socket: UdpSocket,
    config: ListenerConfig,
    accept_tx: mpsc::Sender<Connection>,
    cmd_tx: mpsc::Sender<DriverCommand>,
    cmd_rx: mpsc::Receiver<DriverCommand>,
    ad_rx: watch::Receiver<String>,
    sessions: HashMap<SocketAddr, SessionEntry>,
    last_session: u64,
    cookies: CookieJar,
    block_list: BlockList,
    stranger_block_list: BlockList,
    stranger_limiter: RateLimiter,
    ping_limiter: RateLimiter,
    session_limiter: RateLimiter,
    start: Instant,
    send_buf: BytesMut,
    tick_peers: Vec<SocketAddr>,
    tick_remove: Vec<SocketAddr>,
    tick_outgoing: Vec<(SocketAddr, Bytes)>,
}

impl Driver {
    fn new(
        socket: UdpSocket,
        config: ListenerConfig,
        accept_tx: mpsc::Sender<Connection>,
        cmd_tx: mpsc::Sender<DriverCommand>,
        cmd_rx: mpsc::Receiver<DriverCommand>,
        ad_rx: watch::Receiver<String>,
    ) -> Self {
        let start = Instant::now();
        let limiter = || RateLimiter::new(config.packet_limit, config.global_packet_limit);
        let stranger_limiter = limiter();
        let session_limiter = limiter().with_bursts(SESSION_BURST_WINDOWS);
        Self {
            socket,
            config,
            accept_tx,
            cmd_tx,
            cmd_rx,
            ad_rx,
            sessions: HashMap::new(),
            last_session: 0,
            cookies: CookieJar::new(0),
            block_list: BlockList::new(),
            stranger_block_list: BlockList::new(),
            stranger_limiter,
            ping_limiter: RateLimiter::new(PINGS_PER_WINDOW, DEFAULT_GLOBAL_PACKET_LIMIT),
            session_limiter,
            start,
            send_buf: BytesMut::with_capacity(MAX_UDP_PACKET_BYTES),
            tick_peers: Vec::new(),
            tick_remove: Vec::new(),
            tick_outgoing: Vec::new(),
        }
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn negotiated_mtu(&self, requested: u16) -> u16 {
        clamp_mtu(requested).min(clamp_mtu(self.config.max_mtu))
    }

    async fn run(mut self, mut shutdown_rx: oneshot::Receiver<()>) {
        let mut recv_buf = vec![0_u8; RECV_BUFFER_BYTES];
        let mut socket_errors = 0_u32;
        let tick_ms = self.config.tick_interval_ms.max(1);
        let mut ticker = tokio::time::interval(Duration::from_millis(tick_ms));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    self.shutdown_sessions().await;
                    break;
                }
                recv_res = self.socket.recv_from(&mut recv_buf) => {
                    match recv_res {
                        Ok((len, peer)) => {
                            socket_errors = 0;
                            let now_ms = self.now_ms();
                            self.handle_datagram(&recv_buf[..len], peer, now_ms).await;
                        }
                        Err(err) if is_transient_udp_error(&err) => {}
                        Err(err) => {
                            socket_errors += 1;
                            if socket_errors >= MAX_CONSECUTIVE_SOCKET_ERRORS {
                                tracing::error!(%err, "raknet socket failed, closing the listener");
                                self.shutdown_sessions().await;
                                break;
                            }
                            tracing::warn!(%err, "raknet socket error");
                            sleep(SOCKET_RETRY_DELAY).await;
                        }
                    }
                }
                cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = cmd else {
                        self.shutdown_sessions().await;
                        break;
                    };
                    let now_ms = self.now_ms();
                    self.handle_command(cmd, now_ms).await;
                }
                _ = ticker.tick() => {
                    let now_ms = self.now_ms();
                    self.tick_sessions(now_ms).await;
                }
            }
        }
    }

    async fn handle_datagram(&mut self, raw: &[u8], peer: SocketAddr, now_ms: u64) {
        let Some(&packet_id) = raw.first() else {
            return;
        };
        if self.block_list.is_blocked(peer.ip(), now_ms) {
            return;
        }
        let is_connected = self.sessions.contains_key(&peer);
        let (limiter, block_list) = if is_connected {
            (&mut self.session_limiter, &mut self.block_list)
        } else {
            if self.stranger_block_list.is_blocked(peer.ip(), now_ms) {
                return;
            }
            (&mut self.stranger_limiter, &mut self.stranger_block_list)
        };
        match limiter.admit(peer.ip(), now_ms) {
            Admission::Accept => {}
            Admission::Drop => return,
            Admission::Exceeded => {
                block_list.block(peer.ip(), now_ms, self.config.block_duration_ms);
                if is_connected {
                    tracing::warn!(%peer, "blocked an address that sends too many packets");
                }
                return;
            }
        }
        if raw.len() > MAX_UDP_PACKET_BYTES {
            return;
        }

        if packet_id == ID_UNCONNECTED_PING || packet_id == ID_UNCONNECTED_PING_OPEN {
            if packet_id == ID_UNCONNECTED_PING_OPEN
                && self.sessions.len() >= self.config.max_connections
            {
                return;
            }
            if self.ping_limiter.admit(peer.ip(), now_ms) != Admission::Accept {
                return;
            }
            if let Ok(OfflinePacket::UnconnectedPing { ping_time, .. }) =
                decode_offline(raw, self.config.enable_cookies)
            {
                let pong = OfflinePacket::UnconnectedPong {
                    ping_time,
                    server_guid: self.config.server_guid,
                    data: self.ad_rx.borrow().clone(),
                };
                self.send_offline(peer, &pong).await;
            }
            return;
        }

        if self.sessions.contains_key(&peer) {
            self.handle_existing_peer(raw, packet_id, peer, now_ms)
                .await;
            return;
        }

        self.handle_new_peer(raw, peer, now_ms).await;
    }

    async fn handle_existing_peer(
        &mut self,
        raw: &[u8],
        packet_id: u8,
        peer: SocketAddr,
        now_ms: u64,
    ) {
        if packet_id == ID_OPEN_CONNECTION_REQUEST_1 || packet_id == ID_OPEN_CONNECTION_REQUEST_2 {
            self.handle_offline_for_existing_peer(raw, peer, now_ms)
                .await;
            return;
        }

        let Some(entry) = self.sessions.get_mut(&peer) else {
            return;
        };
        let events = match entry
            .session
            .receive_datagram(Bytes::copy_from_slice(raw), now_ms)
        {
            Ok(events) => events,
            Err(err) => {
                let was_connected = entry.session.state() == SessionState::Connected;
                entry.strikes = entry.strikes.saturating_add(1);
                if entry.strikes >= MALFORMED_STRIKE_LIMIT {
                    entry.session.abort();
                }
                if entry.session.state() == SessionState::Disconnected {
                    if was_connected {
                        tracing::warn!(%peer, %err, "raknet connection closed, damaged data");
                    }
                    self.disconnect_and_remove(peer, now_ms).await;
                }
                return;
            }
        };

        entry.show_delivered();
        let mut remove_session = self.apply_session_events(peer, events);
        if !remove_session && let Some(entry) = self.sessions.get_mut(&peer) {
            let (outgoing, tick_events) = entry.session.tick(now_ms);
            for datagram in outgoing {
                let _ = self.socket.send_to(&datagram, peer).await;
            }
            if self.apply_session_events(peer, tick_events) {
                remove_session = true;
            }
        }
        if remove_session {
            self.disconnect_and_remove(peer, now_ms).await;
        }
    }

    async fn handle_offline_for_existing_peer(
        &mut self,
        raw: &[u8],
        peer: SocketAddr,
        now_ms: u64,
    ) {
        self.cookies.maybe_rotate(now_ms);
        let Ok(packet) = decode_offline(raw, self.config.enable_cookies) else {
            return;
        };
        let Some((state, mtu)) = self
            .sessions
            .get(&peer)
            .map(|entry| (entry.session.state(), entry.session.mtu()))
        else {
            return;
        };

        match packet {
            OfflinePacket::OpenConnectionRequest1 {
                protocol_version,
                mtu: req_mtu,
            } => {
                if protocol_version != RAKNET_PROTOCOL_VERSION {
                    let reply = OfflinePacket::IncompatibleProtocolVersion {
                        server_protocol: RAKNET_PROTOCOL_VERSION,
                        server_guid: self.config.server_guid,
                    };
                    self.send_offline(peer, &reply).await;
                    return;
                }
                if state == SessionState::Connected {
                    let reply = OfflinePacket::AlreadyConnected {
                        server_guid: self.config.server_guid,
                    };
                    self.send_offline(peer, &reply).await;
                    return;
                }
                let cookie = self.config.enable_cookies.then(|| self.cookies.issue(peer));
                let reply = OfflinePacket::OpenConnectionReply1 {
                    server_guid: self.config.server_guid,
                    cookie,
                    mtu: self.negotiated_mtu(req_mtu),
                };
                self.send_offline(peer, &reply).await;
            }
            OfflinePacket::OpenConnectionRequest2 { cookie, .. } => {
                if self.config.enable_cookies
                    && !cookie.is_some_and(|value| self.cookies.verify(peer, value))
                {
                    return;
                }
                if state == SessionState::Connected {
                    let reply = OfflinePacket::AlreadyConnected {
                        server_guid: self.config.server_guid,
                    };
                    self.send_offline(peer, &reply).await;
                    return;
                }
                let reply = OfflinePacket::OpenConnectionReply2 {
                    server_guid: self.config.server_guid,
                    client_address: peer,
                    mtu,
                    encryption_enabled: false,
                };
                self.send_offline(peer, &reply).await;
            }
            _ => {}
        }
    }

    async fn handle_new_peer(&mut self, raw: &[u8], peer: SocketAddr, now_ms: u64) {
        self.cookies.maybe_rotate(now_ms);
        let Ok(packet) = decode_offline(raw, self.config.enable_cookies) else {
            return;
        };

        match packet {
            OfflinePacket::OpenConnectionRequest1 {
                protocol_version,
                mtu,
            } => {
                if protocol_version != RAKNET_PROTOCOL_VERSION {
                    let reply = OfflinePacket::IncompatibleProtocolVersion {
                        server_protocol: RAKNET_PROTOCOL_VERSION,
                        server_guid: self.config.server_guid,
                    };
                    self.send_offline(peer, &reply).await;
                    return;
                }
                let cookie = self.config.enable_cookies.then(|| self.cookies.issue(peer));
                let reply = OfflinePacket::OpenConnectionReply1 {
                    server_guid: self.config.server_guid,
                    cookie,
                    mtu: self.negotiated_mtu(mtu),
                };
                self.send_offline(peer, &reply).await;
            }
            OfflinePacket::OpenConnectionRequest2 {
                cookie,
                mtu,
                client_guid,
                ..
            } => {
                if self.config.enable_cookies
                    && !cookie.is_some_and(|value| self.cookies.verify(peer, value))
                {
                    return;
                }
                if self.is_full_for(peer.ip()) {
                    let reply = OfflinePacket::NoFreeIncomingConnections {
                        server_guid: self.config.server_guid,
                    };
                    self.send_offline(peer, &reply).await;
                    return;
                }
                let final_mtu = self.negotiated_mtu(mtu);
                let session = Session::new(peer, final_mtu, now_ms);
                self.last_session += 1;
                self.sessions.insert(
                    peer,
                    SessionEntry {
                        id: self.last_session,
                        session,
                        client_guid,
                        created_at_ms: now_ms,
                        strikes: 0,
                        payload_tx: None,
                        latency: watch::Sender::new(None),
                        delivered: watch::Sender::new(0),
                    },
                );
                let reply = OfflinePacket::OpenConnectionReply2 {
                    server_guid: self.config.server_guid,
                    client_address: peer,
                    mtu: final_mtu,
                    encryption_enabled: false,
                };
                self.send_offline(peer, &reply).await;
            }
            _ => {}
        }
    }

    fn is_full_for(&self, ip: IpAddr) -> bool {
        let network = network_of(ip);
        let held = self
            .sessions
            .keys()
            .filter(|peer| network_of(peer.ip()) == network)
            .count();
        self.sessions.len() >= self.config.max_connections
            || held >= self.config.max_connections_per_ip
    }

    fn apply_session_events(&mut self, peer: SocketAddr, events: Vec<SessionEvent>) -> bool {
        let mut disconnect = false;
        for event in events {
            match event {
                SessionEvent::Connected => {
                    let Some(entry) = self.sessions.get_mut(&peer) else {
                        return true;
                    };
                    let queue_cap = self.config.session_queue.max(1);
                    let (payload_tx, payload_rx) = mpsc::channel(queue_cap);
                    let conn = Connection {
                        peer,
                        session: entry.id,
                        mtu: entry.session.mtu(),
                        client_guid: entry.client_guid,
                        recv_rx: payload_rx,
                        cmd_tx: self.cmd_tx.clone(),
                        latency: entry.latency.subscribe(),
                        delivered: entry.delivered.subscribe(),
                        closed: false,
                    };
                    if self.accept_tx.try_send(conn).is_ok() {
                        entry.payload_tx = Some(payload_tx);
                    } else {
                        disconnect = true;
                        break;
                    }
                }
                SessionEvent::Latency(millis) => {
                    if let Some(entry) = self.sessions.get(&peer) {
                        entry
                            .latency
                            .send_replace(Some(Duration::from_millis(millis)));
                    }
                }
                SessionEvent::Payload(data) => {
                    let Some(entry) = self.sessions.get(&peer) else {
                        return true;
                    };
                    if let Some(tx) = &entry.payload_tx
                        && let Err(err) = tx.try_send(data)
                    {
                        if matches!(err, mpsc::error::TrySendError::Full(_)) {
                            tracing::warn!(%peer, "raknet connection closed, too many unread messages");
                        }
                        disconnect = true;
                        break;
                    }
                }
                SessionEvent::Disconnected => {
                    disconnect = true;
                    break;
                }
            }
        }
        disconnect
    }

    async fn handle_command(&mut self, cmd: DriverCommand, now_ms: u64) {
        match cmd {
            DriverCommand::Send {
                peer,
                session,
                payload,
                reliability,
                order_channel,
            } => {
                let entry = self.sessions.get_mut(&peer);
                let Some(entry) = entry.filter(|entry| entry.id == session) else {
                    return;
                };
                let sent = entry.session.send(payload, reliability, order_channel);
                if let Err(err) = sent {
                    tracing::warn!(%peer, %err, "raknet connection closed, nothing more can be sent");
                    entry.session.abort();
                    self.disconnect_and_remove(peer, now_ms).await;
                    return;
                }
                entry.show_delivered();
                let (outgoing, events) = entry.session.tick(now_ms);
                for datagram in outgoing {
                    let _ = self.socket.send_to(&datagram, peer).await;
                }
                if self.apply_session_events(peer, events) {
                    self.disconnect_and_remove(peer, now_ms).await;
                }
            }
            DriverCommand::Disconnect { peer, session } => {
                let entry = self.sessions.get(&peer);
                if entry.is_some_and(|entry| entry.id == session) {
                    self.disconnect_and_remove(peer, now_ms).await;
                }
            }
        }
    }

    async fn tick_sessions(&mut self, now_ms: u64) {
        if self.sessions.is_empty() {
            return;
        }
        let handshake_timeout = self.config.handshake_timeout_ms;
        self.tick_peers.clear();
        self.tick_peers.extend(self.sessions.keys().copied());
        self.tick_remove.clear();
        self.tick_outgoing.clear();

        for index in 0..self.tick_peers.len() {
            let peer = self.tick_peers[index];
            let Some(entry) = self.sessions.get_mut(&peer) else {
                continue;
            };
            if entry.session.state() == SessionState::Connecting
                && now_ms.saturating_sub(entry.created_at_ms) >= handshake_timeout
            {
                self.tick_remove.push(peer);
                continue;
            }
            let was_connected = entry.session.state() == SessionState::Connected;
            let (outgoing, events) = entry.session.tick(now_ms);
            for datagram in outgoing {
                self.tick_outgoing.push((peer, datagram));
            }
            if events
                .iter()
                .any(|event| matches!(event, SessionEvent::Disconnected))
            {
                if was_connected {
                    tracing::info!(%peer, "raknet connection closed, the other side stopped answering");
                }
                self.tick_remove.push(peer);
            }
        }

        for (peer, datagram) in self.tick_outgoing.drain(..) {
            let _ = self.socket.send_to(&datagram, peer).await;
        }
        for peer in self.tick_remove.drain(..) {
            self.sessions.remove(&peer);
        }
    }

    async fn disconnect_and_remove(&mut self, peer: SocketAddr, now_ms: u64) {
        if let Some(mut entry) = self.sessions.remove(&peer) {
            entry.session.disconnect();
            let (outgoing, _) = entry.session.tick(now_ms);
            for datagram in outgoing {
                let _ = self.socket.send_to(&datagram, peer).await;
            }
        }
    }

    async fn shutdown_sessions(&mut self) {
        let now_ms = self.now_ms();
        let drained: Vec<(SocketAddr, SessionEntry)> = self.sessions.drain().collect();
        for (peer, mut entry) in drained {
            entry.session.disconnect();
            let (outgoing, _) = entry.session.tick(now_ms);
            for datagram in outgoing {
                let _ = self.socket.send_to(&datagram, peer).await;
            }
        }
    }

    async fn send_offline(&mut self, peer: SocketAddr, packet: &OfflinePacket) {
        self.send_buf.clear();
        if encode_offline(packet, &mut Writer::new(&mut self.send_buf)).is_ok() {
            let _ = self.socket.send_to(&self.send_buf, peer).await;
        }
    }
}

fn network_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => Ipv6Addr::from_bits(v6.to_bits() & IPV6_NETWORK_MASK).into(),
        v4 => v4,
    }
}

fn is_transient_udp_error(err: &std::io::Error) -> bool {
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
