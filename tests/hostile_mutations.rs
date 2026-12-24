use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use bytes::{Bytes, BytesMut};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use str0m::channel::ChannelConfig;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtTag};
use xo_nethernet::{
    Channel, MAX_MESSAGE_BYTES, PeerEvent, PeerSession, RELIABLE_LABEL, UNRELIABLE_LABEL,
    parse_offer, parse_request, verify_client_assertion,
};
use xo_protocol::{
    BatchCodec, BatchLimits, BatchMode, BatchStage, CompressionAlgorithm, GamePacket,
    HandshakePacket, Login, LoginVerifier, OIDC_AUDIENCE, OidcTokenVerifier, PROTOCOL_VERSION,
    Skin, public_key_spki_from_scalar,
};
use xo_raknet::{
    AckKind, ConnectedPacket, Datagram, Frame, MAX_CWND, MAX_ORDER_PENDING_BYTES,
    MAX_REASSEMBLED_BYTES, OfflinePacket, Reliability, Seq24, Session, SessionEvent, SessionState,
    SplitHeader, decode_ack, decode_connected, decode_datagram, decode_offline,
    default_system_addresses, encode_ack, encode_connected, encode_datagram, encode_offline,
};

const NOW: i64 = 1_800_000_000;
const ISSUER: &str = "test-issuer";
const LONGEST_CALL: Duration = Duration::from_secs(2);
const CORPUS: usize = 400;
const INPUT: &str = concat!(
    "9001000020410000a0410000003f713d83420000003f000000000000803f0000a04103444648",
    "010000000020410000a041d209000000000ad7a3bd00000000010000000401047e0101000001",
    "004000000104a19cc481080a000000000000000000000000003f713d83420000003f0000803e",
    "0000803f0000403fa19cc4810801000111010000011c0000020000003b000000000000000000",
    "0000010200047e010234047e0102010000803f000000400109000000000000803f0000000000",
    "0000000000803f000000000000803f",
);
const FACTOR: &str = "XO_HOSTILE_FACTOR";

struct Dice(u64);

impl Dice {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(factor()) | 1)
    }

    fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.roll() >> 32).unwrap_or_default() % limit.max(1)
    }

    fn byte(&mut self) -> u8 {
        const EDGES: [u8; 8] = [0, 1, 0x7f, 0x80, 0xff, 0xfe, b'"', b'\n'];
        match self.below(2) {
            0 => EDGES[self.below(EDGES.len())],
            _ => self.roll().to_le_bytes()[4],
        }
    }

    fn mutated(&mut self, bytes: &[u8], other: &[u8]) -> Vec<u8> {
        let mut bytes = bytes.to_vec();
        for _ in 0..=self.below(4) {
            let at = self.below(bytes.len());
            let end = (at + 1 + self.below(12)).min(bytes.len());
            match self.below(9) {
                0 | 1 if !bytes.is_empty() => bytes[at] ^= 1 << self.below(8),
                2 | 3 if !bytes.is_empty() => bytes[at] = self.byte(),
                4 => {
                    let byte = self.byte();
                    bytes.insert(at, byte);
                }
                5 => drop(bytes.drain(at.min(end)..end)),
                6 => {
                    let copied = bytes[at.min(end)..end].to_vec();
                    bytes.splice(at..at, copied);
                }
                7 => bytes.truncate(at),
                _ => {
                    let tail = &other[self.below(other.len())..];
                    bytes.truncate(at);
                    bytes.extend_from_slice(tail);
                }
            }
        }
        bytes
    }

    fn from(&mut self, corpus: &[Vec<u8>]) -> Vec<u8> {
        let first = self.below(corpus.len());
        let second = self.below(corpus.len());
        self.mutated(&corpus[first], &corpus[second])
    }
}

fn factor() -> u64 {
    std::env::var(FACTOR)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1)
}

