use std::net::{IpAddr, SocketAddr};
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use bytes::Bytes;
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use str0m::change::SdpAnswer;
use str0m::channel::{ChannelConfig, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, RtcConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use xo_nethernet::{
    Channel, NetherNetConnection, Reassembler, ServerIdentity, ServerStatus, Signaling,
    canonical_fingerprints, encode_segments, parse_offer, serve, verify_self_signed_assertion,
};
use xo_protocol::{LoginVerifier, OIDC_AUDIENCE, OidcTokenVerifier, public_key_spki_from_scalar};

const ISSUER: &str = "test-issuer";

const MAX_CONNECTIONS_PER_IP: usize = 3;

struct FakeOidc;

impl OidcTokenVerifier for FakeOidc {
    fn trusts_issuer(&self, issuer: &str) -> bool {
        issuer == ISSUER
    }

    fn verify_rs256(&self, _key_id: &str, _signing_input: &[u8], signature: &[u8]) -> bool {
        signature == b"good"
    }
}

fn scalar(seed: u8) -> [u8; 48] {
    let mut scalar = [0_u8; 48];
    scalar[47] = seed;
    scalar
}

fn unix_now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

fn full_token(client: &[u8; 48]) -> String {
    let claims = format!(
        r#"{{"exp":{},"iss":"{ISSUER}","aud":"{OIDC_AUDIENCE}","cpk":"{}","xid":"2535400000000000","xname":"Steve"}}"#,
        unix_now() + 600,
        STANDARD.encode(public_key_spki_from_scalar(client).unwrap())
    );
    format!(
        "{}.{}.{}",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","kid":"k"}"#),
        URL_SAFE_NO_PAD.encode(claims),
        URL_SAFE_NO_PAD.encode("good")
    )
}

fn self_signed_token(client: &[u8; 48], signer: &[u8; 48], exp: i64) -> String {
    let key = STANDARD.encode(public_key_spki_from_scalar(client).unwrap());
    let input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"ES384","x5u":"{key}"}}"#)),
        URL_SAFE_NO_PAD.encode(format!(
            r#"{{"exp":{exp},"iat":{},"cpk":"{key}","xid":"2535400000000000","xname":"Steve"}}"#,
            unix_now()
        ))
    );
    let signature: Signature = SigningKey::from_slice(signer)
        .unwrap()
        .sign(input.as_bytes());
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

fn identity_attribute(client: &[u8; 48], offer_sdp: &str) -> String {
    identity_with_token(&full_token(client), client, offer_sdp)
}

