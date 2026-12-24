use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::SocketAddr;

use bytes::{Bytes, BytesMut};
use xo_binary::Writer;

use crate::ack::{AckKind, decode_ack, encode_ack};
use crate::connected::{
    ConnectedPacket, decode_connected, default_system_addresses, encode_connected,
};
use crate::error::RakNetError;
use crate::frame::{
    DATAGRAM_DEFAULT_FLAGS, DATAGRAM_HEADER_LEN, DATAGRAM_VALID_FLAG, Datagram, Frame,
    MAX_FRAMES_PER_DATAGRAM, MAX_ORDER_CHANNELS, Reliability, SplitHeader, decode_datagram,
    encode_datagram, split_payload,
};
use crate::offline::{UDP_HEADER_OVERHEAD, clamp_mtu};
use crate::reassembly::{MAX_REASSEMBLED_BYTES, Reassembler};
use crate::seq::Seq24;

pub const MAX_DATAGRAM_WINDOW: usize = 2_048;
pub const MAX_RELIABLE_WINDOW: usize = 2_048;
pub const MAX_ORDER_WINDOW: usize = 512;
pub const MAX_ORDER_PENDING_BYTES: usize = 2 * MAX_REASSEMBLED_BYTES;
pub const MAX_RESEND_QUEUE: usize = 2_048;
pub const MAX_OUTBOUND_FRAMES: usize = 4_096;
pub const MAX_SPLITS_IN_FLIGHT: usize = 256;
pub const MIN_CWND: usize = 16;
pub const INITIAL_CWND: usize = 32;
pub const MAX_CWND: usize = 512;
pub const MIN_RTO_MS: u64 = 100;
pub const MAX_RTO_MS: u64 = 2_000;
pub const NACK_DELAY_MS: u64 = 15;
pub const IDLE_TIMEOUT_MS: u64 = 10_000;
pub const UNANSWERED_TIMEOUT_MS: u64 = 30_000;
pub const PING_INTERVAL_MS: u64 = 2_000;
pub const PING_TIMEOUT_MS: u64 = 10_000;

