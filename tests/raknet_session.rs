use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use bytes::{Bytes, BytesMut};
use xo_binary::Writer;
use xo_raknet::{
    AckKind, ConnectedPacket, Datagram, Frame, IDLE_TIMEOUT_MS, INITIAL_CWND,
    MAX_CONCURRENT_SPLITS, MAX_ORDER_PENDING_BYTES, MAX_OUTBOUND_FRAMES, MAX_REASSEMBLED_BYTES,
    MAX_RTO_MS, MAX_SENT_SPLIT_PARTS, MAX_SPLITS_IN_FLIGHT, MIN_CWND, MIN_MTU, MIN_RTO_MS,
    NACK_DELAY_MS, PING_INTERVAL_MS, PING_TIMEOUT_MS, RakNetError, Reassembler, Reliability,
    SPLIT_TIMEOUT_MS, Seq24, Session, SessionEvent, SessionState, SplitHeader,
    UNANSWERED_TIMEOUT_MS, decode_ack, decode_connected, decode_datagram, default_system_addresses,
    encode_ack, encode_connected, encode_datagram, split_payload,
};

fn test_peer() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 50000)
}

fn wrap_single_frame(
    seq: u32,
    reliable: u32,
    order: u32,
    channel: u8,
    reliability: Reliability,
    payload: Bytes,
) -> Bytes {
    let datagram = Datagram {
        sequence: Seq24::new(seq),
        frames: vec![Frame {
            reliability,
            reliable_index: reliability.is_reliable().then(|| Seq24::new(reliable)),
            sequence_index: reliability.is_sequenced().then(|| Seq24::new(order)),
            order_index: reliability.has_order().then(|| Seq24::new(order)),
            order_channel: channel,
            split: None,
            payload,
        }],
    };
    let mut buf = BytesMut::new();
    encode_datagram(&datagram, &mut Writer::new(&mut buf)).unwrap();
    buf.freeze()
}

fn encode_connected_bytes(pk: &ConnectedPacket) -> Bytes {
    let mut buf = BytesMut::new();
    encode_connected(pk, &mut Writer::new(&mut buf));
    buf.freeze()
}

#[test]
fn full_connected_handshake_and_ping_pong() {
    let mut session = Session::new(test_peer(), 1400, 100);
    assert_eq!(session.state(), SessionState::Connecting);

    let req = encode_connected_bytes(&ConnectedPacket::ConnectionRequest {
        client_guid: -42,
        request_time: 100,
        secure: false,
    });
    let events = session
        .receive_datagram(
            wrap_single_frame(0, 0, 0, 0, Reliability::ReliableOrdered, req),
            100,
        )
        .unwrap();
    assert!(events.is_empty());

    let (out, tick_events) = session.tick(100);
    assert!(tick_events.is_empty());
    assert_eq!(out.len(), 2);
    assert_eq!(decode_ack(&out[0]).unwrap().kind, AckKind::Ack);
    let reply_dgram = decode_datagram(out[1].clone()).unwrap();
    assert!(matches!(
        decode_connected(&reply_dgram.frames[0].payload).unwrap(),
        ConnectedPacket::ConnectionRequestAccepted { ping_time: 100, .. }
    ));

    let nic = encode_connected_bytes(&ConnectedPacket::NewIncomingConnection {
        server_address: test_peer(),
        system_addresses: default_system_addresses(),
        ping_time: 100,
        pong_time: 101,
    });
    let events = session
        .receive_datagram(
            wrap_single_frame(1, 1, 1, 0, Reliability::ReliableOrdered, nic),
            105,
        )
        .unwrap();
    assert_eq!(events, vec![SessionEvent::Connected]);
    assert_eq!(session.state(), SessionState::Connected);

    let ping = encode_connected_bytes(&ConnectedPacket::ConnectedPing { ping_time: 555 });
    let events = session
        .receive_datagram(
            wrap_single_frame(2, 2, 0, 0, Reliability::Unreliable, ping),
            110,
        )
        .unwrap();
    assert!(events.is_empty());

    let (out, _) = session.tick(110);
    let pong_dgram = decode_datagram(out[1].clone()).unwrap();
    assert_eq!(
        decode_connected(&pong_dgram.frames[0].payload).unwrap(),
        ConnectedPacket::ConnectedPong {
            ping_time: 555,
            pong_time: 110,
        }
    );

    let bye = encode_connected_bytes(&ConnectedPacket::DisconnectNotification);
    let events = session
        .receive_datagram(
            wrap_single_frame(3, 3, 2, 0, Reliability::ReliableOrdered, bye),
            120,
        )
        .unwrap();
    assert_eq!(events, vec![SessionEvent::Disconnected]);
    assert_eq!(session.state(), SessionState::Disconnected);
    assert_eq!(
        session.send(Bytes::from_static(b"\xfe"), Reliability::ReliableOrdered, 0),
        Err(RakNetError::SessionDisconnected)
    );
}

#[test]
fn ignores_application_payload_before_handshake_completes() {
    let mut session = Session::new(test_peer(), 1400, 0);
    let early = wrap_single_frame(
        0,
        0,
        0,
        0,
        Reliability::ReliableOrdered,
        Bytes::from_static(b"\xfe\x01\x02"),
    );
    let events = session.receive_datagram(early, 10).unwrap();
    assert!(events.is_empty());
    assert_eq!(session.state(), SessionState::Connecting);
}

