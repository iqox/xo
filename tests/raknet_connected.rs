use std::cmp::Ordering;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use bytes::{Bytes, BytesMut};
use xo_binary::Writer;
use xo_raknet::{
    AckKind, AckPacket, ConnectedPacket, Datagram, Frame, MAX_ACK_SEQUENCES,
    MAX_FRAMES_PER_DATAGRAM, MAX_MTU, MAX_ORDER_CHANNELS, MAX_SENT_SPLIT_PARTS, MAX_SPLIT_PARTS,
    MIN_MTU, RakNetError, Reliability, SEQ24_MASK, Seq24, SplitHeader, decode_ack,
    decode_connected, decode_datagram, default_system_addresses, encode_ack, encode_connected,
    encode_datagram, split_payload, write_address,
};

#[test]
fn seq24_wraps_and_compares_across_24bit_boundary() {
    let near_end = Seq24::new(SEQ24_MASK);
    let wrapped = near_end.next();
    assert_eq!(wrapped.raw(), 0);
    assert!(wrapped.is_after(near_end));
    assert!(near_end.is_before(wrapped));
    assert_eq!(wrapped.wrapping_sub(near_end), 1);
    assert_eq!(near_end.wrapping_sub(wrapped), -1);
    assert_eq!(wrapped.cmp_wrapped(near_end), Ordering::Greater);
    assert_eq!(near_end.wrapping_add(5).raw(), 4);
}

#[test]
fn ack_compresses_ranges_deduplicates_and_roundtrips() {
    let sequences = [
        Seq24::new(10),
        Seq24::new(12),
        Seq24::new(11),
        Seq24::new(12),
        Seq24::new(20),
        Seq24::new(25),
        Seq24::new(26),
    ];

    let mut ack_buf = BytesMut::new();
    let count = encode_ack(
        AckKind::Ack,
        &sequences,
        1400,
        &mut Writer::new(&mut ack_buf),
    );
    assert_eq!(count, 6);
    assert_eq!(
        decode_ack(&ack_buf),
        Ok(AckPacket {
            kind: AckKind::Ack,
            sequences: vec![
                Seq24::new(10),
                Seq24::new(11),
                Seq24::new(12),
                Seq24::new(20),
                Seq24::new(25),
                Seq24::new(26),
            ],
        })
    );

    let mut nack_buf = BytesMut::new();
    assert_eq!(
        encode_ack(
            AckKind::Nack,
            &[Seq24::new(7)],
            1400,
            &mut Writer::new(&mut nack_buf)
        ),
        1
    );
    assert_eq!(
        decode_ack(&nack_buf),
        Ok(AckPacket {
            kind: AckKind::Nack,
            sequences: vec![Seq24::new(7)],
        })
    );

    let mut flagged_ack = ack_buf.to_vec();
    flagged_ack[0] = 0xc4;
    assert_eq!(decode_ack(&flagged_ack).unwrap().kind, AckKind::Ack);

    let mut flagged_nack = nack_buf.to_vec();
    flagged_nack[0] = 0xa4;
    assert_eq!(decode_ack(&flagged_nack).unwrap().kind, AckKind::Nack);

    assert_eq!(
        decode_ack(&[0x40, 0x00, 0x00]),
        Err(RakNetError::InvalidDatagramFlags(0x40))
    );

    let many: Vec<Seq24> = (0..300_u32).map(|i| Seq24::new(i * 2)).collect();
    let mut small_buf = BytesMut::new();
    let fitted = encode_ack(
        AckKind::Ack,
        &many,
        MIN_MTU,
        &mut Writer::new(&mut small_buf),
    );
    assert!(fitted > 0 && fitted < many.len());
    assert!(small_buf.len() <= usize::from(MIN_MTU - 28));
}