const MIN_RTO_MARGIN_MS: u64 = 100;
const SLOW_START_THRESHOLD: usize = 128;
const MAX_EARLIER_SENDS: usize = 8;
const ID_DETECT_LOST_CONNECTIONS: u8 = 0x04;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum SessionState {
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum SessionEvent {
    Connected,
    Latency(u64),
    Payload(Bytes),
    Disconnected,
}

struct RttEstimator {
    srtt_ms: u64,
    rttvar_ms: u64,
    initialized: bool,
}

impl RttEstimator {
    const fn new() -> Self {
        Self {
            srtt_ms: 100,
            rttvar_ms: 100,
            initialized: false,
        }
    }

    fn sample(&mut self, rtt_ms: u64) {
        let measured = rtt_ms.max(1);
        if !self.initialized {
            self.srtt_ms = measured;
            self.rttvar_ms = (measured / 2).max(10);
            self.initialized = true;
            return;
        }
        let delta = self.srtt_ms.abs_diff(measured);
        self.rttvar_ms = (3 * self.rttvar_ms + delta) / 4;
        self.srtt_ms = (7 * self.srtt_ms + measured) / 8;
    }

    const fn rto_ms(&self) -> u64 {
        let spread = 4 * self.rttvar_ms;
        let raw = if spread < MIN_RTO_MARGIN_MS {
            self.srtt_ms + MIN_RTO_MARGIN_MS
        } else {
            self.srtt_ms + spread
        };
        if raw < MIN_RTO_MS {
            MIN_RTO_MS
        } else if raw > MAX_RTO_MS {
            MAX_RTO_MS
        } else {
            raw
        }
    }
}

struct CongestionWindow {
    cwnd: usize,
    ack_progress: usize,
    recovery_until: Option<Seq24>,
}

impl CongestionWindow {
    const fn new() -> Self {
        Self {
            cwnd: INITIAL_CWND,
            ack_progress: 0,
            recovery_until: None,
        }
    }

    const fn limit(&self) -> usize {
        self.cwnd
    }

    fn on_ack(&mut self, seq: Seq24) {
        if self
            .recovery_until
            .is_some_and(|until| !seq.is_before(until))
        {
            self.recovery_until = None;
        }
        if self.cwnd >= MAX_CWND {
            return;
        }
        if self.cwnd < SLOW_START_THRESHOLD {
            self.cwnd = (self.cwnd + 1).min(MAX_CWND);
        } else {
            self.ack_progress += 1;
            if self.ack_progress >= self.cwnd {
                self.ack_progress = 0;
                self.cwnd = (self.cwnd + 1).min(MAX_CWND);
            }
        }
    }

    fn on_loss(&mut self, lost: Seq24, next_sent: Seq24) {
        if self
            .recovery_until
            .is_some_and(|until| lost.is_before(until))
        {
            return;
        }
        self.recovery_until = Some(next_sent);
        self.cwnd = (self.cwnd / 2).max(MIN_CWND);
        self.ack_progress = 0;
    }
}

struct DatagramWindow {
    lowest: Seq24,
    received: BTreeSet<u32>,
    arrivals: VecDeque<(u64, Seq24)>,
    asked: BTreeSet<u32>,
    asked_order: VecDeque<u32>,
}

impl DatagramWindow {
    const fn new() -> Self {
        Self {
            lowest: Seq24::new(0),
            received: BTreeSet::new(),
            arrivals: VecDeque::new(),
            asked: BTreeSet::new(),
            asked_order: VecDeque::new(),
        }
    }

    fn record(&mut self, seq: Seq24, now_ms: u64) -> Result<bool, RakNetError> {
        let diff = seq.wrapping_sub(self.lowest);
        if diff < 0 {
            return Ok(self.asked.remove(&seq.raw()));
        }
        if diff as usize >= MAX_DATAGRAM_WINDOW {
            return Err(RakNetError::WindowLimitExceeded {
                max: MAX_DATAGRAM_WINDOW,
            });
        }
        if !self.received.insert(seq.raw()) {
            return Ok(false);
        }
        self.advance();
        if self.received.is_empty() {
            self.arrivals.clear();
        } else {
            self.arrivals.push_back((now_ms, seq));
        }
        Ok(true)
    }

    fn advance(&mut self) {
        while self.received.remove(&self.lowest.raw()) {
            self.lowest = self.lowest.next();
        }
    }

    fn ask(&mut self, seq: Seq24) {
        self.asked.insert(seq.raw());
        self.asked_order.push_back(seq.raw());
        if self.asked_order.len() > MAX_DATAGRAM_WINDOW
            && let Some(oldest) = self.asked_order.pop_front()
        {
            self.asked.remove(&oldest);
        }
    }

    fn collect_missing(&mut self, now_ms: u64, out: &mut Vec<Seq24>) {
        out.clear();
        let is_due = |arrival: &mut (u64, Seq24)| now_ms.saturating_sub(arrival.0) >= NACK_DELAY_MS;
        while let Some((_, arrived)) = self.arrivals.pop_front_if(is_due) {
            while self.lowest.is_before(arrived) {
                if !self.received.remove(&self.lowest.raw()) {
                    out.push(self.lowest);
                    self.ask(self.lowest);
                }
                self.lowest = self.lowest.next();
            }
            self.advance();
        }
    }
}

struct ReliableWindow {
    lowest: Seq24,
    seen: BTreeSet<u32>,
}

impl ReliableWindow {
    const fn new() -> Self {
        Self {
            lowest: Seq24::new(0),
            seen: BTreeSet::new(),
        }
    }

    fn accept(&mut self, index: Seq24) -> Result<bool, RakNetError> {
        let diff = index.wrapping_sub(self.lowest);
        if diff < 0 {
            return Ok(false);
        }
        if diff as usize >= MAX_RELIABLE_WINDOW {
            return Err(RakNetError::WindowLimitExceeded {
                max: MAX_RELIABLE_WINDOW,
            });
        }
        if !self.seen.insert(index.raw()) {
            return Ok(false);
        }
        while self.seen.remove(&self.lowest.raw()) {
            self.lowest = self.lowest.next();
        }
        Ok(true)
    }
}

struct OrderChannel {
    next_order: Seq24,
    highest_seq: Seq24,
    has_seq: bool,
    pending: BTreeMap<u32, Bytes>,
}

impl OrderChannel {
    const fn new() -> Self {
        Self {
            next_order: Seq24::new(0),
            highest_seq: Seq24::new(0),
            has_seq: false,
            pending: BTreeMap::new(),
        }
    }

    fn push_ordered(
        &mut self,
        order_index: Seq24,
        payload: Bytes,
        pending_bytes: &mut usize,
        out: &mut Vec<Bytes>,
    ) -> Result<(), RakNetError> {
        let diff = order_index.wrapping_sub(self.next_order);
        if diff < 0 {
            return Ok(());
        }
        if diff as usize >= MAX_ORDER_WINDOW {
            return Err(RakNetError::WindowLimitExceeded {
                max: MAX_ORDER_WINDOW,
            });
        }
        if diff == 0 {
            out.push(payload);
            self.next_order = self.next_order.next();
            while let Some(queued) = self.pending.remove(&self.next_order.raw()) {
                *pending_bytes -= queued.len();
                out.push(queued);
                self.next_order = self.next_order.next();
            }
            return Ok(());
        }
        if self.pending.contains_key(&order_index.raw()) {
            return Ok(());
        }
        if payload.len() > MAX_ORDER_PENDING_BYTES - *pending_bytes {
            return Err(RakNetError::OrderBytesExceeded {
                max: MAX_ORDER_PENDING_BYTES,
            });
        }
        *pending_bytes += payload.len();
        self.pending
            .insert(order_index.raw(), Bytes::copy_from_slice(&payload));
        Ok(())
    }

    fn push_sequenced(&mut self, seq_index: Seq24, payload: Bytes, out: &mut Vec<Bytes>) {
        if !self.has_seq || seq_index.is_after(self.highest_seq) {
            self.highest_seq = seq_index;
            self.has_seq = true;
            out.push(payload);
        }
    }
}

struct SentDatagram {
    wire: Bytes,
    sent_at_ms: u64,
    last_sent_ms: u64,
    next_resend_ms: u64,
    retries: u8,
    first_frame: u64,
    split_ids: Vec<u16>,
    earlier: VecDeque<u32>,
}

struct EarlierSend {
    first_frame: u64,
    sent_ms: u64,
}

pub struct Session {
    peer: SocketAddr,
    mtu: u16,
    state: SessionState,
    last_recv_ms: u64,
    send_datagram_seq: Seq24,
    send_reliable_idx: Seq24,
    send_order_indices: [Seq24; MAX_ORDER_CHANNELS as usize],
    send_seq_indices: [Seq24; MAX_ORDER_CHANNELS as usize],
    next_split_id: u16,
    datagram_window: DatagramWindow,
    reliable_window: ReliableWindow,
    order_channels: [OrderChannel; MAX_ORDER_CHANNELS as usize],
    order_pending_bytes: usize,
    reassembler: Reassembler,
    rtt: RttEstimator,
    cwnd: CongestionWindow,
    pending_acks: Vec<Seq24>,
    pending_resends: VecDeque<SentDatagram>,
    resend_queue: BTreeMap<u32, SentDatagram>,
    earlier_sends: BTreeMap<u32, EarlierSend>,
    outbound_frames: VecDeque<Frame>,
    splits_in_flight: BTreeMap<u16, u32>,
    queued_frames: u64,
    sent_frames: u64,
    delivered_frames: u64,
    undelivered: VecDeque<u64>,
    delivered: u64,
    pending_ping_ms: Option<u64>,
    next_ping_ms: u64,
}

impl Session {
    #[must_use]
    pub fn new(peer: SocketAddr, mtu: u16, now_ms: u64) -> Self {
        Self {
            peer,
            mtu: clamp_mtu(mtu),
            state: SessionState::Connecting,
            last_recv_ms: now_ms,
            send_datagram_seq: Seq24::new(0),
            send_reliable_idx: Seq24::new(0),
            send_order_indices: [Seq24::new(0); MAX_ORDER_CHANNELS as usize],
            send_seq_indices: [Seq24::new(0); MAX_ORDER_CHANNELS as usize],
            next_split_id: 0,
            datagram_window: DatagramWindow::new(),
            reliable_window: ReliableWindow::new(),
            order_channels: std::array::from_fn(|_| OrderChannel::new()),
            order_pending_bytes: 0,
            reassembler: Reassembler::new(),
            rtt: RttEstimator::new(),
            cwnd: CongestionWindow::new(),
            pending_acks: Vec::new(),
            pending_resends: VecDeque::new(),
            resend_queue: BTreeMap::new(),
            earlier_sends: BTreeMap::new(),
            outbound_frames: VecDeque::new(),
            splits_in_flight: BTreeMap::new(),
            queued_frames: 0,
            sent_frames: 0,
            delivered_frames: 0,
            undelivered: VecDeque::new(),
            delivered: 0,
            pending_ping_ms: None,
            next_ping_ms: 0,
        }
    }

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
    pub const fn state(&self) -> SessionState {
        self.state
    }

    #[must_use]
    #[inline]
    pub const fn cwnd(&self) -> usize {
        self.cwnd.limit()
    }

    #[must_use]
    #[inline]
    pub const fn rtt_ms(&self) -> u64 {
        self.rtt.srtt_ms
    }

    #[must_use]
    #[inline]
    pub fn inflight_datagrams(&self) -> usize {
        self.resend_queue.len()
    }

    #[must_use]
    #[inline]
    pub fn splits_in_flight(&self) -> usize {
        self.splits_in_flight.len()
    }

    #[must_use]
    #[inline]
    pub const fn waiting_bytes(&self) -> usize {
        self.order_pending_bytes + self.reassembler.inflight_bytes()
    }

    pub fn send(
        &mut self,
        payload: Bytes,
        reliability: Reliability,
        order_channel: u8,
    ) -> Result<(), RakNetError> {
        if self.state == SessionState::Disconnected {
            return Err(RakNetError::SessionDisconnected);
        }
        self.queue_payload(payload, reliability, order_channel)?;
        self.undelivered.push_back(self.queued_frames);
        self.count_delivered();
        Ok(())
    }

    #[must_use]
    #[inline]
    pub const fn delivered(&self) -> u64 {
        self.delivered
    }

    fn count_frames(&mut self) {
        let unanswered = self.resend_queue.values().chain(&self.pending_resends);
        let oldest = unanswered.map(|record| record.first_frame).min();
        self.delivered_frames = oldest.unwrap_or(self.sent_frames);
        self.count_delivered();
    }

    fn count_delivered(&mut self) {
        let is_whole = |end: &mut u64| *end <= self.delivered_frames;
        while self.undelivered.pop_front_if(is_whole).is_some() {
            self.delivered += 1;
        }
    }

    pub fn disconnect(&mut self) {
        if self.state == SessionState::Disconnected {
            return;
        }
        self.queue_farewell();
        self.state = SessionState::Disconnected;
    }

    fn queue_farewell(&mut self) {
        let mut buf = BytesMut::with_capacity(1);
        encode_connected(
            &ConnectedPacket::DisconnectNotification,
            &mut Writer::new(&mut buf),
        );
        let _ = self.queue_payload(buf.freeze(), Reliability::Unreliable, 0);
    }

    fn drop_unsent(&mut self) {
        self.outbound_frames.clear();
        self.pending_resends.clear();
        self.resend_queue.clear();
        self.earlier_sends.clear();
        self.splits_in_flight.clear();
    }

    pub fn abort(&mut self) {
        for channel in &mut self.order_channels {
            channel.pending.clear();
        }
        self.order_pending_bytes = 0;
        self.drop_unsent();
        self.disconnect();
    }

    pub fn receive_datagram(
        &mut self,
        raw: Bytes,
        now_ms: u64,
    ) -> Result<Vec<SessionEvent>, RakNetError> {
        if self.state == SessionState::Disconnected {
            return Ok(Vec::new());
        }
        let Some(&flags) = raw.first() else {
            return Err(RakNetError::Decode(xo_binary::DecodeError::UnexpectedEof));
        };
        if (flags & DATAGRAM_VALID_FLAG) == 0 {
            return Err(RakNetError::InvalidDatagramFlags(flags));
        }

        if (flags & 0x60) != 0 {
            let ack = decode_ack(&raw)?;
            self.last_recv_ms = now_ms;
            self.handle_ack(ack, now_ms);
            return Ok(Vec::new());
        }

        let datagram = decode_datagram(raw)?;
        self.last_recv_ms = now_ms;
        if !self.datagram_window.record(datagram.sequence, now_ms)? {
            return Ok(Vec::new());
        }
        self.pending_acks.push(datagram.sequence);
        let accepted = self.accept_frames(datagram.frames, now_ms);
        if accepted.is_err() {
            self.abort();
        }
        accepted
    }

    fn accept_frames(
        &mut self,
        frames: Vec<Frame>,
        now_ms: u64,
    ) -> Result<Vec<SessionEvent>, RakNetError> {
        let mut delivered = Vec::new();
        for frame in frames {
            if let Some(reliable_idx) = frame.reliable_index
                && !self.reliable_window.accept(reliable_idx)?
            {
                continue;
            }

            let assembled = match frame.split {
                Some(split) => match self.reassembler.push(split, frame.payload, now_ms)? {
                    Some(full) => full,
                    None => continue,
                },
                None => frame.payload,
            };

            if frame.reliability.is_sequenced() {
                let Some(seq_idx) = frame.sequence_index else {
                    continue;
                };
                self.order_channels[frame.order_channel as usize].push_sequenced(
                    seq_idx,
                    assembled,
                    &mut delivered,
                );
            } else if frame.reliability.has_order() {
                let Some(order_idx) = frame.order_index else {
                    continue;
                };
                self.order_channels[frame.order_channel as usize].push_ordered(
                    order_idx,
                    assembled,
                    &mut self.order_pending_bytes,
                    &mut delivered,
                )?;
            } else {
                delivered.push(assembled);
            }
        }

        let mut events = Vec::new();
        for payload in delivered {
            self.handle_delivered_payload(payload, now_ms, &mut events)?;
        }
        Ok(events)
    }

    pub fn tick(&mut self, now_ms: u64) -> (Vec<Bytes>, Vec<SessionEvent>) {
        let has_lost_message = self.reassembler.prune_expired(now_ms) > 0;
        let mut outgoing = Vec::new();
        let mut events = Vec::new();

        if self.state != SessionState::Disconnected
            && (now_ms.saturating_sub(self.last_recv_ms) >= IDLE_TIMEOUT_MS
                || has_lost_message
                || self.has_unanswered(now_ms))
        {
            self.state = SessionState::Disconnected;
            events.push(SessionEvent::Disconnected);
        }

        self.queue_ping(now_ms);
        self.flush_ack_queue(&mut outgoing);
        self.flush_nack_queue(now_ms, &mut outgoing);
        self.flush_resends(now_ms, &mut outgoing);
        self.flush_outbound_frames(now_ms, &mut outgoing);
        if self.state == SessionState::Disconnected && !self.outbound_frames.is_empty() {
            self.drop_unsent();
            self.queue_farewell();
            self.flush_outbound_frames(now_ms, &mut outgoing);
        }

        (outgoing, events)
    }

    fn queue_ping(&mut self, now_ms: u64) {
        if self.state != SessionState::Connected
            || now_ms < self.next_ping_ms
            || !self.outbound_frames.is_empty()
        {
            return;
        }
        if self.send_ping(now_ms).is_ok() {
            self.pending_ping_ms = Some(now_ms);
            self.next_ping_ms = now_ms.saturating_add(PING_TIMEOUT_MS);
        }
    }

    fn send_ping(&mut self, now_ms: u64) -> Result<(), RakNetError> {
        let ping = ConnectedPacket::ConnectedPing {
            ping_time: now_ms as i64,
        };
        let mut buf = BytesMut::with_capacity(9);
        encode_connected(&ping, &mut Writer::new(&mut buf));
        self.queue_payload(buf.freeze(), Reliability::Unreliable, 0)
    }

    fn queue_payload(
        &mut self,
        payload: Bytes,
        reliability: Reliability,
        order_channel: u8,
    ) -> Result<(), RakNetError> {
        if payload.is_empty() {
            return Err(RakNetError::InvalidFrameBitLength(0));
        }
        if order_channel >= MAX_ORDER_CHANNELS {
            return Err(RakNetError::InvalidOrderChannel(order_channel));
        }

        let parts = split_payload(payload, self.mtu)?;
        let split_count = parts.len();
        if self.outbound_frames.len().saturating_add(split_count) > MAX_OUTBOUND_FRAMES {
            return Err(RakNetError::WindowLimitExceeded {
                max: MAX_OUTBOUND_FRAMES,
            });
        }
        let effective_rel = if split_count > 1 && !reliability.is_reliable() {
            Reliability::ReliableOrdered
        } else {
            reliability
        };

        let ch = order_channel as usize;
        let sequence_index = if effective_rel.is_sequenced() {
            let seq = self.send_seq_indices[ch];
            self.send_seq_indices[ch] = seq.next();
            Some(seq)
        } else {
            None
        };
        let order_index = if effective_rel.has_order() {
            let ord = self.send_order_indices[ch];
            if !effective_rel.is_sequenced() {
                self.send_order_indices[ch] = ord.next();
            }
            Some(ord)
        } else {
            None
        };

        let split_id = if split_count > 1 {
            let id = self.next_split_id;
            self.next_split_id = self.next_split_id.wrapping_add(1);
            Some(id)
        } else {
            None
        };

        for (index, part) in parts.into_iter().enumerate() {
            let reliable_index = if effective_rel.is_reliable() {
                let rel = self.send_reliable_idx;
                self.send_reliable_idx = rel.next();
                self.queued_frames += 1;
                Some(rel)
            } else {
                None
            };
            let split = split_id.map(|id| SplitHeader {
                count: split_count as u32,
                id,
                index: index as u32,
            });
            self.outbound_frames.push_back(Frame {
                reliability: effective_rel,
                reliable_index,
                sequence_index,
                order_index,
                order_channel,
                split,
                payload: part,
            });
        }
        Ok(())
    }

    fn handle_ack(&mut self, ack: crate::ack::AckPacket, now_ms: u64) {
        match ack.kind {
            AckKind::Ack => {
                for seq in ack.sequences {
                    if let Some((record, sent_ms)) = self.take_answered(seq) {
                        self.rtt.sample(now_ms.saturating_sub(sent_ms));
                        self.cwnd.on_ack(seq);
                        self.release_split_parts(&record.split_ids);
                        for earlier in &record.earlier {
                            self.earlier_sends.remove(earlier);
                        }
                    }
                }
                self.count_frames();
            }
            AckKind::Nack => {
                for seq in ack.sequences {
                    if let Some(mut record) = self.resend_queue.remove(&seq.raw()) {
                        self.keep_earlier_send(seq, &mut record);
                        self.cwnd.on_loss(seq, self.send_datagram_seq);
                        self.pending_resends.push_back(record);
                    }
                }
            }
        }
    }

    fn take_answered(&mut self, seq: Seq24) -> Option<(SentDatagram, u64)> {
        if let Some(record) = self.resend_queue.remove(&seq.raw()) {
            let sent_ms = record.last_sent_ms;
            return Some((record, sent_ms));
        }
        let EarlierSend {
            first_frame,
            sent_ms,
        } = self.earlier_sends.remove(&seq.raw())?;
        let is_same = |record: &SentDatagram| record.first_frame == first_frame;
        let record = if let Some(place) = self.pending_resends.iter().position(is_same) {
            self.pending_resends.remove(place)
        } else {
            let mut sent = self.resend_queue.iter();
            let current = sent
                .find(|(_, record)| is_same(record))
                .map(|(&key, _)| key)?;
            self.resend_queue.remove(&current)
        };
        record.map(|record| (record, sent_ms))
    }

    fn keep_earlier_send(&mut self, seq: Seq24, record: &mut SentDatagram) {
        record.earlier.push_back(seq.raw());
        let earlier = EarlierSend {
            first_frame: record.first_frame,
            sent_ms: record.last_sent_ms,
        };
        self.earlier_sends.insert(seq.raw(), earlier);
        if record.earlier.len() > MAX_EARLIER_SENDS
            && let Some(oldest) = record.earlier.pop_front()
        {
            self.earlier_sends.remove(&oldest);
        }
    }

    fn handle_delivered_payload(
        &mut self,
        payload: Bytes,
        now_ms: u64,
        events: &mut Vec<SessionEvent>,
    ) -> Result<(), RakNetError> {
        let Some(&packet_id) = payload.first() else {
            return Ok(());
        };
        if packet_id == ID_DETECT_LOST_CONNECTIONS {
            let _ = self.send_ping(now_ms);
            return Ok(());
        }
        if matches!(packet_id, 0x00 | 0x03 | 0x09 | 0x10 | 0x13 | 0x15) {
            match decode_connected(&payload)? {
                ConnectedPacket::ConnectedPing { ping_time } => {
                    let pong = ConnectedPacket::ConnectedPong {
                        ping_time,
                        pong_time: now_ms as i64,
                    };
                    let mut buf = BytesMut::with_capacity(17);
                    encode_connected(&pong, &mut Writer::new(&mut buf));
                    let _ = self.queue_payload(buf.freeze(), Reliability::Unreliable, 0);
                }
                ConnectedPacket::ConnectionRequest { request_time, .. } => {
                    if self.state == SessionState::Connecting {
                        let accepted = ConnectedPacket::ConnectionRequestAccepted {
                            client_address: self.peer,
                            system_index: 0,
                            system_addresses: default_system_addresses(),
                            ping_time: request_time,
                            pong_time: now_ms as i64,
                        };
                        let mut buf = BytesMut::with_capacity(180);
                        encode_connected(&accepted, &mut Writer::new(&mut buf));
                        self.queue_payload(buf.freeze(), Reliability::ReliableOrdered, 0)?;
                    }
                }
                ConnectedPacket::NewIncomingConnection { .. } => {
                    if self.state == SessionState::Connecting {
                        self.state = SessionState::Connected;
                        self.next_ping_ms = now_ms.saturating_add(PING_INTERVAL_MS);
                        events.push(SessionEvent::Connected);
                    }
                }
                ConnectedPacket::DisconnectNotification => {
                    if self.state != SessionState::Disconnected {
                        self.state = SessionState::Disconnected;
                        events.push(SessionEvent::Disconnected);
                    }
                }
                ConnectedPacket::ConnectedPong { ping_time, .. } => {
                    if let Some(sent) = self.pending_ping_ms
                        && ping_time == sent as i64
                    {
                        self.pending_ping_ms = None;
                        self.next_ping_ms = now_ms.saturating_add(PING_INTERVAL_MS);
                        events.push(SessionEvent::Latency(now_ms.saturating_sub(sent)));
                    }
                }
                ConnectedPacket::ConnectionRequestAccepted { .. } => {}
            }
            return Ok(());
        }

        if self.state == SessionState::Connected {
            events.push(SessionEvent::Payload(payload));
        }
        Ok(())
    }

    fn flush_ack_queue(&mut self, outgoing: &mut Vec<Bytes>) {
        if self.pending_acks.is_empty() {
            return;
        }
        let mut sorted = std::mem::take(&mut self.pending_acks);
        sorted.sort_unstable_by_key(|s| s.raw());
        sorted.dedup();
        let mut offset = 0;
        let mut buf = BytesMut::new();
        while offset < sorted.len() {
            buf.clear();
            let count = encode_ack(
                AckKind::Ack,
                &sorted[offset..],
                self.mtu,
                &mut Writer::new(&mut buf),
            );
            if count == 0 {
                break;
            }
            outgoing.push(buf.split().freeze());
            offset += count;
        }
    }

    fn flush_nack_queue(&mut self, now_ms: u64, outgoing: &mut Vec<Bytes>) {
        let mut missing = Vec::new();
        self.datagram_window.collect_missing(now_ms, &mut missing);
        if missing.is_empty() {
            return;
        }
        let mut offset = 0;
        let mut buf = BytesMut::new();
        while offset < missing.len() {
            buf.clear();
            let count = encode_ack(
                AckKind::Nack,
                &missing[offset..],
                self.mtu,
                &mut Writer::new(&mut buf),
            );
            if count == 0 {
                break;
            }
            outgoing.push(buf.split().freeze());
            offset += count;
        }
    }

    fn has_unanswered(&self, now_ms: u64) -> bool {
        let mut unanswered = self.resend_queue.values().chain(&self.pending_resends);
        unanswered.any(|record| now_ms.saturating_sub(record.sent_at_ms) >= UNANSWERED_TIMEOUT_MS)
    }

    fn flush_resends(&mut self, now_ms: u64, outgoing: &mut Vec<Bytes>) {
        let mut timed_out = Vec::new();
        for (&seq, record) in &self.resend_queue {
            if now_ms >= record.next_resend_ms {
                timed_out.push(seq);
            }
        }
        for seq in timed_out {
            if let Some(mut record) = self.resend_queue.remove(&seq) {
                self.keep_earlier_send(Seq24::new(seq), &mut record);
                self.cwnd.on_loss(Seq24::new(seq), self.send_datagram_seq);
                self.pending_resends.push_back(record);
            }
        }

        let base_rto = self.rtt.rto_ms();
        let max_inflight = self.cwnd.limit().min(MAX_RESEND_QUEUE);
        while self.resend_queue.len() < max_inflight
            && let Some(mut record) = self.pending_resends.pop_front()
        {
            let new_seq = self.send_datagram_seq;
            self.send_datagram_seq = new_seq.next();
            let new_wire = resequence_datagram(&record.wire, new_seq);
            record.retries = record.retries.saturating_add(1);
            record.last_sent_ms = now_ms;
            let shift = u32::from(record.retries.min(4));
            let delay = base_rto.saturating_mul(1_u64 << shift).min(MAX_RTO_MS);
            record.next_resend_ms = now_ms.saturating_add(delay);
            record.wire = new_wire.clone();
            self.resend_queue.insert(new_seq.raw(), record);
            outgoing.push(new_wire);
        }
    }

    fn flush_outbound_frames(&mut self, now_ms: u64, outgoing: &mut Vec<Bytes>) {
        let max_datagram_bytes = usize::from(self.mtu.saturating_sub(UDP_HEADER_OVERHEAD));
        let max_inflight = self.cwnd.limit().min(MAX_RESEND_QUEUE);
        let rto = self.rtt.rto_ms();
        let mut buf = BytesMut::with_capacity(max_datagram_bytes);

        while self.pending_resends.is_empty()
            && !self.outbound_frames.is_empty()
            && self.resend_queue.len() < max_inflight
        {
            let mut frames = Vec::new();
            let mut split_ids = Vec::new();
            let mut current_len = DATAGRAM_HEADER_LEN;
            let first_frame = self.sent_frames;

            while let Some(next) = self.outbound_frames.front() {
                let frame_len = next.wire_len();
                if !frames.is_empty()
                    && (current_len + frame_len > max_datagram_bytes
                        || frames.len() >= MAX_FRAMES_PER_DATAGRAM)
                {
                    break;
                }
                if let Some(split) = next.split
                    && split.index == 0
                    && self.splits_in_flight.len() >= MAX_SPLITS_IN_FLIGHT
                {
                    break;
                }
                if let Some(frame) = self.outbound_frames.pop_front() {
                    if frame.reliability.is_reliable() {
                        self.sent_frames += 1;
                    }
                    if let Some(split) = frame.split {
                        if split.index == 0 {
                            *self.splits_in_flight.entry(split.id).or_insert(0) += split.count;
                        }
                        split_ids.push(split.id);
                    }
                    current_len += frame_len;
                    frames.push(frame);
                }
            }
            if frames.is_empty() {
                break;
            }

            let seq = self.send_datagram_seq;
            self.send_datagram_seq = seq.next();
            let datagram = Datagram {
                sequence: seq,
                frames,
            };
            buf.clear();
            if encode_datagram(&datagram, &mut Writer::new(&mut buf)).is_err() {
                continue;
            }
            let wire = buf.split().freeze();
            if self.sent_frames > first_frame {
                self.resend_queue.insert(
                    seq.raw(),
                    SentDatagram {
                        wire: wire.clone(),
                        sent_at_ms: now_ms,
                        last_sent_ms: now_ms,
                        next_resend_ms: now_ms.saturating_add(rto),
                        retries: 0,
                        first_frame,
                        split_ids,
                        earlier: VecDeque::new(),
                    },
                );
            }
            outgoing.push(wire);
        }
    }

    fn release_split_parts(&mut self, split_ids: &[u16]) {
        for id in split_ids {
            if let Some(pending) = self.splits_in_flight.get_mut(id) {
                *pending = pending.saturating_sub(1);
                if *pending == 0 {
                    self.splits_in_flight.remove(id);
                }
            }
        }
    }
}

fn resequence_datagram(old_wire: &Bytes, new_seq: Seq24) -> Bytes {
    let raw = new_seq.raw();
    let mut next = BytesMut::with_capacity(old_wire.len());
    next.extend_from_slice(&[
        DATAGRAM_DEFAULT_FLAGS,
        raw as u8,
        (raw >> 8) as u8,
        (raw >> 16) as u8,
    ]);
    if old_wire.len() > DATAGRAM_HEADER_LEN {
        next.extend_from_slice(&old_wire[DATAGRAM_HEADER_LEN..]);
    }
    next.freeze()
}