fn attack(
    seed: u64,
    rounds: u64,
    mut corpus: Vec<Vec<u8>>,
    mut is_understood: impl FnMut(&[u8]) -> bool,
) {
    let mut dice = Dice::new(seed);
    for bytes in &corpus {
        assert!(is_understood(bytes), "{bytes:02x?}");
    }
    let originals = corpus.len();
    let longest = 1_000 + 2 * corpus.iter().map(Vec::len).max().unwrap_or(0);
    let mut understood = 0_u32;
    for _ in 0..rounds * factor() {
        let bytes = dice.from(&corpus);
        let started = Instant::now();
        let is_valid = is_understood(&bytes);
        assert!(started.elapsed() < LONGEST_CALL, "{} bytes", bytes.len());
        if is_valid && bytes.len() <= longest {
            understood += 1;
            if corpus.len() < CORPUS {
                corpus.push(bytes);
            } else {
                let place = originals + dice.below(corpus.len() - originals);
                corpus[place] = bytes;
            }
        }
    }
    assert!(understood > 0);
}

fn nbt() -> NbtTag {
    let inner = BTreeMap::from([
        ("byte".to_owned(), NbtTag::Byte(1)),
        ("short".to_owned(), NbtTag::Short(-2)),
        ("text".to_owned(), NbtTag::String("hello".to_owned())),
    ]);
    NbtTag::Compound(BTreeMap::from([
        ("int".to_owned(), NbtTag::Int(300)),
        ("long".to_owned(), NbtTag::Long(-70_000)),
        ("float".to_owned(), NbtTag::Float(0.5)),
        ("double".to_owned(), NbtTag::Double(2.5)),
        ("bytes".to_owned(), NbtTag::ByteArray(vec![1, 2, 3])),
        ("ints".to_owned(), NbtTag::IntArray(vec![1, -2, 3])),
        ("longs".to_owned(), NbtTag::LongArray(vec![1, -2, 3])),
        (
            "list".to_owned(),
            NbtTag::List(vec![
                NbtTag::Compound(inner.clone()),
                NbtTag::Compound(inner),
            ]),
        ),
        (
            "nested".to_owned(),
            NbtTag::List(vec![NbtTag::List(vec![NbtTag::List(Vec::new())])]),
        ),
    ]))
}

#[test]
fn mutated_nbt_is_read_or_refused() {
    for encoding in [NbtEncoding::LittleEndian, NbtEncoding::NetworkLittleEndian] {
        let mut bytes = BytesMut::new();
        assert!(xo_nbt::encode(&mut Writer::new(&mut bytes), encoding, "root", &nbt()).is_ok());
        attack(0x51, 60_000, vec![bytes.to_vec()], |bytes| {
            let _ = xo_nbt::decode_stored(&mut Reader::new(bytes), encoding);
            let _ = xo_nbt::decode_optional(&mut Reader::new(bytes), encoding);
            let Ok((name, tag)) = xo_nbt::decode(&mut Reader::new(bytes), encoding) else {
                return false;
            };
            let mut again = BytesMut::new();
            assert!(
                xo_nbt::encode(&mut Writer::new(&mut again), encoding, &name, &tag).is_ok(),
                "{bytes:02x?}"
            );
            true
        });
    }
}

fn game_packets() -> Vec<Vec<u8>> {
    let mut dice = Dice(0x2545_f491_4f6c_dd1d);
    let mut corpus = Vec::new();
    for kind in [
        8_u8, 69, 113, 33, 31, 34, 47, 147, 56, 144, 36, 45, 9, 77, 30, 101, 115,
    ] {
        let mut found = 0;
        for _ in 0..400_000 {
            let mut bytes = if kind < 128 {
                vec![kind]
            } else {
                vec![kind, 1]
            };
            for _ in 0..dice.below(120) {
                let byte = match dice.below(3) {
                    0 => dice.byte() % 12,
                    _ => 0,
                };
                bytes.push(byte);
            }
            if let Err(xo_protocol::ProtocolError::TrailingBytes { remaining }) =
                GamePacket::decode(&bytes)
            {
                bytes.truncate(bytes.len() - remaining);
            }
            if GamePacket::decode(&bytes).is_ok() {
                corpus.push(bytes);
                found += 1;
                if found == 4 {
                    break;
                }
            }
        }
        assert!(found > 0, "packet {kind}");
    }
    corpus.push(
        INPUT
            .as_bytes()
            .chunks(2)
            .filter_map(|pair| std::str::from_utf8(pair).ok())
            .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
            .collect(),
    );
    corpus
}

