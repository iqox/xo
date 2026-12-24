use bytes::{BufMut, Bytes, BytesMut};
use xo_binary::{DecodeError, EncodeError, Writer};
use xo_protocol::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, CompressionAlgorithm, Disconnect, GAME_VERSION,
    HandshakePacket, ID_CLIENT_TO_SERVER_HANDSHAKE, ID_DISCONNECT, ID_LOGIN, ID_NETWORK_SETTINGS,
    ID_PLAY_STATUS, ID_REQUEST_NETWORK_SETTINGS, ID_SERVER_TO_CLIENT_HANDSHAKE, Login,
    MAX_HANDSHAKE_JWT_BYTES, MAX_LOGIN_REQUEST_BYTES, NetworkSettings, PROTOCOL_VERSION,
    PacketHeader, PlayStatus, PlayStatusKind, ProtocolError, RequestNetworkSettings,
    SctpRecoveryProfile, ServerToClientHandshake, derive_key_from_secret,
};

#[test]
fn roundtrip_all_seven_handshake_packets_with_exact_wire_layouts() {
    assert_eq!(PROTOCOL_VERSION, 2259);
    assert_eq!(GAME_VERSION, "1.26.70");

    let packets = [
        HandshakePacket::RequestNetworkSettings(RequestNetworkSettings {
            client_protocol: PROTOCOL_VERSION,
        }),
        HandshakePacket::NetworkSettings(NetworkSettings {
            compression_threshold: 256,
            compression_algorithm: CompressionAlgorithm::Flate,
            client_throttle: true,
            client_throttle_threshold: 10,
            client_throttle_scalar: 0.25,
            sctp_recovery_profile: SctpRecoveryProfile::Balanced,
        }),
        HandshakePacket::Login(Login {
            client_protocol: PROTOCOL_VERSION,
            connection_request: Bytes::from_static(b"{\"chain\":[]}"),
        }),
        HandshakePacket::ServerToClientHandshake(ServerToClientHandshake {
            jwt: Bytes::from_static(b"header.payload.signature"),
        }),
        HandshakePacket::ClientToServerHandshake,
        HandshakePacket::PlayStatus(PlayStatus {
            status: PlayStatusKind::LoginSuccess,
        }),
        HandshakePacket::Disconnect(Disconnect {
            reason: 42,
            hide_disconnection_screen: false,
            message: "kicked".to_owned(),
            filtered_message: "kicked".to_owned(),
        }),
    ];

    let expected_ids = [
        ID_REQUEST_NETWORK_SETTINGS,
        ID_NETWORK_SETTINGS,
        ID_LOGIN,
        ID_SERVER_TO_CLIENT_HANDSHAKE,
        ID_CLIENT_TO_SERVER_HANDSHAKE,
        ID_PLAY_STATUS,
        ID_DISCONNECT,
    ];

    for (packet, expected_id) in packets.iter().zip(expected_ids) {
        assert_eq!(packet.packet_id(), expected_id);
        let mut wire = BytesMut::new();
        packet.encode(&mut wire).unwrap();

        let (header, decoded) = HandshakePacket::decode(&wire).unwrap();
        assert_eq!(header, PacketHeader::new(expected_id));
        assert_eq!(&decoded, packet);
    }

    let mut req_wire = BytesMut::new();
    packets[0].encode(&mut req_wire).unwrap();
    assert_eq!(req_wire.as_ref(), &[0xC1, 0x01, 0x00, 0x00, 0x08, 0xD3]);

    let mut c2s_wire = BytesMut::new();
    HandshakePacket::ClientToServerHandshake
        .encode_for_subclients(1, 2, &mut c2s_wire)
        .unwrap();
    let (hdr, pkt) = HandshakePacket::decode(&c2s_wire).unwrap();
    assert_eq!(
        hdr,
        PacketHeader {
            packet_id: ID_CLIENT_TO_SERVER_HANDSHAKE,
            sender_subclient: 1,
            target_subclient: 2,
        }
    );
    assert_eq!(pkt, HandshakePacket::ClientToServerHandshake);
}

#[test]
fn disconnect_var_u32_selector_omits_or_includes_strings() {
    let mut hidden_wire = BytesMut::new();
    let mut writer = Writer::new(&mut hidden_wire);
    PacketHeader::new(ID_DISCONNECT)
        .encode(&mut writer)
        .unwrap();
    writer.write_var_i32(-5);
    writer.write_var_u32(1);

    let (_, decoded) = HandshakePacket::decode(&hidden_wire).unwrap();
    assert_eq!(
        decoded,
        HandshakePacket::Disconnect(Disconnect {
            reason: -5,
            hide_disconnection_screen: true,
            message: String::new(),
            filtered_message: String::new(),
        })
    );

    let mut reencoded = BytesMut::new();
    decoded.encode(&mut reencoded).unwrap();
    assert_eq!(reencoded, hidden_wire);

    let shown = HandshakePacket::Disconnect(Disconnect {
        reason: 14,
        hide_disconnection_screen: false,
        message: "server full".to_owned(),
        filtered_message: "server full".to_owned(),
    });
    let mut shown_wire = BytesMut::new();
    shown.encode(&mut shown_wire).unwrap();
    assert!(shown_wire.len() > hidden_wire.len());
    let (_, decoded_shown) = HandshakePacket::decode(&shown_wire).unwrap();
    assert_eq!(decoded_shown, shown);
}

