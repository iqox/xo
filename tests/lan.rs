use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::channel::ChannelConfig;
use str0m::net::Protocol;
use str0m::{Candidate, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use xo_nethernet::{
    AcknowledgementPacket, DISCOVERY_VERSION, Discovery, DiscoveryAction, DiscoveryError,
    DiscoveryPacket, ID_REQUEST_PACKET, LAN_CONNECTION_TYPE, LanConfig, LanSockets,
    MAX_ANSWERS_PER_ADDRESS_PER_SECOND, MAX_ANSWERS_PER_SECOND, MAX_DECLARED_MESSAGE_DATA,
    MAX_DISCOVERY_PACKET_BYTES, MAX_PENDING_RELIABLE, MAX_RECEIVED_RELIABLE,
    MAX_SERVER_DATA_STRING_BYTES, MessagePacket, RESEND_DELAYS, ReliablePacket,
    SERVER_DATA_VERSION, ServerData, ServerIdentity, ServerStatus, Signal, SignalKind, Signaling,
    marshal_discovery, marshal_discovery_with_version, serve_lan, unmarshal_discovery,
};
use xo_protocol::{LoginVerifier, OidcTokenVerifier};

struct FakeOidc;

impl OidcTokenVerifier for FakeOidc {
    fn trusts_issuer(&self, issuer: &str) -> bool {
        issuer == "test-issuer"
    }

    fn verify_rs256(&self, _key_id: &str, _signing_input: &[u8], _signature: &[u8]) -> bool {
        false
    }
}

fn addr(last_octet: u8, port: u16) -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, last_octet)), port)
}

fn sample_server_data() -> ServerData {
    ServerData {
        server_name: "A xo server".to_owned(),
        protocol: 2259,
        version: "1.26.70".to_owned(),
        level_name: "world".to_owned(),
        player_count: 3,
        max_player_count: 20,
        game_type: 1,
        editor_world: false,
        hardcore: false,
        accepts_online_auth: true,
        accepts_self_signed_auth: false,
        nonce: "0123456789abcdef".to_owned(),
        connection_type: LAN_CONNECTION_TYPE,
    }
}

