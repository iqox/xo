use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use tokio::net::UdpSocket;
use tokio::time::{sleep, timeout};
use xo_binary::Writer;
use xo_raknet::{
    AckKind, COOKIE_ROTATION_MS, ConnectedPacket, CookieJar, DATAGRAM_VALID_FLAG, Datagram, Frame,
    ListenerConfig, MAX_ORDER_PENDING_BYTES, OfflinePacket, RAKNET_MAGIC, RAKNET_PROTOCOL_VERSION,
    RATE_WINDOW_MS, RakNetListener, Reassembler, Reliability, Seq24, ServerAdvertisement,
    SplitHeader, decode_connected, decode_datagram, decode_offline, default_system_addresses,
    encode_ack, encode_connected, encode_datagram, encode_offline, split_payload,
};

fn sample_advertisement(online: u32) -> ServerAdvertisement {
    ServerAdvertisement {
        motd: "xo test".to_owned(),
        protocol: 2259,
        version: "1.26.70".to_owned(),
        online_players: online,
        max_players: 10,
        server_guid: 42_4242,
        sub_motd: "xo".to_owned(),
        gamemode: "Survival".to_owned(),
        port_v4: 19132,
        port_v6: 19133,
    }
}

fn loopback() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

async fn send_offline_packet(socket: &UdpSocket, target: SocketAddr, packet: &OfflinePacket) {
    let mut buf = BytesMut::new();
    encode_offline(packet, &mut Writer::new(&mut buf)).unwrap();
    socket.send_to(&buf, target).await.unwrap();
}

