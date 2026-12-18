use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_raknet::{
    IPV4_WIRE_LEN, IPV6_WIRE_LEN, MAX_MTU, MAX_PONG_DATA_LEN, MIN_MTU, OfflinePacket, RAKNET_MAGIC,
    RAKNET_PROTOCOL_VERSION, RakNetError, ServerAdvertisement, decode_offline, encode_offline,
    read_address, write_address,
};

#[test]
fn roundtrip_ipv4_address_inverts_octets() {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 19132);
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    write_address(&mut writer, addr);

    assert_eq!(buf.len(), IPV4_WIRE_LEN);
    assert_eq!(buf.as_ref(), &[4, 128, 255, 255, 254, 0x4a, 0xbc]);

    let mut reader = Reader::new(&buf);
    assert_eq!(read_address(&mut reader), Ok(addr));
    assert!(reader.is_empty());
}

#[test]
fn roundtrip_ipv6_address_uses_29_byte_layout() {
    let addr = SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 1, 2, 3, 4)),
        19133,
    );
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    write_address(&mut writer, addr);

    assert_eq!(buf.len(), IPV6_WIRE_LEN);
    assert_eq!(buf[0], 6);
    assert_eq!(&buf[1..3], &23_u16.to_le_bytes());
    assert_eq!(&buf[3..5], &19133_u16.to_be_bytes());

    let mut reader = Reader::new(&buf);
    assert_eq!(read_address(&mut reader), Ok(addr));
    assert!(reader.is_empty());
}

#[test]
fn decodes_version_zero_unset_ipv4_address() {
    let mut reader = Reader::new(&[0, 0xff, 0xff, 0xff, 0xff, 0, 0]);
    let expected = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
    assert_eq!(read_address(&mut reader), Ok(expected));
    assert!(reader.is_empty());
}

#[test]
fn rejects_unknown_address_version() {
    let mut reader = Reader::new(&[99, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        read_address(&mut reader),
        Err(RakNetError::InvalidAddressVersion(99))
    );
}

#[test]
fn server_advertisement_sanitizes_semicolons_and_keeps_field_9_one() {
    let ad = ServerAdvertisement {
        motd: "xo;alpha".to_owned(),
        protocol: 2259,
        version: "1.26.70".to_owned(),
        online_players: 3,
        max_players: 50,
        server_guid: 987_654_321,
        sub_motd: "sub;name".to_owned(),
        gamemode: "Creative;Mode".to_owned(),
        port_v4: 19132,
        port_v6: 19133,
    };

    assert_eq!(
        ad.format(),
        "MCPE;xo alpha;2259;1.26.70;3;50;987654321;sub name;Creative Mode;1;19132;19133;0;0;"
    );
}

#[test]
fn roundtrip_all_offline_packets() {
    let addr_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)), 19132);
    let packets = [
        OfflinePacket::UnconnectedPing {
            ping_time: 123_456,
            client_guid: -99,
        },
        OfflinePacket::UnconnectedPong {
            ping_time: 123_456,
            server_guid: 777,
            data: "MCPE;xo;2259;1.26.70;0;10;777;xo;Survival;1;19132;19133;0;0;".to_owned(),
        },
        OfflinePacket::OpenConnectionRequest1 {
            protocol_version: RAKNET_PROTOCOL_VERSION,
            mtu: 1400,
        },
        OfflinePacket::OpenConnectionReply1 {
            server_guid: 777,
            cookie: None,
            mtu: 1400,
        },
        OfflinePacket::OpenConnectionReply1 {
            server_guid: 777,
            cookie: Some(0x1234_5678),
            mtu: 1400,
        },
        OfflinePacket::OpenConnectionRequest2 {
            cookie: None,
            client_supports_security: false,
            server_address: addr_v4,
            mtu: 1400,
            client_guid: 555,
        },
        OfflinePacket::OpenConnectionReply2 {
            server_guid: 777,
            client_address: addr_v4,
            mtu: 1400,
            encryption_enabled: false,
        },
        OfflinePacket::AlreadyConnected { server_guid: 777 },
        OfflinePacket::NoFreeIncomingConnections { server_guid: 777 },
        OfflinePacket::IncompatibleProtocolVersion {
            server_protocol: RAKNET_PROTOCOL_VERSION,
            server_guid: 777,
        },
    ];

    let mut buf = BytesMut::new();
    for packet in &packets {
        buf.clear();
        let mut writer = Writer::new(&mut buf);
        encode_offline(packet, &mut writer).unwrap();
        let decoded = decode_offline(&buf, false).unwrap();
        assert_eq!(&decoded, packet);
    }

    let secured_req2 = OfflinePacket::OpenConnectionRequest2 {
        cookie: Some(0xdead_beef),
        client_supports_security: false,
        server_address: addr_v4,
        mtu: 1400,
        client_guid: -555,
    };
    buf.clear();
    encode_offline(&secured_req2, &mut Writer::new(&mut buf)).unwrap();
    assert_eq!(decode_offline(&buf, true), Ok(secured_req2));

    let mut len_buf = BytesMut::new();
    encode_offline(
        &OfflinePacket::AlreadyConnected { server_guid: 1 },
        &mut Writer::new(&mut len_buf),
    )
    .unwrap();
    assert_eq!(len_buf.len(), 25);

    len_buf.clear();
    encode_offline(
        &OfflinePacket::NoFreeIncomingConnections { server_guid: 1 },
        &mut Writer::new(&mut len_buf),
    )
    .unwrap();
    assert_eq!(len_buf.len(), 25);
}