#[test]
fn ordered_and_sequenced_channels_deliver_independently() {
    let mut session = Session::new(test_peer(), 1400, 0);
    let req = encode_connected_bytes(&ConnectedPacket::ConnectionRequest {
        client_guid: -1,
        request_time: 1,
        secure: false,
    });
    let nic = encode_connected_bytes(&ConnectedPacket::NewIncomingConnection {
        server_address: test_peer(),
        system_addresses: default_system_addresses(),
        ping_time: 1,
        pong_time: 2,
    });
    session
        .receive_datagram(
            wrap_single_frame(0, 0, 0, 0, Reliability::ReliableOrdered, req),
            1,
        )
        .unwrap();
    session
        .receive_datagram(
            wrap_single_frame(1, 1, 1, 0, Reliability::ReliableOrdered, nic),
            2,
        )
        .unwrap();

    let e_ch0_late = session
        .receive_datagram(
            wrap_single_frame(
                2,
                2,
                3,
                0,
                Reliability::ReliableOrdered,
                Bytes::from_static(b"\xfeB"),
            ),
            10,
        )
        .unwrap();
    assert!(e_ch0_late.is_empty());

    let e_ch1 = session
        .receive_datagram(
            wrap_single_frame(
                3,
                3,
                0,
                1,
                Reliability::ReliableOrdered,
                Bytes::from_static(b"\xfeCH1"),
            ),
            11,
        )
        .unwrap();
    assert_eq!(
        e_ch1,
        vec![SessionEvent::Payload(Bytes::from_static(b"\xfeCH1"))]
    );

    let e_ch0_fill = session
        .receive_datagram(
            wrap_single_frame(
                4,
                4,
                2,
                0,
                Reliability::ReliableOrdered,
                Bytes::from_static(b"\xfeA"),
            ),
            12,
        )
        .unwrap();
    assert_eq!(
        e_ch0_fill,
        vec![
            SessionEvent::Payload(Bytes::from_static(b"\xfeA")),
            SessionEvent::Payload(Bytes::from_static(b"\xfeB")),
        ]
    );

    let s_new = session
        .receive_datagram(
            wrap_single_frame(
                5,
                5,
                5,
                2,
                Reliability::ReliableSequenced,
                Bytes::from_static(b"\xfeNEW"),
            ),
            13,
        )
        .unwrap();
    assert_eq!(
        s_new,
        vec![SessionEvent::Payload(Bytes::from_static(b"\xfeNEW"))]
    );
    let s_old = session
        .receive_datagram(
            wrap_single_frame(
                6,
                6,
                2,
                2,
                Reliability::ReliableSequenced,
                Bytes::from_static(b"\xfeOLD"),
            ),
            14,
        )
        .unwrap();
    assert!(s_old.is_empty());
}

#[test]
fn split_reassembly_handles_out_of_order_duplicates_and_expiry() {
    let mut reassembler = Reassembler::new();
    let original = Bytes::from(vec![0x33; 2_500]);
    let parts = split_payload(original.clone(), 1000).unwrap();
    assert_eq!(parts.len(), 3);

    assert_eq!(
        reassembler
            .push(
                SplitHeader {
                    count: 3,
                    id: 7,
                    index: 2,
                },
                parts[2].clone(),
                100,
            )
            .unwrap(),
        None
    );
    assert_eq!(
        reassembler
            .push(
                SplitHeader {
                    count: 3,
                    id: 7,
                    index: 2,
                },
                parts[2].clone(),
                101,
            )
            .unwrap(),
        None
    );
    assert_eq!(
        reassembler.push(
            SplitHeader {
                count: 3,
                id: 7,
                index: 1,
            },
            parts[1].clone(),
            102,
        ),
        Ok(None)
    );
    assert_eq!(
        reassembler.push(
            SplitHeader {
                count: 3,
                id: 7,
                index: 0,
            },
            parts[0].clone(),
            103,
        ),
        Ok(Some(original))
    );
    assert_eq!(reassembler.active_splits(), 0);
    assert_eq!(reassembler.inflight_bytes(), 0);

    reassembler
        .push(
            SplitHeader {
                count: 2,
                id: 9,
                index: 0,
            },
            Bytes::from_static(b"abc"),
            200,
        )
        .unwrap();
    assert_eq!(
        reassembler.push(
            SplitHeader {
                count: 3,
                id: 9,
                index: 1,
            },
            Bytes::from_static(b"def"),
            201,
        ),
        Err(RakNetError::SplitCountMismatch {
            expected: 2,
            got: 3,
        })
    );

    reassembler.prune_expired(200 + SPLIT_TIMEOUT_MS);
    assert_eq!(reassembler.active_splits(), 0);
    assert_eq!(reassembler.inflight_bytes(), 0);

    for id in 0..MAX_CONCURRENT_SPLITS as u16 {
        reassembler
            .push(
                SplitHeader {
                    count: 2,
                    id,
                    index: 0,
                },
                Bytes::from_static(b"x"),
                500,
            )
            .unwrap();
    }
    assert_eq!(
        reassembler.push(
            SplitHeader {
                count: 2,
                id: 99,
                index: 0,
            },
            Bytes::from_static(b"x"),
            500,
        ),
        Err(RakNetError::WindowLimitExceeded {
            max: MAX_CONCURRENT_SPLITS,
        })
    );

    let mut byte_capped = Reassembler::new();
    let big = Bytes::from(vec![1_u8; MAX_REASSEMBLED_BYTES / 4]);
    for id in 0..4_u16 {
        byte_capped
            .push(
                SplitHeader {
                    count: 2,
                    id,
                    index: 0,
                },
                big.clone(),
                0,
            )
            .unwrap();
    }
    assert_eq!(
        byte_capped.push(
            SplitHeader {
                count: 2,
                id: 5,
                index: 0,
            },
            Bytes::from_static(b"overflow"),
            0,
        ),
        Err(RakNetError::SplitBufferLimitExceeded {
            max: MAX_REASSEMBLED_BYTES,
        })
    );
}