async fn recv_offline_packet(socket: &UdpSocket, expect_cookie: bool) -> OfflinePacket {
    let mut buf = [0_u8; 2048];
    let (len, _) = timeout(Duration::from_secs(2), socket.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    decode_offline(&buf[..len], expect_cookie).unwrap()
}

struct TestClient {
    socket: UdpSocket,
    server: SocketAddr,
    mtu: u16,
    seq: Seq24,
    reliable_idx: Seq24,
    order_idx: Seq24,
    split_id: u16,
    reassembler: Reassembler,
}

impl TestClient {
    async fn connect(server: SocketAddr, client_guid: i64, enable_cookies: bool) -> Self {
        let socket = UdpSocket::bind(loopback()).await.unwrap();
        Self::connect_from(socket, server, client_guid, enable_cookies).await
    }

    async fn connect_from(
        socket: UdpSocket,
        server: SocketAddr,
        client_guid: i64,
        enable_cookies: bool,
    ) -> Self {
        send_offline_packet(
            &socket,
            server,
            &OfflinePacket::OpenConnectionRequest1 {
                protocol_version: RAKNET_PROTOCOL_VERSION,
                mtu: 1400,
            },
        )
        .await;

        let OfflinePacket::OpenConnectionReply1 { cookie, mtu, .. } =
            recv_offline_packet(&socket, false).await
        else {
            panic!("expected OpenConnectionReply1");
        };

        send_offline_packet(
            &socket,
            server,
            &OfflinePacket::OpenConnectionRequest2 {
                cookie: if enable_cookies { cookie } else { None },
                client_supports_security: enable_cookies,
                server_address: server,
                mtu,
                client_guid,
            },
        )
        .await;

        let OfflinePacket::OpenConnectionReply2 { mtu, .. } =
            recv_offline_packet(&socket, false).await
        else {
            panic!("expected OpenConnectionReply2");
        };

        let mut client = Self {
            socket,
            server,
            mtu,
            seq: Seq24::new(0),
            reliable_idx: Seq24::new(0),
            order_idx: Seq24::new(0),
            split_id: 0,
            reassembler: Reassembler::new(),
        };

        let mut req_buf = BytesMut::new();
        encode_connected(
            &ConnectedPacket::ConnectionRequest {
                client_guid,
                request_time: 100,
                secure: false,
            },
            &mut Writer::new(&mut req_buf),
        );
        client.send_payload(req_buf.freeze()).await;

        let accepted_raw = client.recv_raw_payload().await;
        let ConnectedPacket::ConnectionRequestAccepted {
            ping_time,
            pong_time,
            ..
        } = decode_connected(&accepted_raw).unwrap()
        else {
            panic!("expected ConnectionRequestAccepted");
        };

        let mut new_conn_buf = BytesMut::new();
        encode_connected(
            &ConnectedPacket::NewIncomingConnection {
                server_address: server,
                system_addresses: default_system_addresses(),
                ping_time,
                pong_time,
            },
            &mut Writer::new(&mut new_conn_buf),
        );
        client.send_payload(new_conn_buf.freeze()).await;
        client
    }

    async fn send_payload(&mut self, payload: Bytes) {
        let parts = split_payload(payload, self.mtu).unwrap();
        let split_count = parts.len();
        let order_index = self.order_idx;
        self.order_idx = order_index.next();
        let split_id = if split_count > 1 {
            let id = self.split_id;
            self.split_id = self.split_id.wrapping_add(1);
            Some(id)
        } else {
            None
        };

        for (idx, part) in parts.into_iter().enumerate() {
            let seq = self.seq;
            self.seq = seq.next();
            let rel = self.reliable_idx;
            self.reliable_idx = rel.next();
            let split = split_id.map(|id| SplitHeader {
                count: split_count as u32,
                id,
                index: idx as u32,
            });
            let datagram = Datagram {
                sequence: seq,
                frames: vec![Frame {
                    reliability: Reliability::ReliableOrdered,
                    reliable_index: Some(rel),
                    sequence_index: None,
                    order_index: Some(order_index),
                    order_channel: 0,
                    split,
                    payload: part,
                }],
            };
            let mut wire = BytesMut::new();
            encode_datagram(&datagram, &mut Writer::new(&mut wire)).unwrap();
            self.socket.send_to(&wire, self.server).await.unwrap();
        }
    }

    async fn recv_raw_payload(&mut self) -> Bytes {
        let mut buf = [0_u8; 2048];
        loop {
            let (len, _) = timeout(Duration::from_secs(2), self.socket.recv_from(&mut buf))
                .await
                .unwrap()
                .unwrap();
            let flags = buf[0];
            if (flags & DATAGRAM_VALID_FLAG) == 0 || (flags & 0x60) != 0 {
                continue;
            }
            let datagram = decode_datagram(Bytes::copy_from_slice(&buf[..len])).unwrap();
            let mut ack_buf = BytesMut::new();
            encode_ack(
                AckKind::Ack,
                &[datagram.sequence],
                self.mtu,
                &mut Writer::new(&mut ack_buf),
            );
            self.socket.send_to(&ack_buf, self.server).await.unwrap();

            for frame in datagram.frames {
                let assembled = match frame.split {
                    Some(split) => match self.reassembler.push(split, frame.payload, 0).unwrap() {
                        Some(full) => full,
                        None => continue,
                    },
                    None => frame.payload,
                };
                return assembled;
            }
        }
    }
}

#[test]
fn cookie_jar_issues_verifies_and_rotates() {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), 19132);
    let other = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)), 19132);
    let mut jar = CookieJar::new(0);
    let first = jar.issue(addr);

    assert!(jar.verify(addr, first));
    assert!(!jar.verify(other, first));

    jar.maybe_rotate(COOKIE_ROTATION_MS - 1);
    assert!(jar.verify(addr, first));

    jar.maybe_rotate(COOKIE_ROTATION_MS);
    assert!(jar.verify(addr, first));

    jar.rotate(COOKIE_ROTATION_MS * 2);
    assert!(!jar.verify(addr, first));
}