#[test]
fn open_connection_request_1_clamps_mtu_to_bounds() {
    let mut small = BytesMut::new();
    let mut w = Writer::new(&mut small);
    w.write_u8(0x05);
    w.write_slice(&RAKNET_MAGIC);
    w.write_u8(RAKNET_PROTOCOL_VERSION);
    assert_eq!(
        decode_offline(&small, false),
        Ok(OfflinePacket::OpenConnectionRequest1 {
            protocol_version: RAKNET_PROTOCOL_VERSION,
            mtu: MIN_MTU,
        })
    );

    let mut large = BytesMut::new();
    let mut w = Writer::new(&mut large);
    w.write_u8(0x05);
    w.write_slice(&RAKNET_MAGIC);
    w.write_u8(RAKNET_PROTOCOL_VERSION);
    w.write_slice(&[0; 2000]);
    assert_eq!(
        decode_offline(&large, false),
        Ok(OfflinePacket::OpenConnectionRequest1 {
            protocol_version: RAKNET_PROTOCOL_VERSION,
            mtu: MAX_MTU,
        })
    );

    let mut bad_buf = BytesMut::new();
    assert_eq!(
        encode_offline(
            &OfflinePacket::OpenConnectionRequest1 {
                protocol_version: RAKNET_PROTOCOL_VERSION,
                mtu: MAX_MTU + 1,
            },
            &mut Writer::new(&mut bad_buf),
        ),
        Err(RakNetError::MtuOutOfRange {
            min: MIN_MTU,
            max: MAX_MTU,
            got: MAX_MTU + 1,
        })
    );
}

#[test]
fn rejects_invalid_magic_unknown_packet_and_oversized_pong() {
    let mut bad_magic = vec![0x01];
    bad_magic.extend_from_slice(&0_i64.to_be_bytes());
    bad_magic.extend_from_slice(&[0xff; 16]);
    bad_magic.extend_from_slice(&0_i64.to_be_bytes());
    assert_eq!(
        decode_offline(&bad_magic, false),
        Err(RakNetError::InvalidMagic)
    );

    assert_eq!(
        decode_offline(&[0xfe], false),
        Err(RakNetError::UnknownPacket(0xfe))
    );

    let mut buf = BytesMut::new();
    let oversized = "a".repeat(MAX_PONG_DATA_LEN + 1);
    assert_eq!(
        encode_offline(
            &OfflinePacket::UnconnectedPong {
                ping_time: 1,
                server_guid: 2,
                data: oversized,
            },
            &mut Writer::new(&mut buf),
        ),
        Err(RakNetError::PongDataTooLong {
            max: MAX_PONG_DATA_LEN,
            got: MAX_PONG_DATA_LEN + 1,
        })
    );
}