#[test]
fn ack_nack_retransmission_cwnd_and_idle_timeout() {
    let mut session = Session::new(test_peer(), 1400, 1_000);
    assert_eq!(session.cwnd(), INITIAL_CWND);

    session
        .send(
            Bytes::from_static(b"\xfeONE"),
            Reliability::ReliableOrdered,
            0,
        )
        .unwrap();
    session
        .send(
            Bytes::from_static(b"\xfeTWO"),
            Reliability::ReliableOrdered,
            0,
        )
        .unwrap();

    let (out1, _) = session.tick(1_000);
    assert_eq!(out1.len(), 1);
    assert_eq!(session.inflight_datagrams(), 1);
    let d1 = decode_datagram(out1[0].clone()).unwrap();
    assert_eq!(d1.frames.len(), 2);

    let mut ack_buf = BytesMut::new();
    encode_ack(
        AckKind::Ack,
        &[d1.sequence],
        1400,
        &mut Writer::new(&mut ack_buf),
    );
    session.receive_datagram(ack_buf.freeze(), 1_080).unwrap();
    assert_eq!(session.inflight_datagrams(), 0);
    assert_eq!(session.rtt_ms(), 80);
    let grown = session.cwnd();
    assert_eq!(grown, INITIAL_CWND + 1);

    session
        .send(
            Bytes::from_static(b"\xfeLOSS"),
            Reliability::ReliableOrdered,
            0,
        )
        .unwrap();
    let (out2, _) = session.tick(1_100);
    let d2 = decode_datagram(out2[0].clone()).unwrap();
    let mut nack_buf = BytesMut::new();
    encode_ack(
        AckKind::Nack,
        &[d2.sequence],
        1400,
        &mut Writer::new(&mut nack_buf),
    );
    session.receive_datagram(nack_buf.freeze(), 1_110).unwrap();
    assert_eq!(session.cwnd(), grown / 2);

    let (resends, _) = session.tick(1_110);
    assert_eq!(resends.len(), 1);
    let r1 = decode_datagram(resends[0].clone()).unwrap();
    assert_eq!(r1.sequence, d2.sequence.next());
    assert_eq!(r1.frames, d2.frames);

    let (rto_resends, _) = session.tick(1_110 + MAX_RTO_MS.max(MIN_RTO_MS));
    assert_eq!(rto_resends.len(), 1);
    let r2 = decode_datagram(rto_resends[0].clone()).unwrap();
    assert_eq!(r2.sequence, d2.sequence.wrapping_add(2));
    assert_eq!(r2.frames, d2.frames);
    assert_eq!(session.cwnd(), MIN_CWND);

    let mut flagged_ack = BytesMut::new();
    encode_ack(
        AckKind::Ack,
        &[r2.sequence],
        1400,
        &mut Writer::new(&mut flagged_ack),
    );
    flagged_ack[0] = 0xc4;
    session
        .receive_datagram(flagged_ack.freeze(), 1_200)
        .unwrap();
    assert_eq!(session.inflight_datagrams(), 0);

    session
        .receive_datagram(
            wrap_single_frame(
                1,
                0,
                0,
                0,
                Reliability::ReliableOrdered,
                Bytes::from_static(b"\xfegap"),
            ),
            2_000,
        )
        .unwrap();
    let (early_tick, _) = session.tick(2_000 + NACK_DELAY_MS - 1);
    assert_eq!(decode_ack(&early_tick[0]).unwrap().kind, AckKind::Ack);
    assert!(
        early_tick
            .iter()
            .all(|p| decode_ack(p).map(|a| a.kind) != Ok(AckKind::Nack))
    );

    let (late_tick, _) = session.tick(2_000 + NACK_DELAY_MS);
    let nack = decode_ack(&late_tick[0]).unwrap();
    assert_eq!(nack.kind, AckKind::Nack);
    assert_eq!(nack.sequences, vec![Seq24::new(0)]);

    session
        .receive_datagram(
            wrap_single_frame(
                3,
                1,
                1,
                0,
                Reliability::ReliableOrdered,
                Bytes::from_static(b"\xfelater"),
            ),
            2_100,
        )
        .unwrap();
    let (after_advance, _) = session.tick(2_100 + NACK_DELAY_MS);
    let nack2 = decode_ack(&after_advance[1]).unwrap();
    assert_eq!(nack2.kind, AckKind::Nack);
    assert_eq!(nack2.sequences, vec![Seq24::new(2)]);

    let (_, events) = session.tick(2_100 + IDLE_TIMEOUT_MS);
    assert_eq!(events, vec![SessionEvent::Disconnected]);
    assert_eq!(session.state(), SessionState::Disconnected);
}