#[tokio::test]
async fn listener_answers_ping_and_updates_advertisement_live() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let client = UdpSocket::bind(loopback()).await.unwrap();

    send_offline_packet(
        &client,
        listener.local_addr(),
        &OfflinePacket::UnconnectedPing {
            ping_time: 1234,
            client_guid: 99,
        },
    )
    .await;

    let OfflinePacket::UnconnectedPong {
        ping_time,
        server_guid,
        data,
    } = recv_offline_packet(&client, false).await
    else {
        panic!("expected UnconnectedPong");
    };
    assert_eq!(ping_time, 1234);
    assert_eq!(server_guid, 42_4242);
    assert_eq!(data, sample_advertisement(0).format());

    listener.set_advertisement(&sample_advertisement(7));
    send_offline_packet(
        &client,
        listener.local_addr(),
        &OfflinePacket::UnconnectedPing {
            ping_time: 5678,
            client_guid: 99,
        },
    )
    .await;

    let OfflinePacket::UnconnectedPong { data, .. } = recv_offline_packet(&client, false).await
    else {
        panic!("expected UnconnectedPong");
    };
    assert_eq!(data, sample_advertisement(7).format());

    listener.close().await;
}

#[tokio::test]
async fn listener_handshake_with_cookies_and_bidirectional_payloads() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();

    let forged = UdpSocket::bind(loopback()).await.unwrap();
    send_offline_packet(
        &forged,
        addr,
        &OfflinePacket::OpenConnectionRequest2 {
            cookie: Some(0xDEAD_BEEF),
            client_supports_security: true,
            server_address: addr,
            mtu: 1400,
            client_guid: 111,
        },
    )
    .await;
    let mut probe = [0_u8; 64];
    assert!(
        timeout(Duration::from_millis(80), forged.recv_from(&mut probe))
            .await
            .is_err()
    );

    let mut client = TestClient::connect(addr, 9001, true).await;
    let mut conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(conn.client_guid(), 9001);
    assert_eq!(conn.mtu(), 1400);

    let small = Bytes::from_static(b"\xfe\x01hello");
    client.send_payload(small.clone()).await;
    assert_eq!(
        timeout(Duration::from_secs(2), conn.recv()).await.unwrap(),
        Some(small)
    );

    let large = Bytes::from(vec![0xab_u8; 4_200]);
    conn.send_reliable(large.clone()).await.unwrap();
    assert_eq!(client.recv_raw_payload().await, large);

    conn.close().await;
    let disconnect_raw = client.recv_raw_payload().await;
    assert_eq!(
        decode_connected(&disconnect_raw).unwrap(),
        ConnectedPacket::DisconnectNotification
    );

    listener.close().await;
}

#[tokio::test]
async fn listener_without_cookies_enforces_max_connections_and_open_ping() {
    let mut config = ListenerConfig::new(sample_advertisement(1));
    config.enable_cookies = false;
    config.max_connections = 1;
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();

    let _first = TestClient::connect(addr, 1, false).await;
    let _conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    let second = UdpSocket::bind(loopback()).await.unwrap();
    let mut open_ping = BytesMut::new();
    open_ping.extend_from_slice(&[0x02]);
    open_ping.extend_from_slice(&999_i64.to_be_bytes());
    open_ping.extend_from_slice(&RAKNET_MAGIC);
    open_ping.extend_from_slice(&2_i64.to_be_bytes());
    second.send_to(&open_ping, addr).await.unwrap();

    let mut drop_buf = [0_u8; 128];
    assert!(
        timeout(Duration::from_millis(80), second.recv_from(&mut drop_buf))
            .await
            .is_err()
    );

    send_offline_packet(
        &second,
        addr,
        &OfflinePacket::OpenConnectionRequest2 {
            cookie: None,
            client_supports_security: false,
            server_address: addr,
            mtu: 1400,
            client_guid: 2,
        },
    )
    .await;

    let OfflinePacket::NoFreeIncomingConnections { server_guid } =
        recv_offline_packet(&second, false).await
    else {
        panic!("expected NoFreeIncomingConnections");
    };
    assert_eq!(server_guid, 42_4242);

    listener.close().await;
}

#[tokio::test]
async fn listener_rejects_incompatible_protocol_version() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let client = UdpSocket::bind(loopback()).await.unwrap();

    send_offline_packet(
        &client,
        listener.local_addr(),
        &OfflinePacket::OpenConnectionRequest1 {
            protocol_version: 9,
            mtu: 1200,
        },
    )
    .await;

    let OfflinePacket::IncompatibleProtocolVersion {
        server_protocol,
        server_guid,
    } = recv_offline_packet(&client, false).await
    else {
        panic!("expected IncompatibleProtocolVersion");
    };
    assert_eq!(server_protocol, RAKNET_PROTOCOL_VERSION);
    assert_eq!(server_guid, 42_4242);

    listener.close().await;
}