fn identity_with_token(token: &str, client: &[u8; 48], offer_sdp: &str) -> String {
    let offer = parse_offer(offer_sdp.as_bytes()).unwrap();
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"ES384"}"#);
    let input = format!(
        "{header}.{}",
        URL_SAFE_NO_PAD.encode(canonical_fingerprints(&offer.fingerprints))
    );
    let signature: Signature = SigningKey::from_slice(client)
        .unwrap()
        .sign(input.as_bytes());
    let fingerprints = format!("{header}..{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
    let assertion = format!(r#"{{"fingerprints":"{fingerprints}","token":"{token}"}}"#);
    let envelope = serde_json::json!({
        "idp": {"domain": "auth.example", "protocol": "default"},
        "assertion": assertion,
    });
    STANDARD.encode(envelope.to_string())
}

fn with_identity(sdp: &str, identity: &str) -> String {
    let media = sdp.find("m=").unwrap();
    format!(
        "{}a=identity:{identity}\r\n{}",
        &sdp[..media],
        &sdp[media..]
    )
}

async fn start_server() -> (SocketAddr, mpsc::Receiver<NetherNetConnection>) {
    start_server_with(None, None, true).await
}

async fn start_server_with(
    public_address: Option<IpAddr>,
    peer_ports: Option<RangeInclusive<u16>>,
    require_identity: bool,
) -> (SocketAddr, mpsc::Receiver<NetherNetConnection>) {
    let listener = xo_nethernet::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let (_publisher, status) = watch::channel(ServerStatus {
        name: "xo".to_owned(),
        protocol: 2259,
        version: "1.26.70".to_owned(),
        level: "world".to_owned(),
        players: 0,
        max_players: 20,
        game_type: 0,
        accepts_self_signed: false,
        nonce: "deadbeef".to_owned(),
    });
    let (accept, accepted) = mpsc::channel(4);
    tokio::spawn(serve(
        listener,
        Signaling {
            status,
            verifier: Arc::new(LoginVerifier::new(FakeOidc).unwrap()),
            identity: Arc::new(ServerIdentity::new(&scalar(3), "self").unwrap()),
            require_identity,
            max_connections_per_ip: MAX_CONNECTIONS_PER_IP,
            listen_address: None,
            public_address,
            peer_ports,
            accept,
        },
    ));
    (addr, accepted)
}

async fn post_offer(addr: SocketAddr, sdp: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "POST /v1/join/42 HTTP/1.1\r\nHost: xo\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{sdp}",
        sdp.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    String::from_utf8(response).unwrap()
}

#[tokio::test]
async fn joins_over_signaling_and_exchanges_messages() {
    let (server, mut accepted) = start_server().await;
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = socket.local_addr().unwrap();

    let mut client = RtcConfig::new().build(Instant::now());
    client.add_local_candidate(Candidate::host(local, Protocol::Udp).unwrap());
    let mut api = client.sdp_api();
    let reliable = api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ordered: true,
        ..Default::default()
    });
    api.add_channel_with_config(ChannelConfig {
        label: "UnreliableDataChannel".into(),
        ordered: false,
        reliability: Reliability::MaxRetransmits { retransmits: 0 },
        ..Default::default()
    });
    let (offer, pending) = api.apply().unwrap();
    let offer_sdp = offer.to_sdp_string();
    let client_key = scalar(7);
    let signed_offer = with_identity(&offer_sdp, &identity_attribute(&client_key, &offer_sdp));

    let reply = post_offer(server, &signed_offer).await;
    assert!(
        reply.starts_with("HTTP/1.1 200 OK\r\nContent-Type: application/sdp\r\n"),
        "{reply}"
    );
    let body = &reply[reply.find("\r\n\r\n").unwrap() + 4..];
    let answer = parse_offer(body.as_bytes()).unwrap();
    assert!(answer.identity.is_some());
    client
        .sdp_api()
        .accept_answer(
            pending,
            SdpAnswer::from_sdp_string(&answer.sanitized_sdp).unwrap(),
        )
        .unwrap();

    let to_server = vec![0x42_u8; 24_000];
    let to_client = vec![0x99_u8; 18_000];
    let mut connection: Option<NetherNetConnection> = None;
    let mut client_open = false;
    let mut sent = false;
    let mut reassembler = Reassembler::new();
    let mut client_received = None;
    let mut server_received = None;
    let mut buf = vec![0_u8; 2048];
    let deadline = Instant::now() + Duration::from_secs(10);

    while Instant::now() < deadline && (client_received.is_none() || server_received.is_none()) {
        client.handle_input(Input::Timeout(Instant::now())).unwrap();
        while client.is_alive() {
            match client.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(transmit) => {
                    socket
                        .send_to(&transmit.contents, transmit.destination)
                        .await
                        .unwrap();
                }
                Output::Event(Event::ChannelOpen(id, _)) if id == reliable => client_open = true,
                Output::Event(Event::ChannelData(data)) if data.id == reliable => {
                    if let Some(message) = reassembler.push(Channel::Reliable, &data.data).unwrap()
                    {
                        client_received = Some(message);
                    }
                }
                Output::Event(_) => {}
            }
        }

        if let Ok(Ok((len, source))) =
            timeout(Duration::from_millis(5), socket.recv_from(&mut buf)).await
        {
            let receive = Receive::new(Protocol::Udp, source, local, &buf[..len]).unwrap();
            client
                .handle_input(Input::Receive(Instant::now(), receive))
                .unwrap();
        }

        if connection.is_none()
            && let Ok(joined) = accepted.try_recv()
        {
            let identity = joined.identity().unwrap();
            assert_eq!(identity.player.as_ref().unwrap().display_name, "Steve");
            assert_eq!(
                identity.client_public_key,
                public_key_spki_from_scalar(&client_key).unwrap()
            );
            connection = Some(joined);
        }

        if let Some(joined) = connection.as_mut() {
            if client_open && !sent {
                sent = true;
                let mut frames = Vec::new();
                encode_segments(&to_server, Channel::Reliable, &mut frames).unwrap();
                let mut channel = client.channel(reliable).unwrap();
                for frame in frames {
                    assert!(channel.write(true, &frame).unwrap());
                }
                joined.send(Bytes::from(to_client.clone())).await.unwrap();
            }
            if let Ok(Some(message)) = timeout(Duration::from_millis(1), joined.recv()).await {
                server_received = Some(message);
            }
        }
    }

    assert_eq!(server_received, Some(Bytes::from(to_server)));
    assert_eq!(client_received, Some(Bytes::from(to_client)));
}