#[test]
fn rejects_corrupt_packet_without_extending_idle_and_bounds_outbound_queue() {
    let mut session = Session::new(test_peer(), 1400, 0);
    assert_eq!(
        session.receive_datagram(Bytes::from_static(&[0x01, 0x02]), 5_000),
        Err(RakNetError::InvalidDatagramFlags(0x01))
    );

    let (_, events) = session.tick(IDLE_TIMEOUT_MS);
    assert_eq!(events, vec![SessionEvent::Disconnected]);
    assert_eq!(
        session.receive_datagram(
            wrap_single_frame(
                0,
                0,
                0,
                0,
                Reliability::ReliableOrdered,
                Bytes::from_static(b"\xfeignored"),
            ),
            IDLE_TIMEOUT_MS + 10,
        ),
        Ok(Vec::new())
    );

    let mut full = Session::new(test_peer(), 1400, 0);
    for _ in 0..MAX_OUTBOUND_FRAMES {
        full.send(
            Bytes::from_static(b"\xfepkt"),
            Reliability::ReliableOrdered,
            0,
        )
        .unwrap();
    }
    assert_eq!(
        full.send(
            Bytes::from_static(b"\xfeoverflow"),
            Reliability::ReliableOrdered,
            0,
        ),
        Err(RakNetError::WindowLimitExceeded {
            max: MAX_OUTBOUND_FRAMES,
        })
    );
}

#[test]
fn resends_respect_reduced_cwnd_under_mass_loss() {
    let mut session = Session::new(test_peer(), 400, 0);
    for idx in 0..INITIAL_CWND {
        let mut msg = vec![0xfe; 300];
        msg[1] = idx as u8;
        session
            .send(Bytes::from(msg), Reliability::ReliableOrdered, 0)
            .unwrap();
    }

    let (initial_out, _) = session.tick(10);
    assert_eq!(initial_out.len(), INITIAL_CWND);

    let lost_seqs: Vec<Seq24> = initial_out
        .iter()
        .map(|raw| decode_datagram(raw.clone()).unwrap().sequence)
        .collect();

    let mut offset = 0;
    while offset < lost_seqs.len() {
        let mut nack_buf = BytesMut::new();
        let n = encode_ack(
            AckKind::Nack,
            &lost_seqs[offset..],
            1400,
            &mut Writer::new(&mut nack_buf),
        );
        assert!(n > 0);
        session.receive_datagram(nack_buf.freeze(), 20).unwrap();
        offset += n;
    }

    assert_eq!(session.cwnd(), MIN_CWND);
    assert_eq!(session.inflight_datagrams(), 0);

    let (first_resends, _) = session.tick(20);
    assert_eq!(first_resends.len(), MIN_CWND);
    assert_eq!(session.inflight_datagrams(), MIN_CWND);

    let resent_seqs: Vec<Seq24> = first_resends
        .iter()
        .map(|raw| decode_datagram(raw.clone()).unwrap().sequence)
        .collect();
    let mut ack_buf = BytesMut::new();
    encode_ack(
        AckKind::Ack,
        &resent_seqs,
        1400,
        &mut Writer::new(&mut ack_buf),
    );
    session.receive_datagram(ack_buf.freeze(), 40).unwrap();

    let (remaining_resends, _) = session.tick(40);
    assert_eq!(remaining_resends.len(), INITIAL_CWND - MIN_CWND);
}

fn ack_bytes(sequences: &[Seq24]) -> Bytes {
    let mut buf = BytesMut::new();
    let written = encode_ack(AckKind::Ack, sequences, 1400, &mut Writer::new(&mut buf));
    assert_eq!(written, sequences.len());
    buf.freeze()
}

#[test]
fn rejects_messages_with_more_parts_than_the_client_reassembles() {
    let chunk = usize::from(MIN_MTU) - 28 - 4 - 10 - 10;
    let max_len = chunk * MAX_SENT_SPLIT_PARTS as usize;
    let parts = split_payload(Bytes::from(vec![7; max_len]), MIN_MTU).unwrap();
    assert_eq!(parts.len(), MAX_SENT_SPLIT_PARTS as usize);
    assert!(matches!(
        split_payload(Bytes::from(vec![7; max_len + 1]), MIN_MTU),
        Err(RakNetError::InvalidSplitHeader { .. })
    ));

    let mut session = Session::new(test_peer(), MIN_MTU, 0);
    assert!(
        session
            .send(
                Bytes::from(vec![7; max_len + 1]),
                Reliability::ReliableOrdered,
                0
            )
            .is_err()
    );
}

#[test]
fn caps_split_messages_in_flight() {
    let now = 1_000;
    let mut session = Session::new(test_peer(), 1400, now);
    let single = Bytes::from(vec![1; 1_300]);
    while session.cwnd() <= MAX_SPLITS_IN_FLIGHT + 8 {
        for _ in 0..64 {
            session
                .send(single.clone(), Reliability::ReliableOrdered, 0)
                .unwrap();
        }
        let (out, _) = session.tick(now);
        let sequences: Vec<Seq24> = out
            .iter()
            .map(|wire| decode_datagram(wire.clone()).unwrap().sequence)
            .collect();
        for batch in sequences.chunks(64) {
            session.receive_datagram(ack_bytes(batch), now).unwrap();
        }
    }
    assert_eq!(session.inflight_datagrams(), 0);

    let two_parts = Bytes::from(vec![2; 1_400]);
    for _ in 0..300 {
        session
            .send(two_parts.clone(), Reliability::ReliableOrdered, 0)
            .unwrap();
    }

    let mut started = std::collections::BTreeSet::new();
    let mut open_tails = Vec::new();
    loop {
        let (out, _) = session.tick(now);
        if out.is_empty() {
            break;
        }
        let mut heads = Vec::new();
        for wire in out {
            let datagram = decode_datagram(wire).unwrap();
            let split = datagram.frames[0].split.unwrap();
            if split.index == 0 {
                started.insert(split.id);
                heads.push(datagram.sequence);
            } else {
                open_tails.push(datagram.sequence);
            }
        }
        for batch in heads.chunks(64) {
            session.receive_datagram(ack_bytes(batch), now).unwrap();
        }
    }
    assert_eq!(started.len(), MAX_SPLITS_IN_FLIGHT);
    assert_eq!(session.splits_in_flight(), MAX_SPLITS_IN_FLIGHT);

    session
        .receive_datagram(ack_bytes(&open_tails[..1]), now)
        .unwrap();
    assert_eq!(session.splits_in_flight(), MAX_SPLITS_IN_FLIGHT - 1);
    let (out, _) = session.tick(now);
    let resumed = decode_datagram(out[0].clone()).unwrap();
    let split = resumed.frames[0].split.unwrap();
    assert_eq!(split.index, 0);
    assert!(!started.contains(&split.id));
}

