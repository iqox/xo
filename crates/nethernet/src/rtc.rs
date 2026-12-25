use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use bytes::Bytes;
use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use thiserror::Error;

use crate::frame::{Channel, MAX_MESSAGE_BYTES, Reassembler, encode_segments};

pub const RELIABLE_LABEL: &str = "ReliableDataChannel";
pub const UNRELIABLE_LABEL: &str = "UnreliableDataChannel";
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const LATENCY_INTERVAL: Duration = Duration::from_secs(2);
pub const MAX_PENDING_MESSAGES: usize = 64;
pub const MAX_PENDING_BYTES: usize = MAX_MESSAGE_BYTES;
pub const MAX_OUTBOUND_FRAMES: usize = 1024;
pub const MAX_BUFFERED_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum RtcError {
    #[error("invalid local address {0}")]
    InvalidLocalAddress(SocketAddr),
    #[error("invalid sdp offer: {0}")]
    InvalidOffer(String),
    #[error("invalid datagram: {0}")]
    InvalidDatagram(String),
    #[error("webrtc stack failure: {0}")]
    Stack(String),
    #[error("data channels are not open")]
    NotOpen,
    #[error("outbound queue is full")]
    OutboundFull,
    #[error("invalid outbound payload")]
    InvalidPayload,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloseReason {
    HandshakeTimeout,
    IdleTimeout,
    UnexpectedChannel,
    InvalidFrame,
    PendingOverflow,
    ChannelClosed,
    IceDisconnected,
    WriteFailed,
    Terminated,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PeerEvent {
    Transmit {
        source: SocketAddr,
        destination: SocketAddr,
        data: Vec<u8>,
    },
    Opened,
    Message(Bytes),
    Latency(Duration),
    Delivered(u64),
    Closed(CloseReason),
    Wake(Instant),
}

pub struct PeerSession {
    rtc: Rtc,
    reliable: Option<ChannelId>,
    unreliable: Option<ChannelId>,
    reliable_reassembler: Reassembler,
    unreliable_reassembler: Reassembler,
    pending: VecDeque<Bytes>,
    outbound: VecDeque<Bytes>,
    queued_bytes: u64,
    written_bytes: u64,
    undelivered: VecDeque<u64>,
    delivered: u64,
    opened: bool,
    closed: bool,
    started_at: Instant,
    last_activity: Instant,
}

impl PeerSession {
    pub fn accept_offer(
        offer_sdp: &str,
        local_addresses: &[SocketAddr],
        now: Instant,
    ) -> Result<(Self, String), RtcError> {
        Self::accept_offer_with_public(offer_sdp, local_addresses, None, now)
    }

    pub fn accept_offer_with_public(
        offer_sdp: &str,
        local_addresses: &[SocketAddr],
        public_address: Option<IpAddr>,
        now: Instant,
    ) -> Result<(Self, String), RtcError> {
        let offer = SdpOffer::from_sdp_string(offer_sdp)
            .map_err(|err| RtcError::InvalidOffer(format!("{:?}", err.to_string())))?;
        let mut rtc = RtcConfig::new()
            .set_sctp_max_buffered_amount(MAX_BUFFERED_BYTES)
            .set_stats_interval(Some(LATENCY_INTERVAL))
            .build(now);
        for &address in local_addresses {
            let candidate = Candidate::host(address, Protocol::Udp)
                .map_err(|_| RtcError::InvalidLocalAddress(address))?;
            rtc.add_local_candidate(candidate);
            if let Some(public_ip) = public_address
                && public_ip != address.ip()
                && public_ip.is_ipv4() == address.is_ipv4()
            {
                let public = SocketAddr::new(public_ip, address.port());
                let reflexive = Candidate::server_reflexive(public, address, Protocol::Udp)
                    .map_err(|_| RtcError::InvalidLocalAddress(public))?;
                rtc.add_local_candidate(reflexive);
            }
        }
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|err| RtcError::InvalidOffer(format!("{:?}", err.to_string())))?;
        let session = Self {
            rtc,
            reliable: None,
            unreliable: None,
            reliable_reassembler: Reassembler::new(),
            unreliable_reassembler: Reassembler::new(),
            pending: VecDeque::new(),
            outbound: VecDeque::new(),
            queued_bytes: 0,
            written_bytes: 0,
            undelivered: VecDeque::new(),
            delivered: 0,
            opened: false,
            closed: false,
            started_at: now,
            last_activity: now,
        };
        Ok((session, answer.to_sdp_string()))
    }

    pub fn receive(
        &mut self,
        now: Instant,
        source: SocketAddr,
        destination: SocketAddr,
        datagram: &[u8],
    ) -> Result<(), RtcError> {
        let receive = Receive::new(Protocol::Udp, source, destination, datagram)
            .map_err(|err| RtcError::InvalidDatagram(format!("{:?}", err.to_string())))?;
        let input = Input::Receive(now, receive);
        if !self.rtc.accepts(&input) {
            return Ok(());
        }
        self.last_activity = now;
        self.rtc
            .handle_input(input)
            .map_err(|err| RtcError::Stack(format!("{:?}", err.to_string())))
    }

    pub fn send(&mut self, payload: &[u8]) -> Result<(), RtcError> {
        if !self.opened || self.closed {
            return Err(RtcError::NotOpen);
        }
        let mut frames = Vec::new();
        encode_segments(payload, Channel::Reliable, &mut frames)
            .map_err(|_| RtcError::InvalidPayload)?;
        if self.outbound.len() + frames.len() > MAX_OUTBOUND_FRAMES {
            return Err(RtcError::OutboundFull);
        }
        self.queued_bytes += frames.iter().map(|frame| frame.len() as u64).sum::<u64>();
        self.undelivered.push_back(self.queued_bytes);
        self.outbound.extend(frames);
        Ok(())
    }

    pub fn advance(&mut self, now: Instant, out: &mut Vec<PeerEvent>) {
        if self.closed {
            return;
        }
        if let Some(reason) = self.expired(now) {
            self.close(reason, out);
            return;
        }
        if self.rtc.handle_input(Input::Timeout(now)).is_err() {
            self.close(CloseReason::Terminated, out);
            return;
        }
        if self.flush_outbound().is_err() {
            self.close(CloseReason::WriteFailed, out);
            return;
        }
        self.drain(out);
        self.count_delivered(out);
    }

    fn expired(&self, now: Instant) -> Option<CloseReason> {
        if !self.opened && now >= self.started_at + HANDSHAKE_TIMEOUT {
            return Some(CloseReason::HandshakeTimeout);
        }
        (self.opened && now >= self.last_activity + IDLE_TIMEOUT)
            .then_some(CloseReason::IdleTimeout)
    }

    fn close(&mut self, reason: CloseReason, out: &mut Vec<PeerEvent>) {
        self.closed = true;
        out.push(PeerEvent::Closed(reason));
    }

    fn drain(&mut self, out: &mut Vec<PeerEvent>) {
        while self.rtc.is_alive() {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(at)) => {
                    out.push(PeerEvent::Wake(at));
                    return;
                }
                Ok(Output::Transmit(transmit)) => out.push(PeerEvent::Transmit {
                    source: transmit.source,
                    destination: transmit.destination,
                    data: transmit.contents.to_vec(),
                }),
                Ok(Output::Event(event)) => {
                    if let Err(reason) = self.handle_event(event, out) {
                        self.close(reason, out);
                        return;
                    }
                }
                Err(_) => {
                    self.close(CloseReason::Terminated, out);
                    return;
                }
            }
        }
        self.close(CloseReason::Terminated, out);
    }

    fn handle_event(&mut self, event: Event, out: &mut Vec<PeerEvent>) -> Result<(), CloseReason> {
        match event {
            Event::ChannelOpen(id, label) => {
                match label.as_str() {
                    RELIABLE_LABEL if self.reliable.is_none() => self.reliable = Some(id),
                    UNRELIABLE_LABEL if self.unreliable.is_none() => self.unreliable = Some(id),
                    _ => return Err(CloseReason::UnexpectedChannel),
                }
                if self.reliable.is_some() && self.unreliable.is_some() && !self.opened {
                    self.opened = true;
                    out.push(PeerEvent::Opened);
                    out.extend(self.pending.drain(..).map(PeerEvent::Message));
                }
            }
            Event::ChannelData(data) => {
                if Some(data.id) == self.reliable {
                    let message = self
                        .reliable_reassembler
                        .push(Channel::Reliable, &data.data)
                        .map_err(|_| CloseReason::InvalidFrame)?;
                    if let Some(message) = message {
                        if self.opened {
                            out.push(PeerEvent::Message(message));
                        } else if self.has_room_for(&message) {
                            self.pending.push_back(message);
                        } else {
                            return Err(CloseReason::PendingOverflow);
                        }
                    }
                } else if Some(data.id) == self.unreliable {
                    self.unreliable_reassembler
                        .push(Channel::Unreliable, &data.data)
                        .map_err(|_| CloseReason::InvalidFrame)?;
                }
            }
            Event::PeerStats(stats) if self.opened => {
                let measured = stats
                    .selected_candidate_pair
                    .and_then(|pair| pair.current_round_trip_time);
                out.extend(measured.map(PeerEvent::Latency));
            }
            Event::ChannelClose(id) if Some(id) == self.reliable || Some(id) == self.unreliable => {
                return Err(CloseReason::ChannelClosed);
            }
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) if self.opened => {
                return Err(CloseReason::IceDisconnected);
            }
            Event::Closed => return Err(CloseReason::Terminated),
            _ => {}
        }
        Ok(())
    }

    fn has_room_for(&self, message: &Bytes) -> bool {
        let held: usize = self.pending.iter().map(Bytes::len).sum();
        self.pending.len() < MAX_PENDING_MESSAGES && held + message.len() <= MAX_PENDING_BYTES
    }

    fn count_delivered(&mut self, out: &mut Vec<PeerEvent>) {
        let channel = self.reliable.and_then(|id| self.rtc.channel(id));
        let Some(mut channel) = channel else {
            return;
        };
        let received = self
            .written_bytes
            .saturating_sub(channel.buffered_amount() as u64);
        let before = self.delivered;
        while self
            .undelivered
            .pop_front_if(|end| *end <= received)
            .is_some()
        {
            self.delivered += 1;
        }
        if self.delivered != before {
            out.push(PeerEvent::Delivered(self.delivered));
        }
    }

    fn flush_outbound(&mut self) -> Result<(), RtcError> {
        let Some(id) = self.reliable else {
            return Ok(());
        };
        while let Some(frame) = self.outbound.front() {
            let Some(mut channel) = self.rtc.channel(id) else {
                return Err(RtcError::NotOpen);
            };
            match channel.write(true, frame) {
                Ok(true) => {
                    self.written_bytes += frame.len() as u64;
                    self.outbound.pop_front();
                }
                Ok(false) => break,
                Err(err) => return Err(RtcError::Stack(format!("{:?}", err.to_string()))),
            }
        }
        Ok(())
    }
}