#[test]
fn ack_rejects_inverted_range_and_sequence_bomb() {
    let mut inverted = BytesMut::new();
    let mut w = Writer::new(&mut inverted);
    w.write_u8(0xc0);
    w.write_u16_be(1);
    w.write_u8(0);
    w.write_u24_le(50);
    w.write_u24_le(10);
    assert_eq!(
        decode_ack(&inverted),
        Err(RakNetError::InvalidAckRange { start: 50, end: 10 })
    );

    let mut bomb = BytesMut::new();
    let mut w = Writer::new(&mut bomb);
    w.write_u8(0xa0);
    w.write_u16_be(1);
    w.write_u8(0);
    w.write_u24_le(0);
    w.write_u24_le(MAX_ACK_SEQUENCES as u32);
    assert_eq!(
        decode_ack(&bomb),
        Err(RakNetError::AckSequenceLimitExceeded {
            max: MAX_ACK_SEQUENCES,
            got: MAX_ACK_SEQUENCES + 1,
        })
    );
}

#[test]
fn datagram_roundtrips_all_reliabilities_and_splits_zero_copy() {
    let datagram = Datagram {
        sequence: Seq24::new(42),
        frames: vec![
            Frame {
                reliability: Reliability::Unreliable,
                reliable_index: None,
                sequence_index: None,
                order_index: None,
                order_channel: 0,
                split: None,
                payload: Bytes::from_static(b"unrel"),
            },
            Frame {
                reliability: Reliability::ReliableOrderedWithAckReceipt,
                reliable_index: Some(Seq24::new(10)),
                sequence_index: None,
                order_index: Some(Seq24::new(3)),
                order_channel: 2,
                split: Some(SplitHeader {
                    count: 2,
                    id: 99,
                    index: 0,
                }),
                payload: Bytes::from_static(b"ordered-part-0"),
            },
            Frame {
                reliability: Reliability::ReliableSequenced,
                reliable_index: Some(Seq24::new(11)),
                sequence_index: Some(Seq24::new(4)),
                order_index: Some(Seq24::new(4)),
                order_channel: 1,
                split: None,
                payload: Bytes::from_static(b"seq"),
            },
        ],
    };

    let mut buf = BytesMut::new();
    encode_datagram(&datagram, &mut Writer::new(&mut buf)).unwrap();
    let expected_len = 4 + datagram.frames.iter().map(Frame::wire_len).sum::<usize>();
    assert_eq!(buf.len(), expected_len);

    let decoded = decode_datagram(buf.freeze()).unwrap();
    assert_eq!(decoded, datagram);
}

#[test]
fn datagram_rejects_bad_flags_bad_bit_length_bad_channel_and_bad_split() {
    assert_eq!(
        decode_datagram(Bytes::from_static(&[0x40, 0, 0, 0])),
        Err(RakNetError::InvalidDatagramFlags(0x40))
    );

    assert_eq!(
        decode_datagram(Bytes::from_static(&[0x84, 0, 0, 0, 0x00, 0x00, 0x00])),
        Err(RakNetError::InvalidFrameBitLength(0))
    );

    assert_eq!(
        decode_datagram(Bytes::from_static(&[0x84, 0, 0, 0, 0x00, 0x00, 13, 1, 2])),
        Err(RakNetError::InvalidFrameBitLength(13))
    );

    let bad_channel = Datagram {
        sequence: Seq24::new(1),
        frames: vec![Frame {
            reliability: Reliability::ReliableOrdered,
            reliable_index: Some(Seq24::new(0)),
            sequence_index: None,
            order_index: Some(Seq24::new(0)),
            order_channel: MAX_ORDER_CHANNELS,
            split: None,
            payload: Bytes::from_static(b"x"),
        }],
    };
    let mut buf = BytesMut::new();
    assert_eq!(
        encode_datagram(&bad_channel, &mut Writer::new(&mut buf)),
        Err(RakNetError::InvalidOrderChannel(MAX_ORDER_CHANNELS))
    );

    let bad_split = Datagram {
        sequence: Seq24::new(1),
        frames: vec![Frame {
            reliability: Reliability::ReliableOrdered,
            reliable_index: Some(Seq24::new(0)),
            sequence_index: None,
            order_index: Some(Seq24::new(0)),
            order_channel: 0,
            split: Some(SplitHeader {
                count: MAX_SPLIT_PARTS + 1,
                id: 1,
                index: 0,
            }),
            payload: Bytes::from_static(b"x"),
        }],
    };
    buf.clear();
    assert_eq!(
        encode_datagram(&bad_split, &mut Writer::new(&mut buf)),
        Err(RakNetError::InvalidSplitHeader {
            count: MAX_SPLIT_PARTS + 1,
            index: 0,
        })
    );

    let mut too_many = Vec::with_capacity(MAX_FRAMES_PER_DATAGRAM + 1);
    for _ in 0..=MAX_FRAMES_PER_DATAGRAM {
        too_many.push(Frame {
            reliability: Reliability::Unreliable,
            reliable_index: None,
            sequence_index: None,
            order_index: None,
            order_channel: 0,
            split: None,
            payload: Bytes::from_static(b"a"),
        });
    }
    let overflow_dgram = Datagram {
        sequence: Seq24::new(0),
        frames: too_many,
    };
    buf.clear();
    assert_eq!(
        encode_datagram(&overflow_dgram, &mut Writer::new(&mut buf)),
        Err(RakNetError::TooManyFrames {
            max: MAX_FRAMES_PER_DATAGRAM,
        })
    );
}