fn nack_bytes(sequences: &[Seq24]) -> Bytes {
    let mut buf = BytesMut::new();
    let written = encode_ack(AckKind::Nack, sequences, 1400, &mut Writer::new(&mut buf));
    assert_eq!(written, sequences.len());
    buf.freeze()
}

fn acked(outgoing: &[Bytes]) -> Vec<Seq24> {
    outgoing
        .iter()
        .filter_map(|wire| decode_ack(wire).ok())
        .filter(|receipt| receipt.kind == AckKind::Ack)
        .flat_map(|receipt| receipt.sequences)
        .collect()
}

fn ordered_ping(seq: u32, index: u32, ping_time: i64) -> Bytes {
    wrap_single_frame(
        seq,
        index,
        index,
        0,
        Reliability::ReliableOrdered,
        encode_connected_bytes(&ConnectedPacket::ConnectedPing { ping_time }),
    )
}

fn pongs(outgoing: &[Bytes]) -> Vec<i64> {
    outgoing
        .iter()
        .filter_map(|wire| decode_datagram(wire.clone()).ok())
        .flat_map(|datagram| datagram.frames)
        .filter_map(|frame| match decode_connected(&frame.payload) {
            Ok(ConnectedPacket::ConnectedPong { ping_time, .. }) => Some(ping_time),
            _ => None,
        })
        .collect()
}

#[test]
fn late_datagrams_are_used_once() {
    let mut session = Session::new(test_peer(), 1400, 0);
    session.receive_datagram(ordered_ping(1, 1, 11), 0).unwrap();
    let (gap, _) = session.tick(NACK_DELAY_MS);
    assert_eq!(acked(&gap), vec![Seq24::new(1)]);
    assert!(pongs(&gap).is_empty());

    session
        .receive_datagram(ordered_ping(0, 0, 10), 20)
        .unwrap();
    let (late, _) = session.tick(30);
    assert_eq!(acked(&late), vec![Seq24::new(0)]);
    assert_eq!(pongs(&late), vec![10, 11]);

    session
        .receive_datagram(ordered_ping(0, 0, 10), 35)
        .unwrap();
    let (repeated, _) = session.tick(35);
    assert!(acked(&repeated).is_empty());

    session
        .receive_datagram(ordered_ping(2, 0, 10), 40)
        .unwrap();
    let (resent, _) = session.tick(50);
    assert_eq!(acked(&resent), vec![Seq24::new(2)]);
    assert!(pongs(&resent).is_empty());
}

#[test]
fn a_late_answer_to_an_earlier_send_is_enough() {
    let mut session = connected_at(0);
    let payload = Bytes::from_static(b"\xfehello");
    session
        .send(payload, Reliability::ReliableOrdered, 0)
        .unwrap();
    let (first, _) = session.tick(10);
    let sequence = decode_datagram(first.last().unwrap().clone())
        .unwrap()
        .sequence;
    session
        .receive_datagram(nack_bytes(&[sequence]), 20)
        .unwrap();
    session.tick(20);
    assert_eq!((session.inflight_datagrams(), session.delivered()), (1, 0));
    session
        .receive_datagram(ack_bytes(&[sequence]), 30)
        .unwrap();
    assert_eq!((session.inflight_datagrams(), session.delivered()), (0, 1));
}

#[test]
fn one_loss_burst_shrinks_the_window_once() {
    let mut session = Session::new(test_peer(), 400, 0);
    let burst = |session: &mut Session, count: usize| {
        for _ in 0..count {
            session
                .send(
                    Bytes::from(vec![0xfe; 300]),
                    Reliability::ReliableOrdered,
                    0,
                )
                .unwrap();
        }
    };
    let sequences = |outgoing: &[Bytes]| -> Vec<Seq24> {
        outgoing
            .iter()
            .filter_map(|wire| decode_datagram(wire.clone()).ok())
            .map(|datagram| datagram.sequence)
            .collect()
    };
    burst(&mut session, INITIAL_CWND);
    let grow = sequences(&session.tick(0).0);
    session.receive_datagram(ack_bytes(&grow), 10).unwrap();
    let full = session.cwnd();
    assert_eq!(full, INITIAL_CWND * 2);

    burst(&mut session, full);
    let sent = sequences(&session.tick(20).0);
    assert_eq!(sent.len(), full);
    for lost in &sent[..4] {
        session.receive_datagram(nack_bytes(&[*lost]), 30).unwrap();
    }
    assert_eq!(session.cwnd(), full / 2);

    session.receive_datagram(ack_bytes(&sent[4..]), 40).unwrap();
    let resent = sequences(&session.tick(40).0);
    assert_eq!(resent.len(), 4);
    let recovered = session.cwnd();
    session
        .receive_datagram(nack_bytes(&resent[..1]), 50)
        .unwrap();
    assert_eq!(session.cwnd(), recovered / 2);
}