#[tokio::test]
async fn listener_close_notifies_active_sessions() {
    let mut config = ListenerConfig::new(sample_advertisement(0));
    config.enable_cookies = false;
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();

    let mut client = TestClient::connect(addr, 55, false).await;
    let mut conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    listener.close().await;

    assert_eq!(
        timeout(Duration::from_secs(2), conn.recv()).await.unwrap(),
        None
    );
    let raw = client.recv_raw_payload().await;
    assert_eq!(
        decode_connected(&raw).unwrap(),
        ConnectedPacket::DisconnectNotification
    );
}

async fn recv_until_disconnect(client: &mut TestClient) {
    loop {
        let raw = client.recv_raw_payload().await;
        if decode_connected(&raw) == Ok(ConnectedPacket::DisconnectNotification) {
            return;
        }
    }
}

#[tokio::test]
async fn one_faulty_peer_does_not_affect_its_address() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let mut neighbour = TestClient::connect(addr, 1, true).await;
    let mut kept = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut faulty = TestClient::connect(addr, 2, true).await;
    let mut dropped = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    let stranger = UdpSocket::bind(loopback()).await.unwrap();
    for seq in 0..16 {
        stranger
            .send_to(&[0x84, seq, 0, 0, 0x60], addr)
            .await
            .unwrap();
        faulty.socket.send_to(&[0x01 | 0x40], addr).await.unwrap();
    }
    recv_until_disconnect(&mut faulty).await;
    assert_eq!(
        timeout(Duration::from_secs(2), dropped.recv())
            .await
            .unwrap(),
        None
    );

    let payload = Bytes::from_static(b"\xfestill here");
    neighbour.send_payload(payload.clone()).await;
    assert_eq!(
        timeout(Duration::from_secs(2), kept.recv()).await.unwrap(),
        Some(payload)
    );
    listener.close().await;
}

#[tokio::test]
async fn an_oversized_datagram_does_not_stop_the_listener() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let mut player = TestClient::connect(addr, 1, true).await;
    let mut connection = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    let attacker = UdpSocket::bind(loopback()).await.unwrap();
    for size in [2_049, 3_000, 65_507] {
        attacker.send_to(&vec![0x84; size], addr).await.unwrap();
        player
            .socket
            .send_to(&vec![0x84; size], addr)
            .await
            .unwrap();
    }

    let payload = Bytes::from_static(b"\xfestill here");
    player.send_payload(payload.clone()).await;
    assert_eq!(
        timeout(Duration::from_secs(2), connection.recv())
            .await
            .unwrap(),
        Some(payload)
    );
    let _newcomer = TestClient::connect(addr, 2, true).await;
    assert!(
        timeout(Duration::from_secs(2), listener.accept())
            .await
            .unwrap()
            .is_some()
    );
    listener.close().await;
}

#[tokio::test]
async fn a_full_send_queue_closes_the_session() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let mut client = TestClient::connect(listener.local_addr(), 1, true).await;
    let mut conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    let message = Bytes::from(vec![0xfe; 2_000_000]);
    for _ in 0..4 {
        conn.send_reliable(message.clone()).await.unwrap();
    }
    assert_eq!(
        timeout(Duration::from_secs(2), conn.recv()).await.unwrap(),
        None
    );
    recv_until_disconnect(&mut client).await;
    listener.close().await;
}

