use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use p384::ecdsa::signature::{Signer, Verifier};
use p384::ecdsa::{Signature, SigningKey, VerifyingKey};
use xo_protocol::{
    AuthError, LoginVerifier, OIDC_AUDIENCE, OidcTokenVerifier, public_key_spki_from_scalar,
    server_handshake_jwt,
};

const NOW: i64 = 1_800_000_000;
const ISSUER: &str = "test-issuer";
const XUID: &str = "2535400000000000";
const LEG_UUID: &str = "01234567-89ab-cdef-0123-456789abcdef";

struct FakeOidc;

impl OidcTokenVerifier for FakeOidc {
    fn trusts_issuer(&self, issuer: &str) -> bool {
        issuer == ISSUER
    }

    fn verify_rs256(&self, key_id: &str, _signing_input: &[u8], signature: &[u8]) -> bool {
        key_id == "kid-1" && signature == b"good"
    }
}

struct Key {
    signing: SigningKey,
    public: String,
}

fn key(seed: u8) -> Key {
    let mut scalar = [0_u8; 48];
    scalar[47] = seed;
    Key {
        signing: SigningKey::from_slice(&scalar).unwrap(),
        public: STANDARD.encode(public_key_spki_from_scalar(&scalar).unwrap()),
    }
}

fn jwt(signer: &Key, claims: &str) -> String {
    let header = format!(r#"{{"alg":"ES384","x5u":"{}"}}"#, signer.public);
    let mut token = URL_SAFE_NO_PAD.encode(header);
    token.push('.');
    token.push_str(&URL_SAFE_NO_PAD.encode(claims));
    let signature: Signature = signer.signing.sign(token.as_bytes());
    token.push('.');
    token.push_str(&URL_SAFE_NO_PAD.encode(signature.to_bytes()));
    token
}

fn rs256(claims: &str) -> String {
    format!(
        "{}.{}.{}",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","kid":"kid-1"}"#),
        URL_SAFE_NO_PAD.encode(claims),
        URL_SAFE_NO_PAD.encode("good")
    )
}

fn request(chain_json: &str, client: &Key) -> Vec<u8> {
    let client_jwt = jwt(client, r#"{"DeviceOS":7}"#);
    let mut out = Vec::new();
    for section in [chain_json, client_jwt.as_str()] {
        out.extend_from_slice(&i32::try_from(section.len()).unwrap().to_le_bytes());
        out.extend_from_slice(section.as_bytes());
    }
    out
}

fn token_json(authentication_type: u8, token: &str) -> String {
    format!(r#"{{"AuthenticationType":{authentication_type},"Token":"{token}"}}"#)
}

fn chain_json(chain: &[String]) -> String {
    let list: Vec<String> = chain.iter().map(|link| format!(r#""{link}""#)).collect();
    format!(r#"{{"chain":[{}]}}"#, list.join(","))
}

fn oidc_claims(client: &Key, extra: &str) -> String {
    format!(
        r#"{{"exp":{},"nbf":{},"iss":"{ISSUER}","aud":"{OIDC_AUDIENCE}","cpk":"{}","xname":"Steve"{extra}}}"#,
        NOW + 600,
        NOW - 600,
        client.public
    )
}

fn legacy_link(signer: &Key, next: &Key, extra: &str) -> String {
    jwt(
        signer,
        &format!(
            r#"{{"exp":{},"iss":"Mojang","identityPublicKey":"{}"{extra}}}"#,
            NOW + 600,
            next.public
        ),
    )
}

fn extra_data(xuid: &str, name: &str) -> String {
    format!(r#","extraData":{{"XUID":"{xuid}","identity":"{LEG_UUID}","displayName":"{name}"}}"#)
}

fn verifier(root: &Key) -> LoginVerifier<FakeOidc> {
    LoginVerifier::new(FakeOidc)
        .unwrap()
        .with_mojang_root(&STANDARD.decode(&root.public).unwrap())
        .unwrap()
}

#[test]
fn full_token_derives_uuid_from_xuid_and_keeps_play_fab_ids() {
    let client = key(3);
    let claims = oidc_claims(
        &client,
        &format!(r#","xid":"{XUID}","mid":"PF","tid":"20CA2""#),
    );
    let login = verifier(&key(9))
        .verify(&request(&token_json(0, &rs256(&claims)), &client), NOW)
        .unwrap();

    assert!(login.xbox_authenticated);
    assert_eq!(login.identity.display_name, "Steve");
    assert_eq!(login.identity.xuid.as_deref(), Some(XUID));
    assert_eq!(
        login.identity.uuid,
        [
            23, 67, 25, 204, 246, 159, 48, 216, 162, 121, 106, 206, 87, 242, 1, 30
        ]
    );
    assert_eq!(login.identity.play_fab_id.as_deref(), Some("PF"));
    assert_eq!(login.identity.play_fab_title_id.as_deref(), Some("20CA2"));
    assert_eq!(login.client_data, br#"{"DeviceOS":7}"#);
    assert_eq!(STANDARD.encode(login.client_public_key), client.public);
}

#[test]
fn full_token_rejects_bad_algorithm_window_and_foreign_client_data() {
    let client = key(3);
    let check = verifier(&key(9));
    let claims = oidc_claims(&client, &format!(r#","xid":"{XUID}""#));

    let es384 = request(&token_json(0, &jwt(&client, &claims)), &client);
    assert_eq!(
        check.verify(&es384, NOW),
        Err(AuthError::UnsupportedAlgorithm)
    );

    let good = request(&token_json(0, &rs256(&claims)), &client);
    assert_eq!(check.verify(&good, NOW + 661), Err(AuthError::Expired));
    assert_eq!(check.verify(&good, NOW - 661), Err(AuthError::NotYetValid));

    let foreign = request(&token_json(0, &rs256(&claims)), &key(4));
    assert_eq!(
        check.verify(&foreign, NOW),
        Err(AuthError::InvalidSignature)
    );
}

#[test]
fn self_signed_token_is_unauthenticated_and_ignores_xuid() {
    let client = key(3);
    let claims = oidc_claims(
        &client,
        &format!(r#","xid":"{XUID}","leguuid":"{LEG_UUID}""#),
    );
    let login = verifier(&key(9))
        .verify(
            &request(&token_json(2, &jwt(&client, &claims)), &client),
            NOW,
        )
        .unwrap();

    assert!(!login.xbox_authenticated);
    assert_eq!(login.identity.xuid, None);
    assert_eq!(login.identity.uuid[..4], [0x01, 0x23, 0x45, 0x67]);
}

#[test]
fn legacy_chain_of_three_requires_the_trusted_root() {
    let (first, root, intermediate, client) = (key(1), key(9), key(2), key(3));
    let chain = [
        legacy_link(&first, &root, ""),
        legacy_link(&root, &intermediate, ""),
        legacy_link(&intermediate, &client, &extra_data(XUID, "Alex")),
    ];
    let modern = format!(
        r#"{{"AuthenticationType":0,"Certificate":"{}","Token":""}}"#,
        chain_json(&chain).replace('"', "\\\"")
    );
    for body in [chain_json(&chain), modern] {
        let login = verifier(&root)
            .verify(&request(&body, &client), NOW)
            .unwrap();
        assert!(login.xbox_authenticated);
        assert_eq!(login.identity.display_name, "Alex");
    }

    let untrusted = request(&chain_json(&chain), &client);
    assert_eq!(
        LoginVerifier::new(FakeOidc)
            .unwrap()
            .verify(&untrusted, NOW),
        Err(AuthError::UntrustedChain)
    );
}

#[test]
fn legacy_chain_of_one_must_not_claim_an_xuid_or_a_bad_name() {
    let client = key(3);
    let check = verifier(&key(9));
    let single = |extra: &str| {
        request(
            &chain_json(&[legacy_link(&client, &client, extra)]),
            &client,
        )
    };

    let login = check.verify(&single(&extra_data("", "Alex")), NOW).unwrap();
    assert!(!login.xbox_authenticated);
    assert_eq!(
        check.verify(&single(&extra_data(XUID, "Alex")), NOW),
        Err(AuthError::UnexpectedXuid)
    );
    assert_eq!(
        check.verify(&single(&extra_data("", "bad  name")), NOW),
        Err(AuthError::InvalidDisplayName)
    );
}

#[test]
fn connection_request_framing_is_strict() {
    let client = key(3);
    let check = verifier(&key(9));
    let guest = request(&token_json(1, "x"), &client);
    assert_eq!(check.verify(&guest, NOW), Err(AuthError::GuestNotSupported));

    let mut trailing = guest.clone();
    trailing.push(0);
    assert_eq!(check.verify(&trailing, NOW), Err(AuthError::TrailingBytes));

    for bad in [
        &[][..],
        &[0, 0, 0, 0],
        &[255, 255, 255, 255],
        &[9, 0, 0, 0, b'{'],
    ] {
        assert_eq!(check.verify(bad, NOW), Err(AuthError::InvalidLength));
    }
    assert_eq!(
        check.verify(&guest[..guest.len() - 1], NOW),
        Err(AuthError::InvalidLength)
    );
}

#[test]
fn server_handshake_jwt_carries_the_salt_and_verifies() {
    let server = key(5);
    let mut scalar = [0_u8; 48];
    scalar[47] = 5;
    let salt = [7_u8; 16];
    let token = server_handshake_jwt(&scalar, &salt).unwrap();
    let token = std::str::from_utf8(&token).unwrap();

    let (input, signature) = token.rsplit_once('.').unwrap();
    let signature = URL_SAFE_NO_PAD.decode(signature).unwrap();
    assert_eq!(signature.len(), 96);
    VerifyingKey::from(&server.signing)
        .verify(
            input.as_bytes(),
            &Signature::from_slice(&signature).unwrap(),
        )
        .unwrap();

    let (header, claims) = input.split_once('.').unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.decode(header).unwrap(),
        format!(r#"{{"alg":"ES384","x5u":"{}"}}"#, server.public).into_bytes()
    );
    assert_eq!(
        URL_SAFE_NO_PAD.decode(claims).unwrap(),
        format!(r#"{{"salt":"{}"}}"#, STANDARD_NO_PAD.encode(salt)).into_bytes()
    );
}