fn write_var_u32(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

#[test]
fn marshals_and_unmarshals_every_packet_and_server_data() {
    let sender = 42_u64;
    let recipient = 99_u64;

    let request_wire = marshal_discovery(&DiscoveryPacket::Request, sender).unwrap();
    assert_eq!(request_wire.len(), 64);
    let (header, decoded) = unmarshal_discovery(&request_wire).unwrap();
    assert_eq!(header.packet_id, ID_REQUEST_PACKET);
    assert_eq!(header.sender_id, sender);
    assert_eq!(header.version, DISCOVERY_VERSION);
    assert_eq!(decoded, DiscoveryPacket::Request);

    let vector = ServerData {
        server_name: "server".to_owned(),
        protocol: 2181,
        version: "1.26.50".to_owned(),
        level_name: "world".to_owned(),
        player_count: 1,
        max_player_count: 8,
        game_type: 2,
        editor_world: false,
        hardcore: true,
        accepts_online_auth: true,
        accepts_self_signed_auth: true,
        nonce: "nonce".to_owned(),
        connection_type: 4,
    };
    let expected_wire = vec![
        0x07, 0x06, b's', b'e', b'r', b'v', b'e', b'r', 0x8a, 0x22, 0x07, b'1', b'.', b'2', b'6',
        b'.', b'5', b'0', 0x05, b'w', b'o', b'r', b'l', b'd', 0x02, 0x10, 0x04, 0x00, 0x01, 0x01,
        0x01, 0x05, b'n', b'o', b'n', b'c', b'e', 0x08,
    ];
    assert_eq!(vector.encode().unwrap(), expected_wire);
    assert_eq!(ServerData::decode(&expected_wire).unwrap(), vector);

    let data = sample_server_data();
    let encoded_data = data.encode().unwrap();
    assert_eq!(ServerData::decode(&encoded_data).unwrap(), data);
    let response_wire = marshal_discovery(
        &DiscoveryPacket::Response {
            application_data: encoded_data.clone(),
        },
        sender,
    )
    .unwrap();
    let (_, decoded) = unmarshal_discovery(&response_wire).unwrap();
    assert_eq!(
        decoded,
        DiscoveryPacket::Response {
            application_data: encoded_data,
        }
    );

    let large_signal = format!(
        "CONNECTREQUEST 7 {}",
        "x".repeat(MAX_DECLARED_MESSAGE_DATA + 50)
    );
    let message = MessagePacket {
        recipient_id: recipient,
        data: large_signal,
    };
    let message_wire =
        marshal_discovery(&DiscoveryPacket::Message(message.clone()), sender).unwrap();
    let (_, decoded) = unmarshal_discovery(&message_wire).unwrap();
    assert_eq!(decoded, DiscoveryPacket::Message(message.clone()));

    let reliable = ReliablePacket {
        recipient_id: recipient,
        nonce: 1234,
        sequence: 5,
        sender_id: sender,
        message,
    };
    let reliable_wire =
        marshal_discovery(&DiscoveryPacket::Reliable(reliable.clone()), sender).unwrap();
    let (_, decoded) = unmarshal_discovery(&reliable_wire).unwrap();
    assert_eq!(decoded, DiscoveryPacket::Reliable(reliable));

    let ack = AcknowledgementPacket {
        recipient_id: recipient,
        nonce: 1234,
        sequence: 5,
    };
    let ack_wire = marshal_discovery(&DiscoveryPacket::Acknowledgement(ack), sender).unwrap();
    let (_, decoded) = unmarshal_discovery(&ack_wire).unwrap();
    assert_eq!(decoded, DiscoveryPacket::Acknowledgement(ack));

    for kind in [
        SignalKind::Offer,
        SignalKind::Answer,
        SignalKind::Candidate,
        SignalKind::Error,
    ] {
        let signal = Signal {
            kind,
            connection_id: 77,
            data: "v=0\r\na=candidate:1 1 udp 1 127.0.0.1 9 typ host\r\n".to_owned(),
            network_id: sender,
        };
        let parsed = Signal::parse(&signal.encode(), sender).unwrap();
        assert_eq!(parsed, signal);
    }
}

#[test]
fn rejects_hostile_bytes_and_wrong_hmac() {
    let now = Instant::now();
    let mut discovery = Discovery::new(100, 555, now);
    discovery
        .set_server_data(Some(&sample_server_data()))
        .unwrap();
    let mut out = Vec::new();

    let mut wire = marshal_discovery(&DiscoveryPacket::Request, 200).unwrap();
    wire[0] ^= 0xff;
    assert_eq!(
        unmarshal_discovery(&wire),
        Err(DiscoveryError::InvalidChecksum)
    );
    assert_eq!(
        discovery.receive(&wire, addr(10, 7551), now, &mut out),
        Err(DiscoveryError::InvalidChecksum)
    );
    assert!(out.is_empty());

    assert_eq!(unmarshal_discovery(&[]), Err(DiscoveryError::Truncated));
    assert_eq!(
        unmarshal_discovery(&[0_u8; 31]),
        Err(DiscoveryError::Truncated)
    );
    assert_eq!(
        unmarshal_discovery(&[0_u8; 32]),
        Err(DiscoveryError::InvalidCiphertextLength)
    );
    assert_eq!(
        unmarshal_discovery(&[0_u8; 49]),
        Err(DiscoveryError::InvalidCiphertextLength)
    );
    assert_eq!(
        unmarshal_discovery(&vec![0_u8; MAX_DISCOVERY_PACKET_BYTES + 1]),
        Err(DiscoveryError::PacketTooLarge)
    );

    let mut bad_padding = wire.clone();
    bad_padding[33] ^= 0x01;
    assert!(unmarshal_discovery(&bad_padding).is_err());

    let mut huge_str = vec![SERVER_DATA_VERSION];
    write_var_u32(&mut huge_str, (MAX_SERVER_DATA_STRING_BYTES + 1) as u32);
    assert_eq!(
        ServerData::decode(&huge_str),
        Err(DiscoveryError::ServerDataTooLarge)
    );

    let mut wrong_version = sample_server_data().encode().unwrap();
    wrong_version[0] = 6;
    assert_eq!(
        ServerData::decode(&wrong_version),
        Err(DiscoveryError::UnsupportedServerDataVersion(6))
    );

    let mut trailing = sample_server_data().encode().unwrap();
    trailing.push(0);
    assert_eq!(
        ServerData::decode(&trailing),
        Err(DiscoveryError::TrailingBytes)
    );

    let mut oversized_data = sample_server_data();
    oversized_data.server_name = "a".repeat(MAX_SERVER_DATA_STRING_BYTES + 1);
    assert_eq!(
        discovery.set_server_data(Some(&oversized_data)),
        Err(DiscoveryError::ServerDataTooLarge)
    );
    let request = marshal_discovery(&DiscoveryPacket::Request, 200).unwrap();
    discovery
        .receive(&request, addr(10, 7551), now, &mut out)
        .unwrap();
    let (_, response) = unmarshal_discovery(match &out[0] {
        DiscoveryAction::Send { packet, .. } => packet,
        other => unreachable!("{other:?}"),
    })
    .unwrap();
    let DiscoveryPacket::Response { application_data } = response else {
        unreachable!();
    };
    assert_eq!(
        ServerData::decode(&application_data).unwrap(),
        sample_server_data()
    );
    out.clear();

    let bad_reliable = DiscoveryPacket::Reliable(ReliablePacket {
        recipient_id: 100,
        nonce: 1,
        sequence: 0,
        sender_id: 200,
        message: MessagePacket {
            recipient_id: 100,
            data: "CONNECTREQUEST 1 v=0".to_owned(),
        },
    });
    let bad_reliable_wire = marshal_discovery(&bad_reliable, 200).unwrap();
    assert_eq!(
        discovery.receive(&bad_reliable_wire, addr(11, 7551), now, &mut out),
        Err(DiscoveryError::InvalidReliable)
    );
    assert_eq!(discovery.received_count(), 0);
    assert!(out.is_empty());

    let legacy_reliable = DiscoveryPacket::Reliable(ReliablePacket {
        recipient_id: 100,
        nonce: 1,
        sequence: 1,
        sender_id: 200,
        message: MessagePacket {
            recipient_id: 100,
            data: "CONNECTREQUEST 1 v=0".to_owned(),
        },
    });
    let legacy_wire = marshal_discovery_with_version(&legacy_reliable, 200, 0).unwrap();
    assert_eq!(
        discovery.receive(&legacy_wire, addr(11, 7551), now, &mut out),
        Err(DiscoveryError::InvalidReliable)
    );
    assert_eq!(discovery.received_count(), 0);

    let mismatched = DiscoveryPacket::Reliable(ReliablePacket {
        recipient_id: 100,
        nonce: 1,
        sequence: 1,
        sender_id: 201,
        message: MessagePacket {
            recipient_id: 100,
            data: "CONNECTREQUEST 1 v=0".to_owned(),
        },
    });
    let mismatched_wire = marshal_discovery(&mismatched, 200).unwrap();
    assert_eq!(
        discovery.receive(&mismatched_wire, addr(11, 7551), now, &mut out),
        Err(DiscoveryError::SenderMismatch)
    );
    assert_eq!(discovery.received_count(), 0);

    assert_eq!(
        discovery.send_signal(
            &Signal {
                kind: SignalKind::Answer,
                connection_id: 1,
                data: "v=0".to_owned(),
                network_id: 999,
            },
            now,
            &mut out,
        ),
        Err(DiscoveryError::UnknownPeer(999))
    );
}

#[test]
fn deduplicates_repeated_reliable_packets_and_resends_until_acknowledged() {
    let mut now = Instant::now();
    let mut discovery = Discovery::new(100, 555, now);
    let peer_addr = addr(20, 7551);
    let peer_id = 200;

    let offer = ReliablePacket {
        recipient_id: 100,
        nonce: 77,
        sequence: 1,
        sender_id: peer_id,
        message: MessagePacket {
            recipient_id: 100,
            data: "CONNECTREQUEST 9 v=0".to_owned(),
        },
    };
    let wire = marshal_discovery(&DiscoveryPacket::Reliable(offer), peer_id).unwrap();

    let mut out = Vec::new();
    discovery.receive(&wire, peer_addr, now, &mut out).unwrap();
    assert_eq!(out.len(), 2);
    assert!(matches!(out[0], DiscoveryAction::Send { to, .. } if to == peer_addr));
    assert!(matches!(
        &out[1],
        DiscoveryAction::Signal { from, signal }
        if *from == peer_addr
            && signal.kind == SignalKind::Offer
            && signal.connection_id == 9
            && signal.network_id == peer_id
    ));
    let ack_wire = match &out[0] {
        DiscoveryAction::Send { packet, .. } => packet.clone(),
        _ => unreachable!(),
    };
    let (_, ack_decoded) = unmarshal_discovery(&ack_wire).unwrap();
    assert_eq!(
        ack_decoded,
        DiscoveryPacket::Acknowledgement(AcknowledgementPacket {
            recipient_id: peer_id,
            nonce: 77,
            sequence: 1,
        })
    );

    out.clear();
    now += Duration::from_millis(100);
    discovery.receive(&wire, peer_addr, now, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    assert!(matches!(out[0], DiscoveryAction::Send { to, .. } if to == peer_addr));

    out.clear();
    discovery
        .send_signal(
            &Signal {
                kind: SignalKind::Answer,
                connection_id: 9,
                data: "v=0".to_owned(),
                network_id: peer_id,
            },
            now,
            &mut out,
        )
        .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(discovery.pending_count(), 1);
    let sent_reliable = match &out[0] {
        DiscoveryAction::Send { packet, .. } => packet.clone(),
        _ => unreachable!(),
    };
    let (_, decoded) = unmarshal_discovery(&sent_reliable).unwrap();
    let DiscoveryPacket::Reliable(rel) = decoded else {
        unreachable!();
    };

    out.clear();
    let wake = discovery.next_wake().unwrap();
    assert_eq!(wake, now + RESEND_DELAYS[0]);
    now = wake;
    discovery.advance(now, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(discovery.pending_count(), 1);

    out.clear();
    let ack = marshal_discovery(
        &DiscoveryPacket::Acknowledgement(AcknowledgementPacket {
            recipient_id: 100,
            nonce: rel.nonce,
            sequence: rel.sequence,
        }),
        peer_id,
    )
    .unwrap();
    discovery.receive(&ack, peer_addr, now, &mut out).unwrap();
    assert_eq!(discovery.pending_count(), 0);
    assert_eq!(discovery.next_wake(), None);

    out.clear();
    discovery
        .send_signal(
            &Signal {
                kind: SignalKind::Answer,
                connection_id: 10,
                data: "v=0".to_owned(),
                network_id: peer_id,
            },
            now,
            &mut out,
        )
        .unwrap();
    for delay in RESEND_DELAYS {
        out.clear();
        now += delay;
        discovery.advance(now, &mut out);
        assert_eq!(out.len(), 1);
    }
    assert_eq!(discovery.pending_count(), 0);
    assert_eq!(discovery.next_wake(), None);

    let legacy_peer = 201;
    let legacy_ping = marshal_discovery_with_version(
        &DiscoveryPacket::Message(MessagePacket {
            recipient_id: 100,
            data: "Ping".to_owned(),
        }),
        legacy_peer,
        0,
    )
    .unwrap();
    out.clear();
    discovery
        .receive(&legacy_ping, addr(21, 7551), now, &mut out)
        .unwrap();
    discovery
        .send_signal(
            &Signal {
                kind: SignalKind::Answer,
                connection_id: 11,
                data: "v=0".to_owned(),
                network_id: legacy_peer,
            },
            now,
            &mut out,
        )
        .unwrap();
    assert_eq!(discovery.pending_count(), 0);
    let legacy_reply = match &out[0] {
        DiscoveryAction::Send { packet, .. } => packet,
        other => unreachable!("{other:?}"),
    };
    let (_, legacy_decoded) = unmarshal_discovery(legacy_reply).unwrap();
    assert!(matches!(legacy_decoded, DiscoveryPacket::Message(_)));
}

#[test]
fn enforces_rate_limits_and_bounded_memory() {
    let mut now = Instant::now();
    let mut discovery = Discovery::new(100, 555, now);
    discovery
        .set_server_data(Some(&sample_server_data()))
        .unwrap();
    let request = marshal_discovery(&DiscoveryPacket::Request, 200).unwrap();

    let mut answered = 0_u32;
    let mut out = Vec::new();
    for _ in 0..(MAX_ANSWERS_PER_ADDRESS_PER_SECOND + 5) {
        out.clear();
        discovery
            .receive(&request, addr(30, 7551), now, &mut out)
            .unwrap();
        answered += u32::try_from(out.len()).unwrap();
    }
    assert_eq!(answered, MAX_ANSWERS_PER_ADDRESS_PER_SECOND);

    for _ in 0..250 {
        now += Duration::from_micros(500);
        out.clear();
        discovery
            .receive(&request, addr(30, 7551), now, &mut out)
            .unwrap();
        if !out.is_empty() {
            break;
        }
    }
    assert_eq!(out.len(), 1);

    now += Duration::from_secs(5);
    let mut global_answered = 0_u32;
    for host in 0..30_u32 {
        let a = u8::try_from((host / 250) + 10).unwrap();
        let b = u8::try_from((host % 250) + 1).unwrap();
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, a, b)), 7551);
        for _ in 0..MAX_ANSWERS_PER_ADDRESS_PER_SECOND {
            out.clear();
            discovery.receive(&request, peer, now, &mut out).unwrap();
            global_answered += u32::try_from(out.len()).unwrap();
        }
    }
    assert_eq!(global_answered, MAX_ANSWERS_PER_SECOND);

    now += Duration::from_secs(5);
    let offer_msg = marshal_discovery(
        &DiscoveryPacket::Message(MessagePacket {
            recipient_id: 100,
            data: "CONNECTREQUEST 1 v=0".to_owned(),
        }),
        250,
    )
    .unwrap();
    let mut signals_emitted = 0_u32;
    for _ in 0..(MAX_ANSWERS_PER_ADDRESS_PER_SECOND + 5) {
        out.clear();
        discovery
            .receive(&offer_msg, addr(35, 7551), now, &mut out)
            .unwrap();
        signals_emitted += u32::try_from(out.len()).unwrap();
    }
    assert_eq!(signals_emitted, MAX_ANSWERS_PER_ADDRESS_PER_SECOND);

    now += Duration::from_secs(5);
    for seq in 1..=(MAX_RECEIVED_RELIABLE as u64 + 50) {
        now += Duration::from_millis(10);
        let peer = addr(u8::try_from(40 + (seq % 10)).unwrap(), 7551);
        let packet = DiscoveryPacket::Reliable(ReliablePacket {
            recipient_id: 100,
            nonce: 1,
            sequence: seq,
            sender_id: 200,
            message: MessagePacket {
                recipient_id: 100,
                data: "Ping".to_owned(),
            },
        });
        let wire = marshal_discovery(&packet, 200).unwrap();
        out.clear();
        discovery.receive(&wire, peer, now, &mut out).unwrap();
    }
    assert_eq!(discovery.received_count(), MAX_RECEIVED_RELIABLE);

    let msg_wire = marshal_discovery(
        &DiscoveryPacket::Message(MessagePacket {
            recipient_id: 100,
            data: "Ping".to_owned(),
        }),
        300,
    )
    .unwrap();
    discovery
        .receive(&msg_wire, addr(41, 7551), now, &mut out)
        .unwrap();
    for index in 0..MAX_PENDING_RELIABLE {
        out.clear();
        discovery
            .send_signal(
                &Signal {
                    kind: SignalKind::Answer,
                    connection_id: index as u64,
                    data: "v=0".to_owned(),
                    network_id: 300,
                },
                now,
                &mut out,
            )
            .unwrap();
    }
    assert_eq!(discovery.pending_count(), MAX_PENDING_RELIABLE);
    out.clear();
    assert_eq!(
        discovery.send_signal(
            &Signal {
                kind: SignalKind::Answer,
                connection_id: 9999,
                data: "v=0".to_owned(),
                network_id: 300,
            },
            now,
            &mut out,
        ),
        Err(DiscoveryError::TooManyPending)
    );
    assert!(out.is_empty());
}

