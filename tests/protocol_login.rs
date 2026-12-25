use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use bytes::{Bytes, BytesMut};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use xo_protocol::{
    AuthError, BatchCodec, BatchLimits, BatchMode, BatchStage, CompressionAlgorithm,
    DISCONNECT_REASON_NOT_AUTHENTICATED, HandshakePacket, Login, LoginAction, LoginRejection,
    LoginSequence, LoginSettings, LoginVerifier, NetworkSettings, OIDC_AUDIENCE, OidcTokenVerifier,
    PROTOCOL_VERSION, PlayStatusKind, ProtocolError, RequestNetworkSettings, SctpRecoveryProfile,
    derive_shared_key_from_scalar, public_key_spki_from_scalar,
};

const NOW: i64 = 1_800_000_000;
const ISSUER: &str = "test-issuer";
const SALT: [u8; 16] = [9; 16];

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

fn public_b64(scalar: &[u8; 48]) -> String {
    STANDARD.encode(public_key_spki_from_scalar(scalar).unwrap())
}

fn settings(require_xbox_auth: bool) -> LoginSettings {
    LoginSettings {
        network_settings: NetworkSettings {
            compression_threshold: 256,
            compression_algorithm: CompressionAlgorithm::Flate,
            client_throttle: false,
            client_throttle_threshold: 0,
            client_throttle_scalar: 0.0,
            sctp_recovery_profile: SctpRecoveryProfile::Fast,
        },
        require_xbox_auth,
        encryption: true,
    }
}

fn sequence(require_xbox_auth: bool) -> Exchange {
    Exchange::new(LoginSequence::new(
        settings(require_xbox_auth),
        scalar(5),
        SALT,
    ))
}

fn claims(client: &[u8; 48], extra: &str) -> String {
    format!(
        r#"{{"exp":{},"iss":"{ISSUER}","aud":"{OIDC_AUDIENCE}","cpk":"{}","xname":"Steve"{extra}}}"#,
        NOW + 600,
        public_b64(client)
    )
}

fn es384(client: &[u8; 48], claims: &str) -> String {
    let header = format!(r#"{{"alg":"ES384","x5u":"{}"}}"#, public_b64(client));
    let mut token = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header),
        URL_SAFE_NO_PAD.encode(claims)
    );
    let key = SigningKey::from_slice(client).unwrap();
    let signature: Signature = key.sign(token.as_bytes());
    token.push('.');
    token.push_str(&URL_SAFE_NO_PAD.encode(signature.to_bytes()));
    token
}

fn rs256(claims: &str) -> String {
    format!(
        "{}.{}.{}",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","kid":"k"}"#),
        URL_SAFE_NO_PAD.encode(claims),
        URL_SAFE_NO_PAD.encode("good")
    )
}

fn login_packet(
    client: &[u8; 48],
    authentication_type: u8,
    token: &str,
    protocol: i32,
) -> HandshakePacket {
    login_packet_with(
        client,
        authentication_type,
        token,
        protocol,
        r#"{"DeviceOS":7}"#,
    )
}