#[test]
fn abort_drops_queued_data_and_notifies_the_peer() {
    let mut session = Session::new(test_peer(), 1400, 0);
    while session
        .send(
            Bytes::from(vec![0xfe; 1_200]),
            Reliability::ReliableOrdered,
            0,
        )
        .is_ok()
    {}
    session.tick(0);
    session.abort();
    let (outgoing, _) = session.tick(10);
    assert_eq!(outgoing.len(), 1);
    let datagram = decode_datagram(outgoing[0].clone()).unwrap();
    assert_eq!(datagram.frames.len(), 1);
    assert_eq!(
        decode_connected(&datagram.frames[0].payload).unwrap(),
        ConnectedPacket::DisconnectNotification
    );
    assert_eq!(session.state(), SessionState::Disconnected);
}

fn connected_at(now_ms: u64) -> Session {
    let mut session = Session::new(test_peer(), 1400, now_ms);
    let joined = encode_connected_bytes(&ConnectedPacket::NewIncomingConnection {
        server_address: test_peer(),
        system_addresses: default_system_addresses(),
        ping_time: 0,
        pong_time: 0,
    });
    let datagram = wrap_single_frame(0, 0, 0, 0, Reliability::ReliableOrdered, joined);
    let events = session.receive_datagram(datagram, now_ms).unwrap();
    assert_eq!(events, [SessionEvent::Connected]);
    session
}

fn pings_sent(session: &mut Session, now_ms: u64) -> Vec<i64> {
    let (sent, _) = session.tick(now_ms);
    let datagrams = sent.into_iter().filter_map(|raw| decode_datagram(raw).ok());
    let frames = datagrams.flat_map(|datagram| datagram.frames);
    frames
        .filter_map(|frame| match decode_connected(&frame.payload) {
            Ok(ConnectedPacket::ConnectedPing { ping_time }) => Some(ping_time),
            _ => None,
        })
        .collect()
}

fn pong(session: &mut Session, sequence: u32, ping_time: i64, now_ms: u64) -> Vec<SessionEvent> {
    let pong = encode_connected_bytes(&ConnectedPacket::ConnectedPong {
        ping_time,
        pong_time: i64::MAX,
    });
    let datagram = wrap_single_frame(sequence, 0, 0, 0, Reliability::Unreliable, pong);
    session.receive_datagram(datagram, now_ms).unwrap()
}

#[test]
fn measures_the_latency_with_its_own_pings() {
    let mut session = connected_at(0);
    assert!(pings_sent(&mut session, PING_INTERVAL_MS - 1).is_empty());
    let sent = PING_INTERVAL_MS;
    assert_eq!(pings_sent(&mut session, sent), [sent as i64]);
    assert!(pings_sent(&mut session, sent + 10).is_empty());

    let answered = sent + 47;
    assert_eq!(
        pong(&mut session, 1, sent as i64, answered),
        [SessionEvent::Latency(47)]
    );
    assert!(pings_sent(&mut session, answered + PING_INTERVAL_MS - 1).is_empty());
    let again = answered + PING_INTERVAL_MS;
    assert_eq!(pings_sent(&mut session, again), [again as i64]);
}

#[test]
fn accepts_only_one_answer_to_the_ping_it_sent() {
    let mut session = connected_at(0);
    assert!(pong(&mut session, 1, 0, 5).is_empty());
    let sent = PING_INTERVAL_MS;
    assert_eq!(pings_sent(&mut session, sent), [sent as i64]);
    assert!(pong(&mut session, 2, sent as i64 - 1, sent + 5).is_empty());
    assert!(pong(&mut session, 3, i64::MIN, sent + 6).is_empty());
    assert_eq!(
        pong(&mut session, 4, sent as i64, sent + 9),
        [SessionEvent::Latency(9)]
    );
    assert!(pong(&mut session, 5, sent as i64, sent + 10).is_empty());
}

#[test]
fn sends_another_ping_when_the_answer_never_comes() {
    let mut session = connected_at(0);
    let sent = PING_INTERVAL_MS;
    assert_eq!(pings_sent(&mut session, sent), [sent as i64]);
    let alive = sent + PING_TIMEOUT_MS - 1;
    assert!(pong(&mut session, 1, -1, alive).is_empty());
    assert!(pings_sent(&mut session, alive).is_empty());
    assert_eq!(pings_sent(&mut session, alive + 1), [alive as i64 + 1]);
    assert!(pong(&mut session, 2, sent as i64, alive + 2).is_empty());
}

#[test]
fn counts_a_payload_as_delivered_once_every_part_is_acknowledged() {
    let mut session = connected_at(0);
    let whole = Bytes::from(vec![1; 100]);
    let split = Bytes::from(vec![2; 4_000]);
    for payload in [split, whole.clone()] {
        session
            .send(payload, Reliability::ReliableOrdered, 0)
            .unwrap();
    }
    let (out, _) = session.tick(10);
    let sequences: Vec<Seq24> = out
        .iter()
        .filter_map(|wire| decode_datagram(wire.clone()).ok())
        .filter(|datagram| datagram.frames[0].reliability == Reliability::ReliableOrdered)
        .map(|datagram| datagram.sequence)
        .collect();
    assert!(sequences.len() >= 3);
    assert_eq!(session.delivered(), 0);

    session
        .receive_datagram(ack_bytes(&sequences[..1]), 20)
        .unwrap();
    assert_eq!(session.delivered(), 0);
    session
        .receive_datagram(ack_bytes(&sequences[..1]), 20)
        .unwrap();
    assert_eq!(session.delivered(), 0);
    session.receive_datagram(ack_bytes(&sequences), 20).unwrap();
    assert_eq!(session.delivered(), 2);

    session.send(whole, Reliability::Unreliable, 0).unwrap();
    assert_eq!(session.delivered(), 3);
}