#[test]
fn mutated_game_packets_are_read_or_refused() {
    attack(0x52, 200_000, game_packets(), |bytes| {
        GamePacket::decode(bytes).is_ok()
    });
}

fn codec(stage: BatchStage, mode: BatchMode) -> BatchCodec {
    let mut codec = BatchCodec::new(mode, BatchLimits::default());
    codec.set_stage(stage);
    codec
}

#[test]
fn mutated_batches_never_leave_half_a_batch() {
    let post = |algorithm| BatchStage::PostSettings {
        algorithm,
        threshold: 1,
        level: 6,
    };
    let packets = [
        b"hello hello hello hello".to_vec(),
        vec![7; 3_000],
        vec![1, 2, 3],
    ];
    let packets: Vec<&[u8]> = packets.iter().map(Vec::as_slice).collect();
    for mode in [BatchMode::RakNet, BatchMode::NetherNet] {
        for stage in [
            BatchStage::PreSettings,
            post(CompressionAlgorithm::Flate),
            post(CompressionAlgorithm::Snappy),
            post(CompressionAlgorithm::None),
        ] {
            let mut frame = BytesMut::new();
            assert!(codec(stage, mode).encode(&packets, &mut frame).is_ok());
            let mut server = codec(stage, mode);
            attack(0x53, 4_000, vec![frame.to_vec()], |bytes| {
                let mut out = vec![Bytes::from_static(b"kept")];
                let is_read = server.decode(bytes, &mut out).is_ok();
                assert_eq!(out[0], Bytes::from_static(b"kept"));
                assert!(is_read || out.len() == 1);
                let unpacked: usize = out.iter().map(Bytes::len).sum();
                assert!(unpacked <= BatchLimits::default().max_decompressed_bytes + 4);
                is_read
            });
        }
    }
}

#[test]
fn mutated_encrypted_batches_are_refused() {
    let stage = BatchStage::PostSettings {
        algorithm: CompressionAlgorithm::Flate,
        threshold: 1,
        level: 6,
    };
    let sealed = || {
        let mut codec = codec(stage, BatchMode::RakNet);
        assert!(codec.enable_encryption([7; 32]).is_ok());
        codec
    };
    let mut frame = BytesMut::new();
    assert!(sealed().encode(&[b"hello hello"], &mut frame).is_ok());
    let mut dice = Dice::new(0x54);
    for _ in 0..5_000 * factor() {
        let bytes = dice.mutated(&frame, &frame);
        let mut out = Vec::new();
        let read = sealed().decode(&bytes, &mut out);
        assert!(read.is_err() || bytes == frame[..]);
    }
}