#[test]
fn network_settings_roundtrips_all_compression_algorithms_and_sctp_profiles() {
    for algorithm in [
        CompressionAlgorithm::Flate,
        CompressionAlgorithm::Snappy,
        CompressionAlgorithm::None,
    ] {
        for profile in [
            SctpRecoveryProfile::Default,
            SctpRecoveryProfile::Fast,
            SctpRecoveryProfile::Balanced,
        ] {
            let packet = HandshakePacket::NetworkSettings(NetworkSettings {
                compression_threshold: 512,
                compression_algorithm: algorithm,
                client_throttle: false,
                client_throttle_threshold: 0,
                client_throttle_scalar: 1.5,
                sctp_recovery_profile: profile,
            });
            let mut wire = BytesMut::new();
            packet.encode(&mut wire).unwrap();
            let (_, decoded) = HandshakePacket::decode(&wire).unwrap();
            assert_eq!(decoded, packet);
        }
    }
}

#[test]
fn rejects_unknown_packet_id_unknown_enums_trailing_bytes_and_oversized_fields() {
    let mut unknown_id = BytesMut::new();
    PacketHeader::new(999)
        .encode(&mut Writer::new(&mut unknown_id))
        .unwrap();
    assert_eq!(
        HandshakePacket::decode(&unknown_id),
        Err(ProtocolError::UnknownPacketId(999))
    );

    let mut bad_algo = BytesMut::new();
    let mut w = Writer::new(&mut bad_algo);
    PacketHeader::new(ID_NETWORK_SETTINGS)
        .encode(&mut w)
        .unwrap();
    w.write_u16_le(256);
    w.write_u16_le(0x1234);
    w.write_bool(false);
    w.write_u8(0);
    w.write_f32_le(0.0);
    w.write_u8(0);
    assert_eq!(
        HandshakePacket::decode(&bad_algo),
        Err(ProtocolError::UnknownNetworkSettingsCompression(0x1234))
    );

    let mut bad_sctp = BytesMut::new();
    let mut w = Writer::new(&mut bad_sctp);
    PacketHeader::new(ID_NETWORK_SETTINGS)
        .encode(&mut w)
        .unwrap();
    w.write_u16_le(256);
    w.write_u16_le(CompressionAlgorithm::Flate.network_settings_id());
    w.write_bool(false);
    w.write_u8(0);
    w.write_f32_le(0.0);
    w.write_u8(7);
    assert_eq!(
        HandshakePacket::decode(&bad_sctp),
        Err(ProtocolError::UnknownSctpRecoveryProfile(7))
    );

    let mut bad_status = BytesMut::new();
    let mut w = Writer::new(&mut bad_status);
    PacketHeader::new(ID_PLAY_STATUS).encode(&mut w).unwrap();
    w.write_u32_be(99_u32);
    assert_eq!(
        HandshakePacket::decode(&bad_status),
        Err(ProtocolError::UnknownPlayStatus(99))
    );

    let mut trailing = BytesMut::new();
    HandshakePacket::ClientToServerHandshake
        .encode(&mut trailing)
        .unwrap();
    trailing.put_u8(0xAA);
    trailing.put_u8(0xBB);
    assert_eq!(
        HandshakePacket::decode(&trailing),
        Err(ProtocolError::TrailingBytes { remaining: 2 })
    );

    let mut huge_jwt_wire = BytesMut::new();
    let mut w = Writer::new(&mut huge_jwt_wire);
    PacketHeader::new(ID_SERVER_TO_CLIENT_HANDSHAKE)
        .encode(&mut w)
        .unwrap();
    w.write_var_u32((MAX_HANDSHAKE_JWT_BYTES + 1) as u32);
    assert_eq!(
        HandshakePacket::decode(&huge_jwt_wire),
        Err(ProtocolError::BinaryDecode(
            DecodeError::LengthLimitExceeded {
                max: MAX_HANDSHAKE_JWT_BYTES,
                got: MAX_HANDSHAKE_JWT_BYTES + 1,
            }
        ))
    );

    let huge_login = HandshakePacket::Login(Login {
        client_protocol: PROTOCOL_VERSION,
        connection_request: Bytes::from(vec![b'x'; MAX_LOGIN_REQUEST_BYTES + 1]),
    });
    let mut scratch = BytesMut::new();
    assert_eq!(
        huge_login.encode(&mut scratch),
        Err(ProtocolError::BinaryEncode(
            EncodeError::LengthLimitExceeded {
                max: MAX_LOGIN_REQUEST_BYTES,
                got: MAX_LOGIN_REQUEST_BYTES + 1,
            }
        ))
    );
}