#[tokio::test]
async fn listener_limits_sessions_per_address() {
    let mut config = ListenerConfig::new(sample_advertisement(0));
    config.enable_cookies = false;
    config.max_connections_per_ip = 2;
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let _first = TestClient::connect(addr, 1, false).await;
    let mut second = TestClient::connect(addr, 2, false).await;
    let _kept = listener.accept().await.unwrap();
    let closing = listener.accept().await.unwrap();

    let third = UdpSocket::bind(loopback()).await.unwrap();
    let request = OfflinePacket::OpenConnectionRequest2 {
        cookie: None,
        client_supports_security: false,
        server_address: addr,
        mtu: 1400,
        client_guid: 3,
    };
    send_offline_packet(&third, addr, &request).await;
    assert!(matches!(
        recv_offline_packet(&third, false).await,
        OfflinePacket::NoFreeIncomingConnections { .. }
    ));

    closing.close().await;
    recv_until_disconnect(&mut second).await;
    send_offline_packet(&third, addr, &request).await;
    assert!(matches!(
        recv_offline_packet(&third, false).await,
        OfflinePacket::OpenConnectionReply2 { .. }
    ));
    listener.close().await;
}

#[tokio::test]
async fn hoarding_out_of_order_bytes_closes_the_session_at_once() {
    let mut config = ListenerConfig::new(sample_advertisement(0));
    config.packet_limit = u32::MAX;
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let mut client = TestClient::connect(listener.local_addr(), 1, true).await;
    let mut conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    client.order_idx = client.order_idx.next();
    let part = Bytes::from(vec![0xfe; MAX_ORDER_PENDING_BYTES / 8]);
    for _ in 0..8 {
        client.send_payload(part.clone()).await;
        assert!(
            timeout(Duration::from_millis(50), conn.recv())
                .await
                .is_err()
        );
    }
    client.send_payload(Bytes::from_static(&[0xfe])).await;
    assert_eq!(
        timeout(Duration::from_secs(2), conn.recv()).await.unwrap(),
        None
    );
    listener.close().await;
}

#[tokio::test]
async fn strangers_cannot_use_up_the_packets_of_a_connected_peer() {
    let mut config = ListenerConfig::new(sample_advertisement(0));
    config.packet_limit = u32::MAX;
    config.global_packet_limit = 8;
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let mut client = TestClient::connect(addr, 1, true).await;
    let mut conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    let stranger = UdpSocket::bind(loopback()).await.unwrap();
    for round in 0..20 {
        sleep(Duration::from_millis(RATE_WINDOW_MS)).await;
        for _ in 0..300 {
            stranger.send_to(&[0x01], addr).await.unwrap();
        }
        let payload = Bytes::from(vec![0xfe, round]);
        client.send_payload(payload.clone()).await;
        assert_eq!(
            timeout(Duration::from_secs(2), conn.recv()).await.unwrap(),
            Some(payload)
        );
    }
    listener.close().await;
}

#[tokio::test]
async fn a_connected_peer_that_floods_is_still_blocked() {
    let mut config = ListenerConfig::new(sample_advertisement(0));
    config.packet_limit = 10;
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let client = TestClient::connect(addr, 1, true).await;
    let _conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut repeated = BytesMut::new();
    let datagram = Datagram {
        sequence: Seq24::new(0),
        frames: vec![Frame {
            reliability: Reliability::Unreliable,
            reliable_index: None,
            sequence_index: None,
            order_index: None,
            order_channel: 0,
            split: None,
            payload: Bytes::from_static(&[0xfe]),
        }],
    };
    encode_datagram(&datagram, &mut Writer::new(&mut repeated)).unwrap();
    for _ in 0..2_000 {
        client.socket.send_to(&repeated, addr).await.unwrap();
    }

    let neighbour = UdpSocket::bind(loopback()).await.unwrap();
    let ping = OfflinePacket::UnconnectedPing {
        ping_time: 1,
        client_guid: 2,
    };
    send_offline_packet(&neighbour, addr, &ping).await;
    let mut answer = [0_u8; 2048];
    assert!(
        timeout(Duration::from_millis(300), neighbour.recv_from(&mut answer))
            .await
            .is_err()
    );
    listener.close().await;
}