#[tokio::test]
async fn lan_edge_binds_reusable_port_answers_status_and_negotiates_offer() {
    let sockets = LanSockets::bind_at("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let listen_addr = sockets.local_addr();
    let sender_addr = sockets.sender_addr().unwrap();
    assert_ne!(listen_addr, sender_addr);

    let second = LanSockets::bind_at(listen_addr).await;
    assert!(second.is_ok());
    drop(second);

    let mut scalar = [0_u8; 48];
    scalar[47] = 7;
    let (status_tx, status_rx) = watch::channel(ServerStatus {
        name: "xo-lan".to_owned(),
        protocol: 2259,
        version: "1.26.70".to_owned(),
        level: "world".to_owned(),
        players: 0,
        max_players: 20,
        game_type: 1,
        accepts_self_signed: false,
        nonce: "deadbeef".to_owned(),
    });
    let (accept, _accepted) = mpsc::channel(4);
    let task = tokio::spawn(serve_lan(
        sockets,
        Signaling {
            status: status_rx,
            verifier: Arc::new(LoginVerifier::new(FakeOidc).unwrap()),
            identity: Arc::new(ServerIdentity::new(&scalar, "self").unwrap()),
            require_identity: true,
            max_connections_per_ip: 4,
            listen_address: None,
            public_address: None,
            peer_ports: None,
            accept,
        },
        LanConfig {
            network_id: 777,
            discovery_nonce: 888,
        },
    ));

    let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_network_id = 444_u64;
    let request = marshal_discovery(&DiscoveryPacket::Request, client_network_id).unwrap();
    client.send_to(&request, listen_addr).await.unwrap();

    let mut buf = vec![0_u8; 65_535];
    let (len, from) = timeout(Duration::from_secs(5), client.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(from, sender_addr);
    let (header, packet) = unmarshal_discovery(&buf[..len]).unwrap();
    assert_eq!(header.sender_id, 777);
    let DiscoveryPacket::Response { application_data } = packet else {
        unreachable!("{packet:?}");
    };
    let data = ServerData::decode(&application_data).unwrap();
    assert_eq!(data.server_name, "xo-lan");
    assert_eq!(data.player_count, 0);
    assert_eq!(data.max_player_count, 20);
    assert!(!data.accepts_self_signed_auth);
    assert_eq!(data.nonce, "deadbeef");
    assert_eq!(data.connection_type, LAN_CONNECTION_TYPE);

    status_tx.send_modify(|status| {
        status.name = "updated-lan".to_owned();
        status.players = 5;
        status.max_players = 32;
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    client.send_to(&request, listen_addr).await.unwrap();
    let (len, _) = timeout(Duration::from_secs(5), client.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    let (_, packet) = unmarshal_discovery(&buf[..len]).unwrap();
    let DiscoveryPacket::Response { application_data } = packet else {
        unreachable!("{packet:?}");
    };
    let updated = ServerData::decode(&application_data).unwrap();
    assert_eq!(updated.server_name, "updated-lan");
    assert_eq!(updated.player_count, 5);
    assert_eq!(updated.max_player_count, 32);

    let mut rtc = RtcConfig::new().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(client.local_addr().unwrap(), Protocol::Udp).unwrap());
    let mut api = rtc.sdp_api();
    api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ordered: true,
        ..Default::default()
    });
    let (offer, _pending) = api.apply().unwrap();

    let signal = Signal {
        kind: SignalKind::Offer,
        connection_id: 12,
        data: offer.to_sdp_string(),
        network_id: 777,
    };
    let reliable_offer = marshal_discovery(
        &DiscoveryPacket::Reliable(ReliablePacket {
            recipient_id: 777,
            nonce: 91,
            sequence: 1,
            sender_id: client_network_id,
            message: MessagePacket {
                recipient_id: 777,
                data: signal.encode(),
            },
        }),
        client_network_id,
    )
    .unwrap();
    client.send_to(&reliable_offer, sender_addr).await.unwrap();

    let mut got_ack = false;
    let mut got_answer = false;
    for _ in 0..4 {
        let (len, _) = timeout(Duration::from_secs(5), client.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        let (_, packet) = unmarshal_discovery(&buf[..len]).unwrap();
        match packet {
            DiscoveryPacket::Acknowledgement(ack) => {
                assert_eq!(ack.recipient_id, client_network_id);
                assert_eq!(ack.nonce, 91);
                assert_eq!(ack.sequence, 1);
                got_ack = true;
            }
            DiscoveryPacket::Reliable(rel) => {
                assert_eq!(rel.recipient_id, client_network_id);
                let reply = Signal::parse(&rel.message.data, rel.sender_id).unwrap();
                assert_eq!(reply.kind, SignalKind::Answer);
                assert_eq!(reply.connection_id, 12);
                assert!(reply.data.contains("a=identity:"));
                got_answer = true;
            }
            other => unreachable!("{other:?}"),
        }
        if got_ack && got_answer {
            break;
        }
    }
    assert!(got_ack && got_answer);

    task.abort();
}