#[tokio::test]
async fn rejects_offers_without_identity_or_with_forged_fingerprints() {
    let (server, _accepted) = start_server().await;
    let mut client = RtcConfig::new().build(Instant::now());
    client.add_local_candidate(
        Candidate::host("127.0.0.1:41010".parse().unwrap(), Protocol::Udp).unwrap(),
    );
    let mut api = client.sdp_api();
    api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ..Default::default()
    });
    let (offer, _) = api.apply().unwrap();

    let reply = post_offer(server, &offer.to_sdp_string()).await;
    assert!(reply.starts_with("HTTP/1.1 403 Forbidden\r\n"));

    let forged = with_identity(
        &offer.to_sdp_string(),
        &identity_attribute(&scalar(7), "v=0\r\na=fingerprint:sha-256 AA:BB\r\n"),
    );
    let reply = post_offer(server, &forged).await;
    assert!(reply.starts_with("HTTP/1.1 403 Forbidden\r\n"));
}

#[tokio::test]
async fn a_self_signed_identity_joins_only_where_none_is_required() {
    let mut client = RtcConfig::new().build(Instant::now());
    client.add_local_candidate(
        Candidate::host("127.0.0.1:41012".parse().unwrap(), Protocol::Udp).unwrap(),
    );
    let mut api = client.sdp_api();
    api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ..Default::default()
    });
    let sdp = api.apply().unwrap().0.to_sdp_string();
    let key = scalar(7);
    let other = scalar(8);
    let soon = unix_now() + 60;
    let offer = |token: &str, signer: &[u8; 48], signed_sdp: &str| {
        with_identity(&sdp, &identity_with_token(token, signer, signed_sdp))
    };
    let good = offer(&self_signed_token(&key, &key, soon), &key, &sdp);

    let (strict, _strict_accepted) = start_server().await;
    let reply = post_offer(strict, &good).await;
    assert!(reply.starts_with("HTTP/1.1 403 "), "{reply}");

    let (open, _open_accepted) = start_server_with(None, None, false).await;
    for refused in [
        offer(&self_signed_token(&key, &other, soon), &key, &sdp),
        offer(&self_signed_token(&key, &key, soon - 600), &key, &sdp),
        offer(&self_signed_token(&key, &key, soon), &other, &sdp),
        offer(
            &self_signed_token(&key, &key, soon),
            &key,
            "v=0\r\na=fingerprint:sha-256 AA:BB\r\n",
        ),
    ] {
        let reply = post_offer(open, &refused).await;
        assert!(reply.starts_with("HTTP/1.1 403 "), "{reply}");
    }
    let reply = post_offer(open, &good).await;
    assert!(reply.starts_with("HTTP/1.1 200 "), "{reply}");
}