#[test]
fn split_payload_respects_mtu_and_rejects_excessive_parts() {
    let payload = Bytes::from(vec![0x5a; 3_000]);
    let parts = split_payload(payload.clone(), 1200).unwrap();
    assert_eq!(parts.len(), 3);
    let mut reassembled = Vec::new();
    for part in parts {
        assert!(part.len() <= 1200 - 28 - 24);
        reassembled.extend_from_slice(&part);
    }
    assert_eq!(reassembled, payload.as_ref());

    let large_payload = Bytes::from(vec![0x22; 1_500_000]);
    let large_parts = split_payload(large_payload.clone(), 1200).unwrap();
    assert!(large_parts.len() > 512 && large_parts.len() <= MAX_SENT_SPLIT_PARTS as usize);

    let giant = Bytes::from(vec![0x11; 1_500_000]);
    assert!(matches!(
        split_payload(giant, MIN_MTU),
        Err(RakNetError::InvalidSplitHeader { .. })
    ));
    assert!(matches!(
        split_payload(Bytes::from_static(b"a"), MAX_MTU + 1),
        Err(RakNetError::MtuOutOfRange { .. })
    ));
}

#[test]
fn connected_packets_roundtrip_and_accept_ten_system_addresses() {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 19132);
    let mut sys = default_system_addresses();
    sys[0] = addr;

    let packets = [
        ConnectedPacket::ConnectedPing { ping_time: 1234 },
        ConnectedPacket::ConnectedPong {
            ping_time: 1234,
            pong_time: 1235,
        },
        ConnectedPacket::ConnectionRequest {
            client_guid: -9876,
            request_time: 500,
            secure: false,
        },
        ConnectedPacket::ConnectionRequestAccepted {
            client_address: addr,
            system_index: 0,
            system_addresses: sys,
            ping_time: 500,
            pong_time: 501,
        },
        ConnectedPacket::NewIncomingConnection {
            server_address: addr,
            system_addresses: sys,
            ping_time: 501,
            pong_time: 502,
        },
        ConnectedPacket::DisconnectNotification,
    ];

    let mut buf = BytesMut::new();
    for packet in &packets {
        buf.clear();
        encode_connected(packet, &mut Writer::new(&mut buf));
        assert_eq!(&decode_connected(&buf).unwrap(), packet);
    }

    let mut short_nic = BytesMut::new();
    let mut w = Writer::new(&mut short_nic);
    w.write_u8(0x13);
    write_address(&mut w, addr);
    for _ in 0..10 {
        write_address(&mut w, sys[1]);
    }
    w.write_i64_be(900);
    w.write_i64_be(901);

    assert_eq!(
        decode_connected(&short_nic),
        Ok(ConnectedPacket::NewIncomingConnection {
            server_address: addr,
            system_addresses: default_system_addresses(),
            ping_time: 900,
            pong_time: 901,
        })
    );
}
