use std::collections::HashMap;
use std::fmt::Display;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use xo_protocol::{AuthError, LoginVerifier, OidcTokenVerifier};

use crate::http::{Parsed, ServerStatus, SignalingRequest, encode_response, parse_request};
use crate::identity::{
    IdentityError, ServerIdentity, verify_client_assertion, verify_self_signed_assertion,
};
use crate::peer::{NetherNetConnection, PeerLink, PeerSlot, PeerSlots, drive, network_of, release};
use crate::rtc::PeerSession;
use crate::sdp::parse_offer;

pub const MAX_SIGNALING_CONNECTIONS: usize = 256;
pub const SIGNALING_TIMEOUT: Duration = Duration::from_secs(10);

const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(50);
const READ_CHUNK_BYTES: usize = 4096;
const CONTENT_JSON: &str = "application/json";
const CONTENT_SDP: &str = "application/sdp";
const CONTENT_TEXT: &str = "text/plain";

pub struct Signaling<V> {
    pub status: watch::Receiver<ServerStatus>,
    pub verifier: Arc<LoginVerifier<V>>,
    pub identity: Arc<ServerIdentity>,
    pub require_identity: bool,
    pub max_connections_per_ip: usize,
    pub listen_address: Option<IpAddr>,
    pub public_address: Option<IpAddr>,
    pub peer_ports: Option<RangeInclusive<u16>>,
    pub accept: mpsc::Sender<NetherNetConnection>,
}