#[test]
fn a_self_signed_identity_names_no_player() {
    let key = scalar(7);
    let sdp = "v=0\r\na=fingerprint:sha-256 AA:BB\r\nm=application 9\r\n";
    let token = self_signed_token(&key, &key, unix_now() + 60);
    let offer = with_identity(sdp, &identity_with_token(&token, &key, sdp));
    let offer = parse_offer(offer.as_bytes()).unwrap();
    let identity = verify_self_signed_assertion(&offer, unix_now()).unwrap();

    assert_eq!(identity.player, None);
    assert_eq!(
        identity.client_public_key,
        public_key_spki_from_scalar(&key).unwrap()
    );
}

#[tokio::test]
async fn refuses_more_peers_than_one_address_may_hold() {
    let (server, _accepted) = start_server().await;
    let mut client = RtcConfig::new().build(Instant::now());
    client.add_local_candidate(
        Candidate::host("127.0.0.1:41011".parse().unwrap(), Protocol::Udp).unwrap(),
    );
    let mut api = client.sdp_api();
    api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ..Default::default()
    });
    let (offer, _) = api.apply().unwrap();
    let sdp = offer.to_sdp_string();
    let signed = with_identity(&sdp, &identity_attribute(&scalar(7), &sdp));

    for _ in 0..MAX_CONNECTIONS_PER_IP {
        let reply = post_offer(server, &signed).await;
        assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
    }
    let reply = post_offer(server, &signed).await;
    assert!(reply.starts_with("HTTP/1.1 503 "), "{reply}");

    let mut reply = reply;
    let deadline = Instant::now() + Duration::from_secs(40);
    while reply.starts_with("HTTP/1.1 503 ") && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(250)).await;
        reply = post_offer(server, &signed).await;
    }
    assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
}

async fn free_port_pair() -> (UdpSocket, u16) {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let offset = u16::try_from(std::process::id() % 5_000).unwrap() * 2;
    loop {
        let port = 20_000 + (offset + NEXT.fetch_add(2, Ordering::Relaxed)) % 10_000;
        let Ok(first) = UdpSocket::bind(("127.0.0.1", port)).await else {
            continue;
        };
        if UdpSocket::bind(("127.0.0.1", port + 1)).await.is_ok() {
            return (first, port);
        }
    }
}

#[tokio::test]
async fn falls_back_when_offer_host_address_is_not_local() {
    let (occupied, first_port) = free_port_pair().await;
    let second_port = first_port + 1;
    let (server, _accepted) = start_server().await;
    let (ranged_server, _ranged_accepted) =
        start_server_with(None, Some(first_port..=second_port), true).await;
    let mut client = RtcConfig::new().build(Instant::now());
    client.add_local_candidate(
        Candidate::host("127.0.0.1:41012".parse().unwrap(), Protocol::Udp).unwrap(),
    );
    client.add_local_candidate(
        Candidate::host("198.51.100.77:50000".parse().unwrap(), Protocol::Udp).unwrap(),
    );
    let mut api = client.sdp_api();
    api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ..Default::default()
    });
    let (offer, _) = api.apply().unwrap();
    let sdp = offer.to_sdp_string();
    let signed = with_identity(&sdp, &identity_attribute(&scalar(7), &sdp));

    let reply = post_offer(server, &signed).await;
    assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
    let body = &reply[reply.find("\r\n\r\n").unwrap() + 4..];
    assert!(body.contains("127.0.0.1"), "{body}");
    assert!(!body.contains("198.51.100.77"), "{body}");

    let ranged_reply = post_offer(ranged_server, &signed).await;
    assert!(
        ranged_reply.starts_with("HTTP/1.1 200 OK\r\n"),
        "{ranged_reply}"
    );
    let ranged_body = &ranged_reply[ranged_reply.find("\r\n\r\n").unwrap() + 4..];
    assert!(
        ranged_body.contains(&format!("127.0.0.1 {second_port} typ host")),
        "{ranged_body}"
    );
    assert!(!ranged_body.contains("198.51.100.77"), "{ranged_body}");
    drop(occupied);
}