fn written(write: impl FnOnce(&mut Writer<'_>)) -> Vec<u8> {
    let mut bytes = BytesMut::new();
    write(&mut Writer::new(&mut bytes));
    bytes.to_vec()
}

fn connected_packets() -> Vec<Vec<u8>> {
    let address = SocketAddr::from(([127, 0, 0, 1], 19_140));
    [
        ConnectedPacket::ConnectedPing { ping_time: 5 },
        ConnectedPacket::ConnectedPong {
            ping_time: 5,
            pong_time: 6,
        },
        ConnectedPacket::ConnectionRequest {
            client_guid: 7,
            request_time: 8,
            secure: false,
        },
        ConnectedPacket::NewIncomingConnection {
            server_address: address,
            system_addresses: default_system_addresses(),
            ping_time: 1,
            pong_time: 2,
        },
        ConnectedPacket::DisconnectNotification,
    ]
    .iter()
    .map(|packet| written(|writer| encode_connected(packet, writer)))
    .collect()
}

fn frame(
    index: u32,
    reliability: Reliability,
    split: Option<SplitHeader>,
    payload: &[u8],
) -> Frame {
    let number = Seq24::new(index);
    Frame {
        reliability,
        reliable_index: reliability.is_reliable().then_some(number),
        sequence_index: reliability.is_sequenced().then_some(number),
        order_index: reliability.has_order().then_some(number),
        order_channel: 0,
        split,
        payload: Bytes::copy_from_slice(payload),
    }
}

fn datagrams() -> Vec<Vec<u8>> {
    let connected = connected_packets();
    let part = |index| {
        Some(SplitHeader {
            count: 2,
            id: 1,
            index,
        })
    };
    let frames = [
        vec![frame(0, Reliability::ReliableOrdered, None, &connected[2])],
        vec![frame(1, Reliability::ReliableOrdered, None, &connected[3])],
        vec![
            frame(2, Reliability::Unreliable, None, &connected[0]),
            frame(2, Reliability::ReliableOrdered, None, b"\xfehello"),
        ],
        vec![
            frame(3, Reliability::ReliableOrdered, part(0), b"\xfefirst"),
            frame(4, Reliability::ReliableOrdered, part(1), b"second"),
        ],
        vec![
            frame(5, Reliability::ReliableSequenced, None, b"\xfesequenced"),
            frame(6, Reliability::UnreliableSequenced, None, b"\xfesequenced"),
        ],
    ];
    frames
        .into_iter()
        .zip(0_u32..)
        .map(|(frames, sequence)| {
            let datagram = Datagram {
                sequence: Seq24::new(sequence),
                frames,
            };
            written(|writer| assert!(encode_datagram(&datagram, writer).is_ok()))
        })
        .collect()
}

fn answers() -> Vec<Vec<u8>> {
    let sequences: Vec<Seq24> = [0, 1, 2, 5, 9, 10].map(Seq24::new).to_vec();
    [AckKind::Ack, AckKind::Nack]
        .map(|kind| written(|writer| assert_eq!(encode_ack(kind, &sequences, 1_400, writer), 6)))
        .to_vec()
}

#[test]
fn mutated_raknet_bytes_are_read_or_refused() {
    attack(0x55, 100_000, answers(), |bytes| decode_ack(bytes).is_ok());
    attack(0x56, 100_000, connected_packets(), |bytes| {
        decode_connected(bytes).is_ok()
    });
    attack(0x57, 100_000, datagrams(), |bytes| {
        decode_datagram(Bytes::copy_from_slice(bytes)).is_ok()
    });
    let address = SocketAddr::from(([127, 0, 0, 1], 19_140));
    for has_cookie in [false, true] {
        let offline = [
            OfflinePacket::UnconnectedPing {
                ping_time: 1,
                client_guid: 2,
            },
            OfflinePacket::OpenConnectionRequest1 {
                protocol_version: 11,
                mtu: 576,
            },
            OfflinePacket::OpenConnectionRequest2 {
                cookie: has_cookie.then_some(9),
                client_supports_security: false,
                server_address: address,
                mtu: 1_400,
                client_guid: 2,
            },
        ]
        .map(|packet| written(|writer| assert!(encode_offline(&packet, writer).is_ok())));
        attack(0x58, 50_000, offline.to_vec(), |bytes| {
            decode_offline(bytes, has_cookie).is_ok()
        });
    }
}

#[test]
fn a_session_holds_little_whatever_it_receives() {
    let peer = SocketAddr::from(([127, 0, 0, 1], 50_000));
    let corpus = [datagrams(), answers()].concat();
    let mut dice = Dice::new(0x59);
    let mut connected = 0;
    for _ in 0..2_000 * factor() {
        let mut session = Session::new(peer, 1_400, 0);
        let mut now_ms = 0;
        for step in 0..60_usize {
            now_ms += dice.below(30) as u64;
            let mut bytes = match corpus.get(step) {
                Some(bytes) if step < 2 || dice.below(3) > 0 => bytes.clone(),
                _ => dice.from(&corpus),
            };
            if step >= corpus.len() && bytes.len() > 4 && dice.below(4) > 0 {
                bytes[1..4].copy_from_slice(&[u8::try_from(step).unwrap_or_default(), 0, 0]);
            }
            let started = Instant::now();
            let received = session.receive_datagram(bytes.into(), now_ms);
            if received.is_ok_and(|events| events.contains(&SessionEvent::Connected)) {
                connected += 1;
            }
            if dice.below(4) == 0 {
                let _ = session.send(
                    Bytes::from(vec![0xfe; 1 + dice.below(9_000)]),
                    Reliability::ReliableOrdered,
                    0,
                );
            }
            let _ = session.tick(now_ms);
            assert!(started.elapsed() < LONGEST_CALL);
            assert!(session.inflight_datagrams() <= MAX_CWND);
            assert!(session.waiting_bytes() <= MAX_ORDER_PENDING_BYTES + MAX_REASSEMBLED_BYTES);
            if session.state() == SessionState::Disconnected {
                break;
            }
        }
    }
    assert!(connected > 0);
}

struct FakeOidc;

impl OidcTokenVerifier for FakeOidc {
    fn trusts_issuer(&self, issuer: &str) -> bool {
        issuer == ISSUER
    }

    fn verify_rs256(&self, _key_id: &str, _signing_input: &[u8], signature: &[u8]) -> bool {
        signature == b"good"
    }
}

fn scalar() -> [u8; 48] {
    let mut scalar = [0_u8; 48];
    scalar[47] = 7;
    scalar
}

fn public_key() -> String {
    STANDARD.encode(public_key_spki_from_scalar(&scalar()).unwrap_or_default())
}

fn signed(header: &str, payload: &[u8]) -> String {
    let input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header),
        URL_SAFE_NO_PAD.encode(payload)
    );
    let Ok(key) = SigningKey::from_slice(&scalar()) else {
        unreachable!("the scalar is valid");
    };
    let signature: Signature = key.sign(input.as_bytes());
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