#[tokio::test]
async fn a_burst_after_a_cut_does_not_block_the_whole_house() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let wait = Duration::from_secs(2);
    let mut returning = TestClient::connect(addr, 1, true).await;
    let mut first = timeout(wait, listener.accept()).await.unwrap().unwrap();
    let mut neighbour = TestClient::connect(addr, 2, true).await;
    let mut second = timeout(wait, listener.accept()).await.unwrap().unwrap();
    for late in 0..1_000_u16 {
        let payload = Bytes::from([[0xfe].as_slice(), &late.to_be_bytes()].concat());
        returning.send_payload(payload).await;
    }
    let payload = Bytes::from_static(&[0xfe, 7]);
    neighbour.send_payload(payload.clone()).await;
    assert_eq!(timeout(wait, second.recv()).await.unwrap(), Some(payload));
    assert!(timeout(wait, first.recv()).await.unwrap().is_some());
    listener.close().await;
}

#[tokio::test]
async fn an_old_connection_cannot_close_the_next_one_of_the_same_address() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let wait = Duration::from_secs(2);
    let mut client = TestClient::connect(addr, 1, true).await;
    let mut first = timeout(wait, listener.accept()).await.unwrap().unwrap();
    let mut goodbye = BytesMut::new();
    encode_connected(
        &ConnectedPacket::DisconnectNotification,
        &mut Writer::new(&mut goodbye),
    );
    client.send_payload(goodbye.freeze()).await;
    assert_eq!(timeout(wait, first.recv()).await.unwrap(), None);
    let mut leftovers = [0_u8; 2048];
    while timeout(
        Duration::from_millis(50),
        client.socket.recv_from(&mut leftovers),
    )
    .await
    .is_ok()
    {}

    let mut client = TestClient::connect_from(client.socket, addr, 2, true).await;
    let mut second = timeout(wait, listener.accept()).await.unwrap().unwrap();
    first
        .send_reliable(Bytes::from_static(b"\xfeold"))
        .await
        .unwrap();
    first.close().await;
    sleep(Duration::from_millis(50)).await;
    let message = Bytes::from_static(b"\xfenew");
    client.send_payload(message.clone()).await;
    assert_eq!(timeout(wait, second.recv()).await.unwrap(), Some(message));
    listener.close().await;
}

#[tokio::test]
async fn strangers_of_the_same_address_cannot_block_a_connected_peer() {
    let mut config = ListenerConfig::new(sample_advertisement(0));
    config.packet_limit = 40;
    let mut listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let addr = listener.local_addr();
    let mut client = TestClient::connect(addr, 1, true).await;
    let mut conn = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();

    let stranger = UdpSocket::bind(loopback()).await.unwrap();
    for _ in 0..2_000 {
        stranger.send_to(&[0x01], addr).await.unwrap();
    }
    let ping = OfflinePacket::UnconnectedPing {
        ping_time: 1,
        client_guid: 2,
    };
    send_offline_packet(&stranger, addr, &ping).await;
    let mut answer = [0_u8; 2048];
    let answered = timeout(Duration::from_millis(300), stranger.recv_from(&mut answer)).await;
    assert!(answered.is_err());

    let payload = Bytes::from_static(&[0xfe, 7]);
    client.send_payload(payload.clone()).await;
    let received = timeout(Duration::from_secs(2), conn.recv()).await.unwrap();
    assert_eq!(received, Some(payload));
    listener.close().await;
}

#[tokio::test]
async fn a_flood_of_pings_gets_few_answers() {
    let config = ListenerConfig::new(sample_advertisement(0));
    let listener = RakNetListener::bind(loopback(), config).await.unwrap();
    let client = UdpSocket::bind(loopback()).await.unwrap();
    let start = Instant::now();
    for ping_time in 0..100 {
        let ping = OfflinePacket::UnconnectedPing {
            ping_time,
            client_guid: 99,
        };
        send_offline_packet(&client, listener.local_addr(), &ping).await;
    }
    let mut answers = 0;
    let mut buf = [0_u8; 2_048];
    while timeout(Duration::from_millis(200), client.recv_from(&mut buf))
        .await
        .is_ok()
    {
        answers += 1;
    }
    let windows = start.elapsed().as_millis() / 10 + 1;
    assert!((1..=windows * 4).contains(&answers));
    listener.close().await;
}