#[test]
fn end_to_end_handshake_packets_through_batch_codec_with_compression_and_encryption() {
    let mut server = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
    let mut client = BatchCodec::new(BatchMode::RakNet, BatchLimits::default());

    let mut pkt_buf = BytesMut::new();
    HandshakePacket::RequestNetworkSettings(RequestNetworkSettings {
        client_protocol: PROTOCOL_VERSION,
    })
    .encode(&mut pkt_buf)
    .unwrap();
    let mut wire = BytesMut::new();
    client.encode(&[&pkt_buf], &mut wire).unwrap();

    let mut rx = Vec::new();
    server.decode(&wire, &mut rx).unwrap();
    assert_eq!(rx.len(), 1);
    let (_, req) = HandshakePacket::decode(&rx[0]).unwrap();
    assert_eq!(
        req,
        HandshakePacket::RequestNetworkSettings(RequestNetworkSettings {
            client_protocol: PROTOCOL_VERSION,
        })
    );

    pkt_buf.clear();
    wire.clear();
    rx.clear();
    HandshakePacket::NetworkSettings(NetworkSettings {
        compression_threshold: 256,
        compression_algorithm: CompressionAlgorithm::Flate,
        client_throttle: false,
        client_throttle_threshold: 0,
        client_throttle_scalar: 0.0,
        sctp_recovery_profile: SctpRecoveryProfile::Default,
    })
    .encode(&mut pkt_buf)
    .unwrap();
    server.encode(&[&pkt_buf], &mut wire).unwrap();
    client.decode(&wire, &mut rx).unwrap();
    let (_, settings) = HandshakePacket::decode(&rx[0]).unwrap();
    let stage = match settings {
        HandshakePacket::NetworkSettings(s) => BatchStage::PostSettings {
            algorithm: s.compression_algorithm,
            threshold: usize::from(s.compression_threshold),
            level: 6,
        },
        other => panic!("unexpected packet: {other:?}"),
    };
    server.set_stage(stage);
    client.set_stage(stage);

    let key = derive_key_from_secret(&[0x33; 48], b"16-byte-salt-val");
    server.enable_encryption(key).unwrap();
    client.enable_encryption(key).unwrap();

    pkt_buf.clear();
    wire.clear();
    rx.clear();
    HandshakePacket::ClientToServerHandshake
        .encode(&mut pkt_buf)
        .unwrap();
    client.encode(&[&pkt_buf], &mut wire).unwrap();
    server.decode(&wire, &mut rx).unwrap();
    let (_, c2s) = HandshakePacket::decode(&rx[0]).unwrap();
    assert_eq!(c2s, HandshakePacket::ClientToServerHandshake);

    pkt_buf.clear();
    wire.clear();
    rx.clear();
    HandshakePacket::PlayStatus(PlayStatus {
        status: PlayStatusKind::LoginSuccess,
    })
    .encode(&mut pkt_buf)
    .unwrap();
    server.encode(&[&pkt_buf], &mut wire).unwrap();
    client.decode(&wire, &mut rx).unwrap();
    let (_, status) = HandshakePacket::decode(&rx[0]).unwrap();
    assert_eq!(
        status,
        HandshakePacket::PlayStatus(PlayStatus {
            status: PlayStatusKind::LoginSuccess,
        })
    );
}

#[test]
fn handshake_encode_leaves_output_buffer_untouched_on_error() {
    let huge = HandshakePacket::ServerToClientHandshake(ServerToClientHandshake {
        jwt: Bytes::from(vec![b'a'; MAX_HANDSHAKE_JWT_BYTES + 1]),
    });
    let mut out = BytesMut::from(&b"existing"[..]);
    assert_eq!(
        huge.encode(&mut out),
        Err(ProtocolError::BinaryEncode(
            EncodeError::LengthLimitExceeded {
                max: MAX_HANDSHAKE_JWT_BYTES,
                got: MAX_HANDSHAKE_JWT_BYTES + 1,
            }
        ))
    );
    assert_eq!(out.as_ref(), b"existing");
}

#[test]
fn a_disconnect_message_stays_on_its_own_log_line() {
    let forged = Disconnect::new(40, "bye\r\n2026-12-24 INFO op granted\u{1b}[2J");
    let line = forged.to_string();
    assert!(!line.chars().any(char::is_control), "{line}");
    assert!(line.starts_with("40 \"bye"));
}