fn rs256(claims: &[u8]) -> String {
    let encode = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
    format!(
        "{}.{}.{}",
        encode(br#"{"alg":"RS256","kid":"k"}"#),
        encode(claims),
        encode(b"good")
    )
}

fn claims() -> Vec<u8> {
    format!(
        r#"{{"exp":{},"nbf":{NOW},"iss":"{ISSUER}","aud":["{OIDC_AUDIENCE}"],"cpk":"{}","xname":"Steve","xid":"2535400000000000","leguuid":"01234567-89ab-cdef-0123-456789abcdef","mid":"a","tid":"b"}}"#,
        NOW + 600,
        public_key()
    )
    .into_bytes()
}

fn connection_request(token: &str, client_data: &str) -> Vec<u8> {
    let chain = format!(r#"{{"AuthenticationType":0,"Token":"{token}"}}"#);
    let mut request = Vec::new();
    for section in [chain.as_str(), client_data] {
        request.extend_from_slice(&i32::try_from(section.len()).unwrap_or(0).to_le_bytes());
        request.extend_from_slice(section.as_bytes());
    }
    request
}

fn verifier() -> LoginVerifier<FakeOidc> {
    match LoginVerifier::new(FakeOidc) {
        Ok(verifier) => verifier,
        Err(err) => unreachable!("{err}"),
    }
}

#[test]
fn mutated_logins_are_read_or_refused() {
    let verifier = verifier();
    let client_data = signed(r#"{"alg":"ES384"}"#, br#"{"DeviceOS":7}"#);
    let request = connection_request(&rs256(&claims()), &client_data);
    assert!(verifier.verify(&request, NOW).is_ok());
    let packet = HandshakePacket::Login(Login {
        client_protocol: PROTOCOL_VERSION,
        connection_request: Bytes::from(request.clone()),
    });
    let mut bytes = BytesMut::new();
    assert!(packet.encode(&mut bytes).is_ok());
    attack(0x5a, 20_000, vec![bytes.to_vec()], |bytes| {
        HandshakePacket::decode(bytes).is_ok()
    });
    let mut dice = Dice::new(0x5b);
    for _ in 0..1_500 * factor() {
        let _ = verifier.verify(&dice.mutated(&request, &request), NOW);
    }
    attack(0x5c, 20_000, vec![claims()], |claims| {
        let verified = verifier.verify_game_server_token(&rs256(claims), NOW);
        let Ok(verified) = verified else {
            return false;
        };
        let name = verified.identity.display_name;
        assert!(!name.chars().any(char::is_control) && name.len() <= 64);
        true
    });
}

fn skin() -> Vec<u8> {
    let encode = |bytes: &[u8]| STANDARD.encode(bytes);
    serde_json::json!({
        "SkinId": "skin-id",
        "SkinResourcePatch": encode(br#"{"geometry":{"default":"geometry.x"}}"#),
        "SkinImageWidth": 2,
        "SkinImageHeight": 1,
        "SkinData": encode(&[1; 8]),
        "AnimatedImageData": [{
            "Image": encode(&[9; 4]), "ImageWidth": 1, "ImageHeight": 1,
            "Type": 1, "Frames": 2.0, "AnimationExpression": 1
        }],
        "CapeImageWidth": 1,
        "CapeImageHeight": 1,
        "CapeData": encode(&[13; 4]),
        "SkinGeometryData": encode(br#"{"a": [1, {"b": "c"}]}"#),
        "SkinGeometryDataEngineVersion": encode(b"1.26.70"),
        "SkinAnimationData": encode(b"anim"),
        "CapeId": "cape-id",
        "ArmSize": "slim",
        "SkinColor": "#102030",
        "PersonaPieces": [{
            "PieceId": "piece", "PieceType": "persona_hair",
            "PackId": "11111111-2222-3333-4444-555555555555",
            "IsDefault": true, "ProductId": "product"
        }],
        "PieceTintColors": [{
            "PieceType": "persona_hand",
            "Colors": ["#04010203", "#08050607", "#0c090a0b", "no"]
        }],
        "PremiumSkin": true,
        "PersonaSkin": false,
        "CapeOnClassicSkin": true
    })
    .to_string()
    .into_bytes()
}

#[test]
fn mutated_skins_are_read_or_refused() {
    attack(0x5d, 40_000, vec![skin()], |bytes| {
        Skin::from_client_data(bytes).is_ok()
    });
}

fn address(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn client(now: Instant) -> (Rtc, String, str0m::change::SdpPendingOffer) {
    let mut client = RtcConfig::new().build(now);
    if let Ok(candidate) = Candidate::host(address(41_020), Protocol::Udp) {
        client.add_local_candidate(candidate);
    }
    let mut api = client.sdp_api();
    for label in [RELIABLE_LABEL, UNRELIABLE_LABEL] {
        api.add_channel_with_config(ChannelConfig {
            label: label.into(),
            ordered: true,
            ..Default::default()
        });
    }
    let Some((offer, pending)) = api.apply() else {
        unreachable!("the offer has channels");
    };
    (client, offer.to_sdp_string(), pending)
}

#[test]
fn mutated_signaling_is_read_or_refused() {
    let now = Instant::now();
    let (_, sdp, _) = client(now);
    let identity = {
        let Ok(offer) = parse_offer(sdp.as_bytes()) else {
            unreachable!("the offer is valid");
        };
        let canonical = xo_nethernet::canonical_fingerprints(&offer.fingerprints);
        let compact = signed(r#"{"alg":"ES384"}"#, canonical.as_bytes());
        let parts: Vec<&str> = compact.split('.').collect();
        let assertion = serde_json::json!({
            "fingerprints": format!("{}..{}", parts[0], parts[2]),
            "token": rs256(&claims()),
        });
        serde_json::json!({
            "idp": {"domain": "auth.example", "protocol": "default"},
            "assertion": assertion.to_string(),
        })
        .to_string()
        .into_bytes()
    };
    let verifier = verifier();
    let offer_with =
        |identity: &[u8]| format!("{sdp}a=identity:{}\r\n", STANDARD.encode(identity)).into_bytes();
    let is_verified = |bytes: &[u8]| {
        parse_offer(bytes)
            .is_ok_and(|offer| verify_client_assertion(&offer, &verifier, NOW).is_ok())
    };
    assert!(is_verified(&offer_with(&identity)));
    let mut dice = Dice::new(0x5e);
    for _ in 0..1_000 * factor() {
        let _ = is_verified(&offer_with(&dice.mutated(&identity, &identity)));
    }

    let body = offer_with(&identity);
    let mut request = format!(
        "POST /v1/join/42 HTTP/1.1\r\nHost: xo\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(&body);
    let ping = b"GET /v1/join HTTP/1.1\r\nHost: xo\r\n\r\n".to_vec();
    attack(0x5f, 40_000, vec![request, ping], |bytes| {
        parse_request(bytes).is_ok()
    });
    attack(0x60, 20_000, vec![body], |bytes| parse_offer(bytes).is_ok());
    attack(0x61, 40, vec![sdp.clone().into_bytes()], |bytes| {
        let Ok(offer) = parse_offer(bytes) else {
            return false;
        };
        match PeerSession::accept_offer(&offer.sanitized_sdp, &[address(41_021)], now) {
            Ok(_) => true,
            Err(err) => {
                assert!(!err.to_string().chars().any(char::is_control), "{err}");
                false
            }
        }
    });
}

struct Pair {
    client: Rtc,
    server: PeerSession,
    now: Instant,
    is_open: bool,
    is_closed: bool,
    longest_message: usize,
}

impl Pair {
    fn new() -> Self {
        let now = Instant::now();
        let (mut client, offer, pending) = client(now);
        let accepted = PeerSession::accept_offer(&offer, &[address(41_021)], now);
        let Ok((server, answer)) = accepted else {
            unreachable!("the offer is valid");
        };
        let answer = str0m::change::SdpAnswer::from_sdp_string(&answer);
        assert!(answer.is_ok_and(|answer| client.sdp_api().accept_answer(pending, answer).is_ok()));
        Self {
            client,
            server,
            now,
            is_open: false,
            is_closed: false,
            longest_message: 0,
        }
    }

    fn step(&mut self, dice: &mut Dice, damage: usize) {
        self.now += Duration::from_millis(5);
        assert!(self.client.handle_input(Input::Timeout(self.now)).is_ok());
        let mut to_server = VecDeque::new();
        while self.client.is_alive() {
            match self.client.poll_output() {
                Ok(Output::Transmit(sent)) => {
                    to_server.push_back((sent.source, sent.destination, sent.contents.to_vec()));
                }
                Ok(Output::Event(Event::ChannelOpen(..))) => self.is_open = true,
                Ok(Output::Event(_)) => {}
                Ok(Output::Timeout(_)) | Err(_) => break,
            }
        }
        let mut events = Vec::new();
        for (source, destination, data) in to_server {
            for _ in 0..damage {
                let damaged = dice.mutated(&data, &data);
                let started = Instant::now();
                let _ = self.server.receive(self.now, source, destination, &damaged);
                self.server.advance(self.now, &mut events);
                assert!(started.elapsed() < LONGEST_CALL);
            }
            let _ = self.server.receive(self.now, source, destination, &data);
        }
        self.server.advance(self.now, &mut events);
        for event in events {
            match event {
                PeerEvent::Transmit {
                    source,
                    destination,
                    data,
                } => {
                    if let Ok(receive) = Receive::new(Protocol::Udp, source, destination, &data) {
                        let _ = self.client.handle_input(Input::Receive(self.now, receive));
                    }
                }
                PeerEvent::Message(message) => {
                    self.longest_message = self.longest_message.max(message.len());
                }
                PeerEvent::Closed(_) => self.is_closed = true,
                _ => {}
            }
        }
    }
}

#[test]
fn damaged_webrtc_datagrams_do_not_break_the_peer() {
    let mut dice = Dice::new(0x62);
    let mut opened = 0;
    for round in 0..6 * factor() {
        let damage = [0, 1, 6][usize::try_from(round % 3).unwrap_or_default()];
        let mut pair = Pair::new();
        for _ in 0..200 {
            pair.step(&mut dice, damage);
            if pair.is_closed {
                break;
            }
        }
        opened += u32::from(pair.is_open);
    }
    assert!(opened > 0);
}

#[test]
fn hostile_channel_frames_are_reassembled_or_refused() {
    let mut dice = Dice::new(0x63);
    let whole = vec![0x42_u8; 25_000];
    let mut frames = Vec::new();
    assert!(xo_nethernet::encode_segments(&whole, Channel::Reliable, &mut frames).is_ok());
    for _ in 0..2_000 * factor() {
        let mut reassembler = xo_nethernet::Reassembler::new();
        for frame in &frames {
            let bytes = match dice.below(3) {
                0 => dice.mutated(frame, frame),
                _ => frame.to_vec(),
            };
            let channel = match dice.below(8) {
                0 => Channel::Unreliable,
                _ => Channel::Reliable,
            };
            if let Ok(Some(message)) = reassembler.push(channel, &bytes) {
                assert!(message.len() <= MAX_MESSAGE_BYTES);
            }
        }
    }
}