#[test]
fn later_payloads_do_not_count_for_an_earlier_one_that_was_lost() {
    let mut session = connected_at(0);
    let mut sequences = Vec::new();
    for size in [1_300, 1_300, 1_300] {
        let payload = Bytes::from(vec![1; size]);
        session
            .send(payload, Reliability::ReliableOrdered, 0)
            .unwrap();
        let (out, _) = session.tick(10);
        let datagrams = out
            .iter()
            .filter_map(|wire| decode_datagram(wire.clone()).ok());
        let reliable = datagrams
            .filter(|datagram| datagram.frames[0].reliability == Reliability::ReliableOrdered);
        sequences.extend(reliable.map(|datagram| datagram.sequence));
    }
    assert_eq!(sequences.len(), 3);
    session
        .receive_datagram(ack_bytes(&sequences[1..]), 20)
        .unwrap();
    assert_eq!(session.delivered(), 0);
    session
        .receive_datagram(nack_bytes(&sequences[..1]), 30)
        .unwrap();
    assert_eq!(session.delivered(), 0);
    let (out, _) = session.tick(40);
    let resent = decode_datagram(out[0].clone()).unwrap().sequence;
    session.receive_datagram(ack_bytes(&[resent]), 50).unwrap();
    assert_eq!(session.delivered(), 3);
}

#[test]
fn a_peer_that_never_acknowledges_is_disconnected() {
    let mut session = connected_at(0);
    let payload = Bytes::from(vec![1; 100]);
    session
        .send(payload, Reliability::ReliableOrdered, 0)
        .unwrap();
    let ends_at = (0..60_u64).map(|second| second * 1_000).find(|now| {
        session
            .receive_datagram(ack_bytes(&[Seq24::new(9_999)]), *now)
            .unwrap();
        let (_, events) = session.tick(*now);
        events.contains(&SessionEvent::Disconnected)
    });
    assert_eq!(ends_at, Some(UNANSWERED_TIMEOUT_MS));
}

struct OrderedSender {
    session: Session,
    sent: u32,
}

impl OrderedSender {
    fn send(
        &mut self,
        channel: u8,
        order: u32,
        payload: Bytes,
    ) -> Result<Vec<SessionEvent>, RakNetError> {
        let count = u32::try_from(payload.len().div_ceil(1_024)).unwrap();
        let mut events = Vec::new();
        for index in 0..count {
            self.sent += 1;
            let start = index as usize * 1_024;
            let datagram = Datagram {
                sequence: Seq24::new(self.sent),
                frames: vec![Frame {
                    reliability: Reliability::ReliableOrdered,
                    reliable_index: Some(Seq24::new(self.sent)),
                    sequence_index: None,
                    order_index: Some(Seq24::new(order)),
                    order_channel: channel,
                    split: (count > 1).then_some(SplitHeader {
                        count,
                        id: 1,
                        index,
                    }),
                    payload: payload.slice(start..payload.len().min(start + 1_024)),
                }],
            };
            let mut wire = BytesMut::new();
            encode_datagram(&datagram, &mut Writer::new(&mut wire)).unwrap();
            events.extend(self.session.receive_datagram(wire.freeze(), 1)?);
        }
        Ok(events)
    }
}

#[test]
fn payloads_waiting_for_their_turn_share_one_byte_budget() {
    let part = MAX_ORDER_PENDING_BYTES / 8;
    let filled = |byte: u8| Bytes::from(vec![byte; part]);
    let mut sender = OrderedSender {
        session: connected_at(0),
        sent: 0,
    };

    for order in 2..10 {
        let events = sender.send(0, order, filled(0xa0 + order as u8)).unwrap();
        assert_eq!(events, []);
    }
    assert_eq!(sender.send(0, 2, filled(0xff)).unwrap(), []);
    let events = sender.send(0, 1, filled(0xa1)).unwrap();
    let expected: Vec<_> = (1..10)
        .map(|order| SessionEvent::Payload(filled(0xa0 + order)))
        .collect();
    assert!(events == expected);

    for channel in 1..9 {
        assert_eq!(sender.send(channel, 1, filled(0xb0)).unwrap(), []);
    }
    assert_eq!(sender.session.state(), SessionState::Connected);
    assert_eq!(
        sender.send(9, 1, Bytes::from_static(&[0xb0])),
        Err(RakNetError::OrderBytesExceeded {
            max: MAX_ORDER_PENDING_BYTES
        })
    );
    assert_eq!(sender.session.state(), SessionState::Disconnected);
}

#[test]
fn a_late_part_keeps_a_slow_message_alive() {
    let mut reassembler = Reassembler::new();
    let whole = Bytes::from(vec![0x44; 2_500]);
    let parts = split_payload(whole.clone(), 1_000).unwrap();
    let push = |reassembler: &mut Reassembler, index: u32, now_ms| {
        let split = SplitHeader {
            count: 3,
            id: 1,
            index,
        };
        let part = parts[index as usize].clone();
        reassembler.push(split, part, now_ms).unwrap()
    };
    assert_eq!(push(&mut reassembler, 0, 0), None);
    assert_eq!(push(&mut reassembler, 1, SPLIT_TIMEOUT_MS - 1), None);
    assert_eq!(reassembler.prune_expired(SPLIT_TIMEOUT_MS), 0);
    assert_eq!(push(&mut reassembler, 2, SPLIT_TIMEOUT_MS + 1), Some(whole));
}