impl<V> Clone for Signaling<V> {
    fn clone(&self) -> Self {
        Self {
            status: self.status.clone(),
            verifier: Arc::clone(&self.verifier),
            identity: Arc::clone(&self.identity),
            require_identity: self.require_identity,
            max_connections_per_ip: self.max_connections_per_ip,
            listen_address: self.listen_address,
            public_address: self.public_address,
            peer_ports: self.peer_ports.clone(),
            accept: self.accept.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Route {
    Internet,
    Lan,
}

pub(crate) struct SlotRequest {
    pub(crate) ip: IpAddr,
    pub(crate) grant: oneshot::Sender<PeerSlot>,
}

pub(crate) struct Shared<V> {
    pub(crate) signaling: Signaling<V>,
    pub(crate) slots: mpsc::Sender<SlotRequest>,
}

pub async fn bind(addr: SocketAddr) -> io::Result<TcpListener> {
    TcpListener::bind(addr).await
}

pub async fn serve<V>(listener: TcpListener, signaling: Signaling<V>)
where
    V: OidcTokenVerifier + Send + Sync + 'static,
{
    let (slot_tx, mut slot_requests) = mpsc::channel::<SlotRequest>(MAX_SIGNALING_CONNECTIONS);
    let max_connections_per_ip = signaling.max_connections_per_ip;
    let (mut slots, mut slot_releases) = PeerSlots::new(max_connections_per_ip);
    let shared = Arc::new(Shared {
        signaling,
        slots: slot_tx,
    });
    let mut connections = JoinSet::new();
    let mut per_ip: HashMap<IpAddr, usize> = HashMap::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else {
                    sleep(ACCEPT_RETRY_DELAY).await;
                    continue;
                };
                let ip = network_of(peer.ip());
                let held = per_ip.get(&ip).copied().unwrap_or(0);
                if connections.len() < MAX_SIGNALING_CONNECTIONS
                    && held < max_connections_per_ip
                {
                    per_ip.insert(ip, held + 1);
                    connections.spawn(answer(stream, peer, Arc::clone(&shared)));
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
            Some(finished) = connections.join_next(), if !connections.is_empty() => {
                if let Ok(ip) = finished {
                    release(&mut per_ip, ip);
                }
            }
        }
    }
}

async fn answer<V>(mut stream: TcpStream, peer: SocketAddr, shared: Arc<Shared<V>>) -> IpAddr
where
    V: OidcTokenVerifier + Send + Sync + 'static,
{
    let _ = timeout(SIGNALING_TIMEOUT, exchange(&mut stream, peer, &shared)).await;
    network_of(peer.ip())
}

async fn exchange<V>(stream: &mut TcpStream, peer: SocketAddr, shared: &Shared<V>)
where
    V: OidcTokenVerifier + Send + Sync + 'static,
{
    let mut buf = Vec::new();
    let mut chunk = [0_u8; READ_CHUNK_BYTES];
    loop {
        let response = match parse_request(&buf) {
            Ok(Parsed::NeedMore) => match stream.read(&mut chunk).await {
                Ok(read) if read > 0 => {
                    buf.extend_from_slice(&chunk[..read]);
                    continue;
                }
                _ => return,
            },
            Ok(Parsed::TlsHandshake) => return,
            Ok(Parsed::Request {
                request: SignalingRequest::Ping,
                ..
            }) => {
                let body = shared.signaling.status.borrow().to_json();
                encode_response(200, CONTENT_JSON, &body)
            }
            Ok(Parsed::Request {
                request: SignalingRequest::Offer { sdp, .. },
                ..
            }) => {
                let local_ip = match stream.local_addr() {
                    Ok(local) => local.ip().to_canonical(),
                    Err(_) => return,
                };
                match negotiate(&sdp, local_ip, peer, Route::Internet, shared).await {
                    Ok(answer) => encode_response(200, CONTENT_SDP, answer.as_bytes()),
                    Err(status) => encode_response(status, CONTENT_TEXT, b""),
                }
            }
            Err(err) => encode_response(err.status(), CONTENT_TEXT, b""),
        };
        let _ = stream.write_all(&response).await;
        let _ = stream.shutdown().await;
        return;
    }
}

pub(crate) async fn negotiate<V>(
    sdp: &[u8],
    local_ip: IpAddr,
    peer: SocketAddr,
    route: Route,
    shared: &Shared<V>,
) -> Result<String, u16>
where
    V: OidcTokenVerifier + Send + Sync + 'static,
{
    let signaling = &shared.signaling;
    tracing::info!(%peer, bytes = sdp.len(), "nethernet offer received");
    let offer = parse_offer(sdp).map_err(|err| refuse(peer, 400, "invalid offer", err))?;
    let now = unix_now();
    let mut expected_nonce = None;
    let identity = match verify_client_assertion(&offer, &signaling.verifier, now) {
        Ok(identity) => Some(identity),
        Err(_) if offer.identity.is_none() && route == Route::Lan => {
            expected_nonce = Some(signaling.status.borrow().nonce.clone());
            None
        }
        Err(_) if offer.identity.is_none() && !signaling.require_identity => None,
        Err(IdentityError::Token(AuthError::UnsupportedAlgorithm))
            if !signaling.require_identity =>
        {
            let identity = verify_self_signed_assertion(&offer, now)
                .map_err(|err| refuse(peer, 403, "self signed identity rejected", err))?;
            Some(identity)
        }
        Err(err) => return Err(refuse(peer, 403, "identity rejected", err)),
    };
    let slot = reserve(peer.ip(), &shared.slots)
        .await
        .map_err(|err| refuse(peer, 503, "peer limit reached", err))?;
    let socket = bind_peer_socket(
        local_ip,
        &offer.host_addresses,
        signaling.listen_address,
        signaling.peer_ports.as_ref(),
    )
    .await
    .map_err(|err| match err {
        BindFailure::PortsExhausted(err) => refuse(peer, 503, "no free peer ports", err),
        BindFailure::Other(err) => refuse(peer, 500, "udp bind failed", err),
    })?;
    let local = socket
        .local_addr()
        .map_err(|err| refuse(peer, 500, "udp bind failed", err))?;
    let (session, answer) = PeerSession::accept_offer_with_public(
        &offer.sanitized_sdp,
        &[local],
        signaling.public_address,
        Instant::now(),
    )
    .map_err(|err| refuse(peer, 400, "webrtc rejected the offer", err))?;
    let signed = signaling
        .identity
        .sign_answer(&answer, now)
        .map_err(|err| refuse(peer, 500, "answer signing failed", err))?;
    tracing::info!(%peer, %local, "nethernet offer answered");
    tracing::debug!(offer = ?offer.sanitized_sdp, answer = ?signed, "nethernet negotiation");
    tokio::spawn(drive(PeerLink {
        socket,
        local,
        session,
        peer,
        identity,
        expected_nonce,
        accept: signaling.accept.clone(),
        slot,
    }));
    Ok(signed)
}

async fn reserve(
    ip: IpAddr,
    slots: &mpsc::Sender<SlotRequest>,
) -> Result<PeerSlot, oneshot::error::RecvError> {
    let (grant, granted) = oneshot::channel();
    let _ = slots.send(SlotRequest { ip, grant }).await;
    granted.await
}

enum BindFailure {
    PortsExhausted(io::Error),
    Other(io::Error),
}

async fn bind_peer_socket(
    local_ip: IpAddr,
    client_hosts: &[IpAddr],
    listen_address: Option<IpAddr>,
    peer_ports: Option<&RangeInclusive<u16>>,
) -> Result<UdpSocket, BindFailure> {
    let fallback = listen_address.unwrap_or(local_ip);
    let preferred = listen_address.unwrap_or_else(|| candidate_ip(local_ip, client_hosts));
    let Some(range) = peer_ports else {
        return match UdpSocket::bind(SocketAddr::new(preferred, 0)).await {
            Ok(socket) => Ok(socket),
            Err(_) if preferred != fallback => UdpSocket::bind(SocketAddr::new(fallback, 0))
                .await
                .map_err(BindFailure::Other),
            Err(err) => Err(BindFailure::Other(err)),
        };
    };

    let mut ip = preferred;
    let mut last_error = None;
    let start = (*range.start()).max(1);
    for port in start..=*range.end() {
        match UdpSocket::bind(SocketAddr::new(ip, port)).await {
            Ok(socket) => return Ok(socket),
            Err(err) if ip != fallback && is_unusable_address(&err) => {
                ip = fallback;
                match UdpSocket::bind(SocketAddr::new(ip, port)).await {
                    Ok(socket) => return Ok(socket),
                    Err(err) if is_unusable_address(&err) => return Err(BindFailure::Other(err)),
                    Err(err) => last_error = Some(err),
                }
            }
            Err(err) if is_unusable_address(&err) => return Err(BindFailure::Other(err)),
            Err(err) => last_error = Some(err),
        }
    }
    Err(BindFailure::PortsExhausted(last_error.unwrap_or_else(
        || io::Error::new(io::ErrorKind::AddrInUse, "no free peer ports"),
    )))
}

fn is_unusable_address(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::AddrNotAvailable | io::ErrorKind::InvalidInput
    )
}

fn candidate_ip(local_ip: IpAddr, client_hosts: &[IpAddr]) -> IpAddr {
    if !local_ip.is_loopback() {
        return local_ip;
    }
    client_hosts
        .iter()
        .copied()
        .find(|host| {
            host.is_ipv4() == local_ip.is_ipv4()
                && !host.is_loopback()
                && !host.is_unspecified()
                && !host.is_multicast()
                && !matches!(host, IpAddr::V4(v4) if v4.is_broadcast())
        })
        .unwrap_or(local_ip)
}

fn refuse(peer: SocketAddr, status: u16, reason: &str, err: impl Display) -> u16 {
    tracing::warn!(%peer, status, reason, %err, "nethernet offer refused");
    status
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}
