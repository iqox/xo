use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use xo_binary::Writer;
use xo_raknet::{
    ConnectedPacket, Datagram, Frame, MAX_CWND, MAX_DATAGRAM_WINDOW, MAX_ORDER_PENDING_BYTES,
    MAX_REASSEMBLED_BYTES, MAX_SPLITS_IN_FLIGHT, NACK_DELAY_MS, Reliability, Seq24, Session,
    SessionEvent, SessionState, default_system_addresses, encode_connected, encode_datagram,
};

const TICK_MS: u64 = 10;
const MTU: u16 = 1_400;
const MESSAGES: u32 = 400;
const PLAYABLE_LOSS: u64 = 20;

struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) % limit
    }

    fn happens(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

#[derive(Debug, Clone, Copy)]
struct Weather {
    loss: u64,
    duplication: u64,
    delay_ms: u64,
    jitter_ms: u64,
}

struct Wire {
    weather: Weather,
    flying: BTreeMap<(u64, u64), Bytes>,
    launched: u64,
}

impl Wire {
    fn new(weather: Weather) -> Self {
        Self {
            weather,
            flying: BTreeMap::new(),
            launched: 0,
        }
    }

    fn launch(&mut self, datagram: &Bytes, now_ms: u64, dice: &mut Dice) {
        let copies = 1 + u32::from(dice.happens(self.weather.duplication));
        for _ in 0..copies {
            if dice.happens(self.weather.loss) {
                continue;
            }
            let lands = now_ms + self.weather.delay_ms + dice.below(self.weather.jitter_ms + 1);
            self.launched += 1;
            self.flying.insert((lands, self.launched), datagram.clone());
        }
    }

    fn landed(&mut self, now_ms: u64) -> Vec<Bytes> {
        let later = self.flying.split_off(&(now_ms + 1, 0));
        std::mem::replace(&mut self.flying, later)
            .into_values()
            .collect()
    }
}

struct End {
    session: Session,
    sent: u32,
    received: u32,
}

fn message(number: u32) -> Bytes {
    let length = match number % 40 {
        0 => 60_000,
        1..=5 => 3_000,
        _ => 20 + number as usize % 300,
    };
    let mut bytes = vec![0xfe; 5 + length];
    bytes[1..5].copy_from_slice(&number.to_le_bytes());
    bytes[5..].fill(number.to_le_bytes()[0]);
    bytes.into()
}

impl End {
    fn new(peer: SocketAddr) -> Self {
        let mut session = Session::new(peer, MTU, 0);
        let greeting = ConnectedPacket::NewIncomingConnection {
            server_address: peer,
            system_addresses: default_system_addresses(),
            ping_time: 0,
            pong_time: 0,
        };
        let mut bytes = BytesMut::new();
        encode_connected(&greeting, &mut Writer::new(&mut bytes));
        assert_eq!(
            session.send(bytes.freeze(), Reliability::ReliableOrdered, 0),
            Ok(())
        );
        Self {
            session,
            sent: 0,
            received: 0,
        }
    }

    fn take(&mut self, events: Vec<SessionEvent>) {
        for event in events {
            match event {
                SessionEvent::Payload(payload) => {
                    assert_eq!(payload, message(self.received));
                    self.received += 1;
                }
                SessionEvent::Disconnected | SessionEvent::Connected | SessionEvent::Latency(_) => {
                }
            }
        }
    }

    fn tick(&mut self, now_ms: u64) -> Vec<Bytes> {
        let (outgoing, events) = self.session.tick(now_ms);
        self.take(events);
        assert!(self.session.inflight_datagrams() <= MAX_CWND);
        assert!(self.session.splits_in_flight() <= MAX_SPLITS_IN_FLIGHT);
        assert!(
            self.session.waiting_bytes() <= MAX_ORDER_PENDING_BYTES + MAX_REASSEMBLED_BYTES,
            "{}",
            self.session.waiting_bytes()
        );
        assert!(outgoing.len() <= 2 * MAX_CWND);
        outgoing
    }

    fn is_done(&self, messages: u32) -> bool {
        self.received == messages
            && self.session.inflight_datagrams() == 0
            && self.session.delivered() == u64::from(messages) + 1
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Outcome {
    Complete,
    GaveUp,
}

fn exchange(weather: Weather, seed: u64, messages: u32) -> Outcome {
    let peer = SocketAddr::from(([127, 0, 0, 1], 50_000));
    let mut dice = Dice(seed);
    let mut ends = [End::new(peer), End::new(peer)];
    let mut wires = [Wire::new(weather), Wire::new(weather)];
    let mut now_ms = 0;
    while !ends.iter().all(|end| end.is_done(messages)) {
        now_ms += TICK_MS;
        let is_lost = |end: &End| end.session.state() == SessionState::Disconnected;
        if ends.iter().any(is_lost) {
            return Outcome::GaveUp;
        }
        assert!(now_ms < 1_800_000, "{weather:?} seed {seed} never finished");
        for side in 0..2 {
            for datagram in wires[1 - side].landed(now_ms) {
                let received = ends[side].session.receive_datagram(datagram, now_ms);
                let Ok(events) = received else {
                    unreachable!("{weather:?} seed {seed}: {received:?}");
                };
                ends[side].take(events);
            }
            let end = &mut ends[side];
            for _ in 0..4 {
                let behind = end.session.delivered() + 100 < u64::from(end.sent);
                if end.sent < messages && !behind {
                    let payload = message(end.sent);
                    let sent = end.session.send(payload, Reliability::ReliableOrdered, 0);
                    assert_eq!(sent, Ok(()));
                    end.sent += 1;
                }
            }
            for datagram in ends[side].tick(now_ms) {
                wires[side].launch(&datagram, now_ms, &mut dice);
            }
        }
    }
    for end in &ends {
        assert_eq!(end.session.state(), SessionState::Connected);
        assert_eq!(end.session.waiting_bytes(), 0);
        assert_eq!(end.session.splits_in_flight(), 0);
    }
    Outcome::Complete
}

fn weathers() -> Vec<Weather> {
    let mut weathers = Vec::new();
    for loss in [0, 5, 20, 40] {
        for duplication in [0, 30] {
            for (delay_ms, jitter_ms) in [(1, 0), (20, 60), (150, 250)] {
                weathers.push(Weather {
                    loss,
                    duplication,
                    delay_ms,
                    jitter_ms,
                });
            }
        }
    }
    weathers
}

#[test]
fn everything_arrives_in_order_over_a_bad_network() {
    for (index, weather) in weathers().into_iter().enumerate() {
        let outcome = exchange(weather, 0x9e37_79b9 + index as u64, MESSAGES);
        assert!(
            outcome == Outcome::Complete || weather.loss > PLAYABLE_LOSS,
            "{weather:?}"
        );
    }
}

#[test]
fn late_datagrams_do_not_end_a_long_exchange() {
    let weather = Weather {
        loss: 5,
        duplication: 0,
        delay_ms: 150,
        jitter_ms: 250,
    };
    assert_eq!(exchange(weather, 82, 4 * MESSAGES), Outcome::Complete);
}

#[test]
#[ignore = "takes about a minute"]
fn everything_arrives_in_order_over_many_bad_networks() {
    let started = Instant::now();
    let mut seed = 1;
    while started.elapsed() < Duration::from_secs(60) {
        for weather in weathers() {
            seed += 1;
            let outcome = exchange(weather, seed, 4 * MESSAGES);
            assert!(
                outcome == Outcome::Complete || weather.loss >= PLAYABLE_LOSS,
                "{weather:?} seed {seed}"
            );
        }
    }
}

fn datagram(sequence: u32) -> Bytes {
    let datagram = Datagram {
        sequence: Seq24::new(sequence),
        frames: vec![Frame {
            reliability: Reliability::Unreliable,
            reliable_index: None,
            sequence_index: None,
            order_index: None,
            order_channel: 0,
            split: None,
            payload: Bytes::from_static(b"\xfe"),
        }],
    };
    let mut bytes = BytesMut::new();
    assert!(encode_datagram(&datagram, &mut Writer::new(&mut bytes)).is_ok());
    bytes.freeze()
}

#[test]
fn a_wide_gap_does_not_make_every_datagram_expensive() {
    let peer = SocketAddr::from(([127, 0, 0, 1], 50_000));
    let window = u32::try_from(MAX_DATAGRAM_WINDOW).unwrap_or(u32::MAX);
    let in_order = |first: u32| {
        let started = Instant::now();
        for round in 0..20 {
            let mut session = Session::new(peer, MTU, 0);
            for step in 0..window / 2 {
                let received = session.receive_datagram(datagram(first + step), round);
                assert!(received.is_ok());
                let _ = session.tick(round);
            }
        }
        started.elapsed()
    };
    let without_gap = in_order(0);
    let with_gap = in_order(window / 2);
    assert!(
        with_gap < 8 * without_gap,
        "{with_gap:?} against {without_gap:?}"
    );
}

#[test]
fn a_gap_is_asked_for_once_when_its_time_comes() {
    let peer = SocketAddr::from(([127, 0, 0, 1], 50_000));
    let mut session = Session::new(peer, MTU, 0);
    for sequence in [0, 3, 6] {
        assert!(
            session
                .receive_datagram(datagram(sequence), u64::from(sequence))
                .is_ok()
        );
    }
    let missing = |session: &mut Session, now_ms: u64| {
        let (outgoing, _) = session.tick(now_ms);
        outgoing
            .iter()
            .filter_map(|bytes| xo_raknet::decode_ack(bytes).ok())
            .filter(|ack| ack.kind == xo_raknet::AckKind::Nack)
            .flat_map(|ack| ack.sequences)
            .map(Seq24::raw)
            .collect::<Vec<_>>()
    };
    assert_eq!(missing(&mut session, 2 + NACK_DELAY_MS), []);
    assert_eq!(missing(&mut session, 3 + NACK_DELAY_MS), [1, 2]);
    assert_eq!(missing(&mut session, 5 + NACK_DELAY_MS), []);
    assert_eq!(missing(&mut session, 6 + NACK_DELAY_MS), [4, 5]);
    assert_eq!(missing(&mut session, 1_000), []);
}

#[test]
fn a_session_does_not_outlive_a_message_it_could_not_read() {
    let peer = SocketAddr::from(([127, 0, 0, 1], 50_000));
    let mut session = Session::new(peer, MTU, 0);
    let greeting = ConnectedPacket::NewIncomingConnection {
        server_address: peer,
        system_addresses: default_system_addresses(),
        ping_time: 0,
        pong_time: 0,
    };
    let mut bytes = BytesMut::new();
    encode_connected(&greeting, &mut Writer::new(&mut bytes));
    let frame = |payload: Bytes| Frame {
        reliability: Reliability::Unreliable,
        reliable_index: None,
        sequence_index: None,
        order_index: None,
        order_channel: 0,
        split: None,
        payload,
    };
    let datagram = Datagram {
        sequence: Seq24::new(0),
        frames: vec![frame(bytes.freeze()), frame(Bytes::from_static(&[0]))],
    };
    let mut bytes = BytesMut::new();
    assert!(encode_datagram(&datagram, &mut Writer::new(&mut bytes)).is_ok());
    assert!(session.receive_datagram(bytes.freeze(), 0).is_err());
    assert_eq!(session.state(), SessionState::Disconnected);
}