fn login_packet_with(
    client: &[u8; 48],
    authentication_type: u8,
    token: &str,
    protocol: i32,
    client_data: &str,
) -> HandshakePacket {
    let chain = format!(r#"{{"AuthenticationType":{authentication_type},"Token":"{token}"}}"#);
    let client_data = es384(client, client_data);
    let mut request = Vec::new();
    for section in [chain.as_str(), client_data.as_str()] {
        request.extend_from_slice(&i32::try_from(section.len()).unwrap().to_le_bytes());
        request.extend_from_slice(section.as_bytes());
    }
    HandshakePacket::Login(Login {
        client_protocol: protocol,
        connection_request: Bytes::from(request),
    })
}

fn xbox_login(client: &[u8; 48]) -> HandshakePacket {
    let token = rs256(&claims(client, r#","xid":"2535400000000000""#));
    login_packet(client, 0, &token, PROTOCOL_VERSION)
}

fn offline_login(client: &[u8; 48]) -> HandshakePacket {
    let token = es384(
        client,
        &claims(
            client,
            r#","leguuid":"01234567-89ab-cdef-0123-456789abcdef""#,
        ),
    );
    login_packet(client, 2, &token, PROTOCOL_VERSION)
}

fn request_settings(protocol: i32) -> HandshakePacket {
    HandshakePacket::RequestNetworkSettings(RequestNetworkSettings {
        client_protocol: protocol,
    })
}

struct Exchange {
    login: LoginSequence,
    server: BatchCodec,
    client: BatchCodec,
}

impl Exchange {
    fn new(login: LoginSequence) -> Self {
        let codec = || BatchCodec::new(BatchMode::RakNet, BatchLimits::default());
        Self {
            login,
            server: codec(),
            client: codec(),
        }
    }

    fn frame(&mut self, packets: &[HandshakePacket]) -> BytesMut {
        let encoded: Vec<BytesMut> = packets
            .iter()
            .map(|packet| {
                let mut bytes = BytesMut::new();
                packet.encode(&mut bytes).unwrap();
                bytes
            })
            .collect();
        let payloads: Vec<&[u8]> = encoded.iter().map(|bytes| &bytes[..]).collect();
        let mut frame = BytesMut::new();
        self.client.encode(&payloads, &mut frame).unwrap();
        frame
    }

    fn receive(&mut self, frame: &[u8]) -> Result<Vec<LoginAction>, ProtocolError> {
        let verifier = LoginVerifier::new(FakeOidc).unwrap();
        let mut out = Vec::new();
        let result = self
            .login
            .receive(&mut self.server, frame, &verifier, NOW, &mut out);
        if let Err(err) = result {
            assert_eq!(out, []);
            return Err(err);
        }
        Ok(out)
    }

    fn apply(&mut self, actions: &[LoginAction]) {
        for codec in [&mut self.server, &mut self.client] {
            for action in actions {
                match action {
                    LoginAction::EnableCompression(stage) => codec.set_stage(*stage),
                    LoginAction::EnableEncryption(key) => codec.enable_encryption(*key).unwrap(),
                    _ => {}
                }
            }
        }
    }
}

fn step(
    exchange: &mut Exchange,
    packet: HandshakePacket,
) -> Result<Vec<LoginAction>, ProtocolError> {
    let frame = exchange.frame(&[packet]);
    let actions = exchange.receive(&frame)?;
    exchange.apply(&actions);
    Ok(actions)
}

#[test]
fn full_login_orders_compression_encryption_and_success() {
    let client = scalar(3);
    let mut login = sequence(true);

    let actions = step(&mut login, request_settings(PROTOCOL_VERSION)).unwrap();
    assert!(matches!(
        actions.as_slice(),
        [
            LoginAction::Send(HandshakePacket::NetworkSettings(_)),
            LoginAction::EnableCompression(BatchStage::PostSettings {
                algorithm: CompressionAlgorithm::Flate,
                threshold: 256,
                ..
            }),
        ]
    ));

    let actions = step(&mut login, xbox_login(&client)).unwrap();
    let [
        LoginAction::Send(HandshakePacket::ServerToClientHandshake(handshake)),
        LoginAction::EnableEncryption(key),
    ] = actions.as_slice()
    else {
        panic!("unexpected actions: {actions:?}");
    };
    let server_public = public_key_spki_from_scalar(&scalar(5)).unwrap();
    assert_eq!(
        *key,
        derive_shared_key_from_scalar(&client, &server_public, &SALT).unwrap()
    );
    assert_eq!(
        handshake.jwt.iter().filter(|byte| **byte == b'.').count(),
        2
    );
    assert!(!login.login.is_complete());

    let actions = step(&mut login, HandshakePacket::ClientToServerHandshake).unwrap();
    let [
        LoginAction::Send(HandshakePacket::PlayStatus(status)),
        LoginAction::Authenticated(verified),
    ] = actions.as_slice()
    else {
        panic!("unexpected actions: {actions:?}");
    };
    assert_eq!(status.status, PlayStatusKind::LoginSuccess);
    assert_eq!(verified.identity.display_name, "Steve");
    assert!(verified.xbox_authenticated);
    assert!(login.login.is_complete());
}

#[test]
fn incompatible_protocols_get_a_play_status_and_are_rejected() {
    for (protocol, expected) in [
        (PROTOCOL_VERSION - 1, PlayStatusKind::LoginFailedClient),
        (PROTOCOL_VERSION + 1, PlayStatusKind::LoginFailedServer),
    ] {
        let actions = step(&mut sequence(true), request_settings(protocol)).unwrap();
        let [
            LoginAction::Send(HandshakePacket::PlayStatus(status)),
            LoginAction::Reject(LoginRejection::IncompatibleProtocol(rejected)),
        ] = actions.as_slice()
        else {
            panic!("unexpected actions: {actions:?}");
        };
        assert_eq!((status.status, *rejected), (expected, protocol));
    }

    let mut login = sequence(true);
    step(&mut login, request_settings(PROTOCOL_VERSION)).unwrap();
    let stale = login_packet(&scalar(3), 0, "x", PROTOCOL_VERSION - 1);
    let actions = step(&mut login, stale).unwrap();
    assert!(matches!(
        actions.as_slice(),
        [
            LoginAction::Send(HandshakePacket::PlayStatus(_)),
            LoginAction::Reject(LoginRejection::IncompatibleProtocol(_))
        ]
    ));
}

#[test]
fn unauthenticated_players_follow_the_xbox_requirement() {
    let client = scalar(3);
    for (require, accepted) in [(true, false), (false, true)] {
        let mut login = sequence(require);
        step(&mut login, request_settings(PROTOCOL_VERSION)).unwrap();
        let actions = step(&mut login, offline_login(&client)).unwrap();
        if accepted {
            assert!(matches!(
                actions.as_slice(),
                [
                    LoginAction::Send(HandshakePacket::ServerToClientHandshake(_)),
                    LoginAction::EnableEncryption(_)
                ]
            ));
        } else {
            let [
                LoginAction::Send(HandshakePacket::Disconnect(disconnect)),
                LoginAction::Reject(LoginRejection::Unauthenticated),
            ] = actions.as_slice()
            else {
                panic!("unexpected actions: {actions:?}");
            };
            assert_eq!(disconnect.reason, DISCONNECT_REASON_NOT_AUTHENTICATED);
        }
    }
}

#[test]
fn invalid_credentials_disconnect_without_leaking_the_cause() {
    let client = scalar(3);
    let mut login = sequence(true);
    step(&mut login, request_settings(PROTOCOL_VERSION)).unwrap();

    let expired = rs256(&claims(&client, r#","xid":"2535400000000000""#).replace(
        &format!("\"exp\":{}", NOW + 600),
        &format!("\"exp\":{}", NOW - 600),
    ));
    let actions = step(
        &mut login,
        login_packet(&client, 0, &expired, PROTOCOL_VERSION),
    )
    .unwrap();
    let [
        LoginAction::Send(HandshakePacket::Disconnect(disconnect)),
        LoginAction::Reject(LoginRejection::Auth(AuthError::Expired)),
    ] = actions.as_slice()
    else {
        panic!("unexpected actions: {actions:?}");
    };
    assert_eq!(disconnect.message, "Authentication failed");
}

#[test]
fn packets_out_of_order_or_after_completion_are_errors() {
    assert_eq!(
        step(&mut sequence(true), xbox_login(&scalar(3))).unwrap_err(),
        ProtocolError::UnexpectedLoginPacket(1)
    );
    assert_eq!(
        step(
            &mut sequence(true),
            HandshakePacket::ClientToServerHandshake
        )
        .unwrap_err(),
        ProtocolError::UnexpectedLoginPacket(4)
    );

    let mut login = sequence(false);
    step(&mut login, request_settings(PROTOCOL_VERSION)).unwrap();
    step(&mut login, offline_login(&scalar(3))).unwrap();
    step(&mut login, HandshakePacket::ClientToServerHandshake).unwrap();
    assert_eq!(
        step(&mut login, request_settings(PROTOCOL_VERSION)).unwrap_err(),
        ProtocolError::UnexpectedLoginPacket(193)
    );
}

fn nethernet_sequence() -> LoginSequence {
    let mut settings = settings(true);
    settings.encryption = false;
    LoginSequence::new(settings, scalar(5), SALT)
}

fn assert_success(actions: &[LoginAction]) {
    assert_eq!(actions.len(), 2);
    assert!(matches!(
        &actions[0],
        LoginAction::Send(HandshakePacket::PlayStatus(status))
            if status.status == PlayStatusKind::LoginSuccess
    ));
    assert!(matches!(&actions[1], LoginAction::Authenticated(login) if login.xbox_authenticated));
}

#[test]
fn unencrypted_login_succeeds_without_a_server_handshake() {
    let client = scalar(7);
    let mut sequence = Exchange::new(nethernet_sequence());
    step(&mut sequence, request_settings(PROTOCOL_VERSION)).unwrap();
    assert_success(&step(&mut sequence, xbox_login(&client)).unwrap());
    assert!(sequence.login.is_complete());

    let mut bound = Exchange::new(
        nethernet_sequence().with_transport_key(public_key_spki_from_scalar(&client).unwrap()),
    );
    step(&mut bound, request_settings(PROTOCOL_VERSION)).unwrap();
    assert_success(&step(&mut bound, xbox_login(&client)).unwrap());
}

#[test]
fn a_login_without_the_nonce_of_the_server_is_rejected() {
    let client = scalar(7);
    let token = rs256(&claims(&client, r#","xid":"2535400000000000""#));
    let with_data = |data: &str| {
        let sequence = nethernet_sequence().with_expected_nonce("c0ffee".to_owned());
        let mut sequence = Exchange::new(sequence);
        step(&mut sequence, request_settings(PROTOCOL_VERSION)).unwrap();
        let login = login_packet_with(&client, 0, &token, PROTOCOL_VERSION, data);
        step(&mut sequence, login).unwrap()
    };
    assert_success(&with_data(r#"{"Nonce":"c0ffee"}"#));
    for data in [
        r#"{"Nonce":"other"}"#,
        r#"{"DeviceOS":7}"#,
        r#"{"Nonce":1}"#,
    ] {
        let refused = LoginAction::Reject(LoginRejection::NonceMismatch);
        assert_eq!(with_data(data)[1], refused, "{data}");
    }
}

#[test]
fn a_login_key_other_than_the_transport_key_is_rejected() {
    let client = scalar(7);
    let mut sequence = Exchange::new(
        nethernet_sequence().with_transport_key(public_key_spki_from_scalar(&scalar(8)).unwrap()),
    );
    step(&mut sequence, request_settings(PROTOCOL_VERSION)).unwrap();
    let actions = step(&mut sequence, xbox_login(&client)).unwrap();
    assert!(matches!(
        &actions[0],
        LoginAction::Send(HandshakePacket::Disconnect(disconnect))
            if disconnect.reason == DISCONNECT_REASON_NOT_AUTHENTICATED
    ));
    assert_eq!(
        actions[1],
        LoginAction::Reject(LoginRejection::TransportKeyMismatch)
    );
    assert!(!sequence.login.is_complete());
}

#[test]
fn a_replayed_login_cannot_answer_the_handshake_in_its_own_batch() {
    let client = scalar(3);
    let mut exchange = sequence(true);
    step(&mut exchange, request_settings(PROTOCOL_VERSION)).unwrap();
    let replayed = exchange.frame(&[
        xbox_login(&client),
        HandshakePacket::ClientToServerHandshake,
    ]);
    assert_eq!(
        exchange.receive(&replayed),
        Err(ProtocolError::TrailingLoginPackets)
    );
    assert_eq!(
        step(&mut exchange, HandshakePacket::ClientToServerHandshake),
        Err(ProtocolError::UnexpectedLoginPacket(4))
    );
    assert!(!exchange.login.is_complete());
}

#[test]
fn the_handshake_answer_must_arrive_encrypted() {
    let mut exchange = sequence(true);
    step(&mut exchange, request_settings(PROTOCOL_VERSION)).unwrap();
    let plain = exchange.frame(&[HandshakePacket::ClientToServerHandshake]);
    let login = exchange.frame(&[xbox_login(&scalar(3))]);
    let actions = exchange.receive(&login).unwrap();
    assert_eq!(
        exchange.receive(&plain),
        Err(ProtocolError::UnencryptedLogin)
    );

    let mut exchange = sequence(true);
    step(&mut exchange, request_settings(PROTOCOL_VERSION)).unwrap();
    exchange.receive(&login).unwrap();
    exchange.apply(&actions);
    assert_eq!(
        exchange.receive(&plain),
        Err(ProtocolError::EncryptedPayloadTooShort)
    );
    assert!(!exchange.login.is_complete());
}

#[test]
fn a_login_sent_before_the_settings_answer_is_refused() {
    let mut exchange = sequence(true);
    let hasty = exchange.frame(&[request_settings(PROTOCOL_VERSION), xbox_login(&scalar(3))]);
    assert_eq!(
        exchange.receive(&hasty),
        Err(ProtocolError::TrailingLoginPackets)
    );
}

#[test]
fn an_empty_batch_ends_the_login() {
    let mut login = sequence(true);
    step(&mut login, request_settings(PROTOCOL_VERSION)).unwrap();
    assert_eq!(
        login.receive(&[0xfe, 0xff]),
        Err(ProtocolError::EmptyPacket)
    );
    let late = login.frame(&[xbox_login(&scalar(3))]);
    assert!(login.receive(&late).is_err());
}
