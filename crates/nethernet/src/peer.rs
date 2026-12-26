use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use bytes::Bytes;
use thiserror::Error;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use tokio::time::sleep_until;

use crate::identity::ClientIdentity;
use crate::rtc::{PeerEvent, PeerSession};

pub const MAX_PEERS: usize = 256;
pub const PEER_QUEUE: usize = 256;

const MAX_DATAGRAM_BYTES: usize = 2048;
const IPV6_NETWORK_MASK: u128 = u128::MAX << 64;

#[derive(Debug, Error, Clone, Copy, Eq, PartialEq)]
#[error("nethernet peer is closed")]
pub struct PeerClosed;

pub struct NetherNetConnection {
    peer: SocketAddr,
    identity: Option<ClientIdentity>,
    expected_nonce: Option<String>,
    inbound: mpsc::Receiver<Bytes>,
    outbound: mpsc::Sender<Bytes>,
    latency: watch::Receiver<Option<Duration>>,
    delivered: watch::Receiver<u64>,
}

impl NetherNetConnection {
    #[must_use]
    pub const fn peer(&self) -> SocketAddr {
        self.peer
    }

    #[must_use]
    pub const fn identity(&self) -> Option<&ClientIdentity> {
        self.identity.as_ref()
    }

    #[must_use]
    pub fn expected_nonce(&self) -> Option<&str> {
        self.expected_nonce.as_deref()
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
        self.inbound.recv().await
    }

    pub async fn send(&self, payload: Bytes) -> Result<(), PeerClosed> {
        self.outbound.send(payload).await.map_err(|_| PeerClosed)
    }
}

pub(crate) struct PeerLink {
    pub socket: UdpSocket,
    pub local: SocketAddr,
    pub session: PeerSession,
    pub peer: SocketAddr,
    pub identity: Option<ClientIdentity>,
    pub expected_nonce: Option<String>,
    pub accept: mpsc::Sender<NetherNetConnection>,
    pub slot: PeerSlot,
}

pub(crate) struct PeerSlot {
    network: IpAddr,
    released: mpsc::Sender<IpAddr>,
}

impl Drop for PeerSlot {
    fn drop(&mut self) {
        let _ = self.released.try_send(self.network);
    }
}

pub(crate) struct PeerSlots {
    held: HashMap<IpAddr, usize>,
    max_per_ip: usize,
    released: mpsc::Sender<IpAddr>,
}

impl PeerSlots {
    pub(crate) fn new(max_per_ip: usize) -> (Self, mpsc::Receiver<IpAddr>) {
        let (released, releases) = mpsc::channel(MAX_PEERS);
        let slots = Self {
            held: HashMap::new(),
            max_per_ip,
            released,
        };
        (slots, releases)
    }

    pub(crate) fn take(&mut self, ip: IpAddr) -> Option<PeerSlot> {
        let network = network_of(ip);
        let held = self.held.get(&network).copied().unwrap_or(0);
        if held >= self.max_per_ip || self.held.values().sum::<usize>() >= MAX_PEERS {
            return None;
        }
        self.held.insert(network, held + 1);
        Some(PeerSlot {
            network,
            released: self.released.clone(),
        })
    }

    pub(crate) fn release(&mut self, network: IpAddr) {
        release(&mut self.held, network);
    }
}

pub(crate) fn release(held: &mut HashMap<IpAddr, usize>, ip: IpAddr) {
    if let Some(count) = held.get_mut(&ip) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            held.remove(&ip);
        }
    }
}

pub(crate) fn network_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => Ipv6Addr::from_bits(v6.to_bits() & IPV6_NETWORK_MASK).into(),
        v4 => v4,
    }
}

struct Channels {
    inbound: mpsc::Sender<Bytes>,
    outbound: mpsc::Receiver<Bytes>,
}

pub(crate) async fn drive(link: PeerLink) {
    let PeerLink {
        socket,
        local,
        mut session,
        peer,
        mut identity,
        mut expected_nonce,
        accept,
        slot: _slot,
    } = link;
    let mut events = Vec::new();
    let mut buf = vec![0_u8; MAX_DATAGRAM_BYTES];
    let mut channels: Option<Channels> = None;
    let latency = watch::Sender::new(None);
    let delivered = watch::Sender::new(0);
    let mut wake = Instant::now();
    let mut datagrams: u64 = 0;

    loop {
        session.advance(Instant::now(), &mut events);
        for event in events.drain(..) {
            match event {
                PeerEvent::Transmit {
                    destination, data, ..
                } => {
                    let _ = socket.send_to(&data, destination).await;
                }
                PeerEvent::Opened => {
                    let (inbound_tx, inbound_rx) = mpsc::channel(PEER_QUEUE);
                    let (outbound_tx, outbound_rx) = mpsc::channel(PEER_QUEUE);
                    let connection = NetherNetConnection {
                        peer,
                        identity: identity.take(),
                        expected_nonce: expected_nonce.take(),
                        inbound: inbound_rx,
                        outbound: outbound_tx,
                        latency: latency.subscribe(),
                        delivered: delivered.subscribe(),
                    };
                    tracing::info!(%peer, "nethernet data channels open");
                    if accept.try_send(connection).is_err() {
                        tracing::warn!(%peer, "nethernet peer closed, too many are waiting to join");
                        return;
                    }
                    channels = Some(Channels {
                        inbound: inbound_tx,
                        outbound: outbound_rx,
                    });
                }
                PeerEvent::Message(message) => {
                    let Some(open) = &channels else {
                        return;
                    };
                    if let Err(err) = open.inbound.try_send(message) {
                        if matches!(err, mpsc::error::TrySendError::Full(_)) {
                            tracing::warn!(%peer, "nethernet peer closed, too many unread messages");
                        }
                        return;
                    }
                }
                PeerEvent::Latency(measured) => {
                    latency.send_replace(Some(measured));
                }
                PeerEvent::Delivered(messages) => {
                    delivered.send_replace(messages);
                }
                PeerEvent::Closed(reason) => {
                    tracing::info!(%peer, ?reason, datagrams, "nethernet peer closed");
                    return;
                }
                PeerEvent::Wake(at) => wake = at,
            }
        }

        tokio::select! {
            received = socket.recv_from(&mut buf) => {
                if let Ok((len, source)) = received {
                    datagrams += 1;
                    if let Err(err) = session.receive(Instant::now(), source, local, &buf[..len]) {
                        tracing::debug!(%peer, %source, %err, "nethernet datagram rejected");
                    }
                }
            }
            outgoing = next_outbound(&mut channels) => {
                let Some(payload) = outgoing else {
                    flush(&mut session, &socket, &mut events).await;
                    return;
                };
                if let Err(err) = session.send(&payload) {
                    tracing::warn!(%peer, %err, "nethernet peer closed, nothing more can be sent");
                    return;
                }
            }
            () = sleep_until(tokio::time::Instant::from_std(wake)) => {}
        }
    }
}

async fn next_outbound(channels: &mut Option<Channels>) -> Option<Bytes> {
    match channels {
        Some(open) => open.outbound.recv().await,
        None => std::future::pending().await,
    }
}

async fn flush(session: &mut PeerSession, socket: &UdpSocket, events: &mut Vec<PeerEvent>) {
    events.clear();
    session.advance(Instant::now(), events);
    for event in events.drain(..) {
        if let PeerEvent::Transmit {
            destination, data, ..
        } = event
        {
            let _ = socket.send_to(&data, destination).await;
        }
    }
}