#[test]
fn a_message_that_never_completes_ends_the_session() {
    let mut session = connected_at(0);
    let datagram = Datagram {
        sequence: Seq24::new(1),
        frames: vec![Frame {
            reliability: Reliability::ReliableOrdered,
            reliable_index: Some(Seq24::new(1)),
            sequence_index: None,
            order_index: Some(Seq24::new(1)),
            order_channel: 0,
            split: Some(SplitHeader {
                count: 2,
                id: 0,
                index: 0,
            }),
            payload: Bytes::from_static(b"half"),
        }],
    };
    let mut wire = BytesMut::new();
    encode_datagram(&datagram, &mut Writer::new(&mut wire)).unwrap();
    session.receive_datagram(wire.freeze(), 0).unwrap();
    let late = SPLIT_TIMEOUT_MS - 1;
    let ping = encode_connected_bytes(&ConnectedPacket::ConnectedPing { ping_time: 1 });
    let ping = wrap_single_frame(2, 0, 0, 0, Reliability::Unreliable, ping);
    session.receive_datagram(ping, late).unwrap();
    assert!(session.tick(late).1.is_empty());
    let (_, events) = session.tick(SPLIT_TIMEOUT_MS);
    assert_eq!(events, [SessionEvent::Disconnected]);
}

#[test]
fn a_peer_that_is_behind_still_hears_the_goodbye() {
    let mut session = connected_at(0);
    let payload = Bytes::from(vec![0xfe; 1_200]);
    while session
        .send(payload.clone(), Reliability::ReliableOrdered, 0)
        .is_ok()
    {}
    session.tick(0);
    session.disconnect();
    let (outgoing, _) = session.tick(10);
    let frames = outgoing
        .into_iter()
        .filter_map(|raw| decode_datagram(raw).ok())
        .flat_map(|datagram| datagram.frames);
    let goodbyes = frames
        .filter(|frame| {
            decode_connected(&frame.payload) == Ok(ConnectedPacket::DisconnectNotification)
        })
        .count();
    assert_eq!(goodbyes, 1);
}

#[test]
fn a_question_about_the_connection_is_answered_with_a_ping() {
    let mut session = connected_at(0);
    let question = Bytes::from_static(&[0x04]);
    let datagram = wrap_single_frame(1, 1, 1, 0, Reliability::ReliableOrdered, question);
    assert_eq!(session.receive_datagram(datagram, 5), Ok(Vec::new()));
    assert_eq!(pings_sent(&mut session, 5), [5]);
}

#[test]
fn a_sequenced_message_does_not_hold_back_the_ordered_ones() {
    let (mut sender, mut receiver) = (connected_at(0), connected_at(0));
    let messages = [b"\xfeone", b"\xfetwo"].map(|text| Bytes::from_static(text));
    let kinds = [Reliability::ReliableSequenced, Reliability::ReliableOrdered];
    let [first, second] = messages.clone();
    sender.send(first, kinds[0], 1).unwrap();
    sender.send(second, kinds[1], 1).unwrap();
    let mut received = Vec::new();
    for raw in sender.tick(0).0 {
        let Ok(mut datagram) = decode_datagram(raw) else {
            continue;
        };
        datagram.sequence = Seq24::new(datagram.sequence.raw() + 1);
        for frame in &mut datagram.frames {
            frame.reliable_index = frame
                .reliable_index
                .map(|index| Seq24::new(index.raw() + 1));
        }
        let mut wire = BytesMut::new();
        encode_datagram(&datagram, &mut Writer::new(&mut wire)).unwrap();
        received.extend(receiver.receive_datagram(wire.freeze(), 0).unwrap());
    }
    assert_eq!(received, messages.map(SessionEvent::Payload));
}

#[test]
fn a_distant_peer_receives_each_datagram_only_once_after_the_first() {
    const ROUND_TRIP_MS: u64 = 700;
    let mut session = connected_at(0);
    let mut on_the_way: Vec<(u64, Bytes)> = Vec::new();
    let mut sent = 0;
    for now_ms in (0..20_000).step_by(10) {
        if now_ms % 50 == 0 && now_ms < 15_000 {
            let payload = Bytes::from(vec![0xfe; 1_000]);
            let queued = session.send(payload, Reliability::ReliableOrdered, 0);
            assert!(queued.is_ok());
        }
        let (outgoing, _) = session.tick(now_ms);
        let datagrams = outgoing.into_iter().map(decode_datagram);
        let sequences: Vec<Seq24> = datagrams
            .filter_map(|datagram| Some(datagram.ok()?.sequence))
            .collect();
        sent += sequences.len();
        if !sequences.is_empty() {
            on_the_way.push((now_ms + ROUND_TRIP_MS, ack_bytes(&sequences)));
        }
        while on_the_way.first().is_some_and(|(due, _)| *due <= now_ms) {
            let (_, ack) = on_the_way.remove(0);
            assert!(session.receive_datagram(ack, now_ms).is_ok());
        }
    }
    assert!(
        (300..340).contains(&sent),
        "{sent} datagrams for 300 payloads"
    );
}
