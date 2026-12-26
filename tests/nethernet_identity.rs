use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use p384::PublicKey;
use p384::ecdsa::signature::{Signer, Verifier};
use p384::ecdsa::{Signature, SigningKey, VerifyingKey};
use p384::pkcs8::DecodePublicKey;
use serde_json::Value;
use xo_nethernet::{
    Fingerprint, IdentityError, MAX_FINGERPRINTS, MAX_HOST_ADDRESSES, MAX_SDP_LINE_BYTES,
    MAX_SDP_LINES, SdpError, ServerIdentity, canonical_fingerprints, parse_offer,
    verify_client_assertion,
};
use xo_protocol::{
    AuthError, LoginVerifier, OIDC_AUDIENCE, OidcTokenVerifier, public_key_spki_from_scalar,
};

const NOW: i64 = 1_800_000_000;
const ISSUER: &str = "test-issuer";
const DIGEST: &str = "4A:AD:B9:B1:3F:82:18:3B:54:02:12:DF:3E:5D:49:6B";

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

fn offer_sdp(digest: &str, identity: Option<&str>) -> String {
    let mut sdp = format!("v=0\r\ns=-\r\nt=0 0\r\na=fingerprint:sha-256 {digest}\r\n");
    if let Some(identity) = identity {
        sdp.push_str(&format!("a=identity:{identity}\r\n"));
    }
    sdp.push_str("m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=mid:0\r\n");
    sdp
}

fn game_server_token(client: &[u8; 48], exp: i64) -> String {
    let claims = format!(
        r#"{{"exp":{exp},"iss":"{ISSUER}","aud":"{OIDC_AUDIENCE}","cpk":"{}","xid":"2535400000000000","xname":"Steve"}}"#,
        public_b64(client)
    );
    format!(
        "{}.{}.{}",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","kid":"k"}"#),
        URL_SAFE_NO_PAD.encode(claims),
        URL_SAFE_NO_PAD.encode("good")
    )
}