#[tokio::test]
async fn announces_public_address_and_limits_peer_ports() {
    let (occupied, first_port) = free_port_pair().await;
    let second_port = first_port + 1;
    let (server, mut accepted) = start_server_with(
        Some("203.0.113.5".parse().unwrap()),
        Some(first_port..=second_port),
        true,
    )
    .await;

    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = socket.local_addr().unwrap();
    let mut client = RtcConfig::new().build(Instant::now());
    client.add_local_candidate(Candidate::host(local, Protocol::Udp).unwrap());
    let mut api = client.sdp_api();
    let reliable = api.add_channel_with_config(ChannelConfig {
        label: "ReliableDataChannel".into(),
        ordered: true,
        ..Default::default()
    });
    api.add_channel_with_config(ChannelConfig {
        label: "UnreliableDataChannel".into(),
        ordered: false,
        reliability: Reliability::MaxRetransmits { retransmits: 0 },
        ..Default::default()
    });
    let (offer, pending) = api.apply().unwrap();
    let offer_sdp = offer.to_sdp_string();
    let signed_offer = with_identity(&offer_sdp, &identity_attribute(&scalar(7), &offer_sdp));

    let reply = post_offer(server, &signed_offer).await;
    assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
    let body = &reply[reply.find("\r\n\r\n").unwrap() + 4..];
    assert!(
        body.contains(&format!("127.0.0.1 {second_port} typ host")),
        "{body}"
    );
    assert!(
        body.contains(&format!("203.0.113.5 {second_port} typ srflx")),
        "{body}"
    );

    let answer = parse_offer(body.as_bytes()).unwrap();
    client
        .sdp_api()
        .accept_answer(
            pending,
            SdpAnswer::from_sdp_string(&answer.sanitized_sdp).unwrap(),
        )
        .unwrap();

    let mut connection = None;
    let mut client_open = false;
    let mut sent = false;
    let mut server_received = None;
    let mut buf = vec![0_u8; 2048];
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && server_received.is_none() {
        client.handle_input(Input::Timeout(Instant::now())).unwrap();
        while client.is_alive() {
            match client.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(transmit) => {
                    if transmit.destination.ip().is_loopback() {
                        socket
                            .send_to(&transmit.contents, transmit.destination)
                            .await
                            .unwrap();
                    }
                }
                Output::Event(Event::ChannelOpen(id, _)) if id == reliable => client_open = true,
                Output::Event(_) => {}
            }
        }
        if let Ok(Ok((len, source))) =
            timeout(Duration::from_millis(5), socket.recv_from(&mut buf)).await
        {
            let receive = Receive::new(Protocol::Udp, source, local, &buf[..len]).unwrap();
            client
                .handle_input(Input::Receive(Instant::now(), receive))
                .unwrap();
        }
        if connection.is_none()
            && let Ok(joined) = accepted.try_recv()
        {
            connection = Some(joined);
        }
        if let Some(joined) = connection.as_mut() {
            if client_open && !sent {
                sent = true;
                let mut frames = Vec::new();
                encode_segments(b"lan-ok", Channel::Reliable, &mut frames).unwrap();
                let mut channel = client.channel(reliable).unwrap();
                for frame in frames {
                    assert!(channel.write(true, &frame).unwrap());
                }
            }
            if let Ok(Some(message)) = timeout(Duration::from_millis(1), joined.recv()).await {
                server_received = Some(message);
            }
        }
    }
    assert_eq!(server_received, Some(Bytes::from_static(b"lan-ok")));

    let exhausted = post_offer(server, &signed_offer).await;
    assert!(exhausted.starts_with("HTTP/1.1 503 "), "{exhausted}");

    drop(occupied);
    let recovered = post_offer(server, &signed_offer).await;
    assert!(recovered.starts_with("HTTP/1.1 200 OK\r\n"), "{recovered}");
    let recovered_body = &recovered[recovered.find("\r\n\r\n").unwrap() + 4..];
    assert!(
        recovered_body.contains(&format!("127.0.0.1 {first_port} typ host")),
        "{recovered_body}"
    );
}