fn detached(signer: &[u8; 48], digest: &str) -> String {
    let fingerprints = [Fingerprint {
        algorithm: "sha-256".to_owned(),
        digest: digest.to_owned(),
    }];
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"ES384"}"#);
    let input = format!(
        "{header}.{}",
        URL_SAFE_NO_PAD.encode(canonical_fingerprints(&fingerprints))
    );
    let signature: Signature = SigningKey::from_slice(signer)
        .unwrap()
        .sign(input.as_bytes());
    format!("{header}..{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

fn identity_attribute(token: &str, fingerprints: &str, protocol: &str) -> String {
    let assertion = format!(r#"{{"fingerprints":"{fingerprints}","token":"{token}"}}"#);
    let envelope = serde_json::json!({
        "idp": {"domain": "auth.example", "protocol": protocol},
        "assertion": assertion,
    });
    STANDARD.encode(envelope.to_string())
}

fn verify(sdp: &str) -> Result<xo_nethernet::ClientIdentity, IdentityError> {
    let verifier = LoginVerifier::new(FakeOidc).unwrap();
    verify_client_assertion(&parse_offer(sdp.as_bytes()).unwrap(), &verifier, NOW)
}

#[test]
fn parses_fingerprints_and_strips_the_identity_attribute() {
    let sdp = offer_sdp(DIGEST, Some("abc"));
    let offer = parse_offer(sdp.as_bytes()).unwrap();

    assert_eq!(offer.identity.as_deref(), Some("abc"));
    assert_eq!(offer.sanitized_sdp, offer_sdp(DIGEST, None));
    assert_eq!(
        canonical_fingerprints(&offer.fingerprints),
        format!(r#"{{"fingerprint":[{{"algorithm":"sha-256","digest":"{DIGEST}"}}]}}"#)
    );
}

#[test]
fn sdp_limits_and_malformed_attributes_are_rejected() {
    let parse = |sdp: String| parse_offer(sdp.as_bytes()).unwrap_err();

    assert_eq!(parse_offer(&[0xff, 0xfe]).unwrap_err(), SdpError::NotUtf8);
    assert_eq!(
        parse("a=x\n".repeat(MAX_SDP_LINES + 1)),
        SdpError::TooManyLines
    );
    assert_eq!(
        parse(format!("a={}\n", "x".repeat(MAX_SDP_LINE_BYTES))),
        SdpError::LineTooLong
    );
    let many: String = (0..=MAX_FINGERPRINTS)
        .map(|index| format!("a=fingerprint:sha-256 AA:{index:02X}\n"))
        .collect();
    assert_eq!(parse(many), SdpError::TooManyFingerprints);
    assert_eq!(
        parse("a=fingerprint:sha-256 AA:BB\na=fingerprint:sha-256 AA:BB\n".to_owned()),
        SdpError::InvalidFingerprint
    );
    assert_eq!(
        parse("a=fingerprint:sha-256\n".to_owned()),
        SdpError::InvalidFingerprint
    );
    assert_eq!(
        parse("a=fingerprint:sha-256 ZZ\n".to_owned()),
        SdpError::InvalidFingerprint
    );
    assert_eq!(
        parse("a=identity:a\na=identity:b\n".to_owned()),
        SdpError::DuplicateIdentity
    );
}

#[test]
fn an_identity_may_be_longer_than_the_other_lines() {
    let long = "a".repeat(5_000);
    let offer = parse_offer(format!("v=0\r\na=identity:{long}\r\n").as_bytes());
    assert_eq!(offer.map(|offer| offer.identity), Ok(Some(long)));
    let endless = "a".repeat(16 * 1024 + 1);
    let offer = parse_offer(format!("v=0\r\na=identity:{endless}\r\n").as_bytes());
    assert_eq!(offer.err(), Some(SdpError::IdentityTooLarge));
}

#[test]
fn accepts_a_valid_client_assertion() {
    let client = scalar(3);
    let attribute = identity_attribute(
        &game_server_token(&client, NOW + 600),
        &detached(&client, DIGEST),
        "default",
    );
    let identity = verify(&offer_sdp(DIGEST, Some(&attribute))).unwrap();

    let player = identity.player.unwrap();
    assert_eq!(player.display_name, "Steve");
    assert_eq!(player.xuid.as_deref(), Some("2535400000000000"));
    assert_eq!(
        STANDARD.encode(identity.client_public_key),
        public_b64(&client)
    );
}

#[test]
fn rejects_tampered_or_unauthorized_assertions() {
    let client = scalar(3);
    let token = game_server_token(&client, NOW + 600);
    let signed = detached(&client, DIGEST);
    let attribute = identity_attribute(&token, &signed, "default");

    assert_eq!(
        verify(&offer_sdp(DIGEST, None)).unwrap_err(),
        IdentityError::MissingIdentity
    );
    assert_eq!(
        verify(&offer_sdp("AA:BB:CC", Some(&attribute))).unwrap_err(),
        IdentityError::InvalidFingerprintSignature
    );
    assert_eq!(
        verify(&offer_sdp(
            DIGEST,
            Some(&identity_attribute(
                &token,
                &detached(&scalar(4), DIGEST),
                "default"
            ))
        ))
        .unwrap_err(),
        IdentityError::InvalidFingerprintSignature
    );
    assert_eq!(
        verify(&offer_sdp(
            DIGEST,
            Some(&identity_attribute(
                &game_server_token(&client, NOW - 600),
                &signed,
                "default"
            ))
        ))
        .unwrap_err(),
        IdentityError::Token(AuthError::Expired)
    );
    assert_eq!(
        verify(&offer_sdp(
            DIGEST,
            Some(&identity_attribute(&token, &signed, "other"))
        ))
        .unwrap_err(),
        IdentityError::UnsupportedProvider
    );
    assert_eq!(
        verify(&offer_sdp(DIGEST, Some("not base64!"))).unwrap_err(),
        IdentityError::InvalidEnvelope
    );
    assert_eq!(
        verify("v=0\r\na=identity:e30=\r\n").unwrap_err(),
        IdentityError::InvalidEnvelope
    );
}

#[test]
fn signed_answer_carries_a_verifiable_server_assertion() {
    let server = ServerIdentity::new(&scalar(5), "xo.example").unwrap();
    let answer = offer_sdp(DIGEST, None);
    let signed = server.sign_answer(&answer, NOW).unwrap();

    let lines: Vec<&str> = signed.split("\r\n").collect();
    let media_index = lines
        .iter()
        .position(|line| line.starts_with("m="))
        .unwrap();
    assert!(lines[media_index - 1].starts_with("a=identity:"));

    let parsed = parse_offer(signed.as_bytes()).unwrap();
    assert_eq!(parsed.sanitized_sdp, answer);
    let envelope: Value =
        serde_json::from_slice(&STANDARD.decode(parsed.identity.unwrap()).unwrap()).unwrap();
    assert_eq!(envelope["idp"]["domain"], "xo.example");
    assert_eq!(envelope["idp"]["protocol"], "default");
    let assertion: Value = serde_json::from_str(envelope["assertion"].as_str().unwrap()).unwrap();

    let server_public =
        PublicKey::from_public_key_der(&public_key_spki_from_scalar(&scalar(5)).unwrap()).unwrap();
    let verifying = VerifyingKey::from(server_public);

    let token = assertion["token"].as_str().unwrap();
    let (signing_input, signature) = token.rsplit_once('.').unwrap();
    verifying
        .verify(
            signing_input.as_bytes(),
            &Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap(),
        )
        .unwrap();
    let claims: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(signing_input.split('.').nth(1).unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(claims["cpk"]["kty"], "EC");
    assert_eq!(claims["cpk"]["crv"], "P-384");
    assert_eq!(claims["iat"], NOW);
    assert_eq!(claims["exp"], NOW + 300);

    let detached_jws = assertion["fingerprints"].as_str().unwrap();
    let (header, signature) = detached_jws.split_once("..").unwrap();
    let fingerprints = parse_offer(answer.as_bytes()).unwrap().fingerprints;
    let input = format!(
        "{header}.{}",
        URL_SAFE_NO_PAD.encode(canonical_fingerprints(&fingerprints))
    );
    verifying
        .verify(
            input.as_bytes(),
            &Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap(),
        )
        .unwrap();
}

#[test]
fn server_identity_rejects_bad_keys_and_unsignable_answers() {
    assert!(matches!(
        ServerIdentity::new(&[0; 48], "xo"),
        Err(IdentityError::InvalidPrivateKey)
    ));
    let server = ServerIdentity::new(&scalar(5), "xo").unwrap();
    assert_eq!(
        server
            .sign_answer("v=0\r\nm=application 9\r\n", NOW)
            .unwrap_err(),
        IdentityError::NoFingerprints
    );
}

#[test]
fn collects_bounded_host_candidate_addresses() {
    let mut sdp = String::from("v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n");
    sdp.push_str("a=candidate:1 1 udp 2122129151 192.168.1.68 51412 typ host generation 0\r\n");
    sdp.push_str("a=candidate:2 1 UDP 2122262783 2806:101e::1 51413 typ host\r\n");
    sdp.push_str(
        "a=candidate:3 1 udp 1686052607 203.0.113.9 51412 typ srflx raddr 0.0.0.0 rport 0\r\n",
    );
    sdp.push_str("a=candidate:4 1 udp 2122129151 abc.local 51415 typ host\r\n");
    sdp.push_str("a=candidate:5 1 tcp 1518149375 10.0.0.2 9 typ host tcptype active\r\n");
    sdp.push_str("a=candidate:6 1 udp 2122129151 192.168.1.68 51416 typ host\r\n");
    let offer = parse_offer(sdp.as_bytes()).unwrap();
    assert_eq!(
        offer.host_addresses,
        vec![
            "192.168.1.68".parse::<std::net::IpAddr>().unwrap(),
            "2806:101e::1".parse().unwrap()
        ]
    );

    let many: String = (0..=MAX_HOST_ADDRESSES)
        .map(|index| format!("a=candidate:{index} 1 udp 1 10.0.0.{index} 9 typ host\r\n"))
        .collect();
    assert_eq!(
        parse_offer(many.as_bytes()).unwrap().host_addresses.len(),
        MAX_HOST_ADDRESSES
    );
}
