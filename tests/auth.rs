use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use xo_auth::{
    KeyError, MAX_JWKS_KEYS, MAX_RESPONSE_BYTES, OidcKeySet, OidcKeys, RefresherConfig,
    parse_discovery, parse_openid_configuration, spawn_key_refresher,
};
use xo_protocol::OidcTokenVerifier;

const MESSAGE: &[u8] = b"xo-auth-test-message";
const KEY_A_N: &str = "w8omZ_kLOzHOuPdZ8h4w5LY00JyW1FHtNnRvZVRUbhKKRVYnyYf3dewckyciIZqcQJ1UbrAwce_UdPbHa9ZzV67nk8uNprsKNqixc5n2wruG5Eoj7xxTsJVSUHD482FujAeLbFbeXnh8-_h2m-ucaUXSBFGONE5OGiFLHnhjBc-02VbhOLmCMnzlKitx5hksiad0xPeSb5gTRWA8GZeWATTqvqS1PwQSg7sji732F1gsxgg9uytylXY2RUuSi2H7XdjddcgIuaR9cNeoq25gYrGIUHd8gaaPNLCIlLnydJ2rCy8D370p_AaKynV3BPb2iSna08oOhdY2ET1Zo6kc5w";
const KEY_A_SIGNATURE: &str = "PlgagsZebHNzxJZdpT9azAlbGF0KK-J54OOVO9JQlY1Tm36Tpl63lgX6qB8VZK6_h3u-TNqfiJBfjMoFb9oxkcNe4RBBi0ckl7ZQSG8iGgjWyNQaUgl13OvRPToY5bGjp93o7udx3OYdG-87K6YAL8ehTkWdFbRxwTSBUfMXGtNYw8_0fTDllTQ6UH-U4kztm7d0y3D77jpiczyGTwn3KzQSut3Kd8hqiBilXjieGd4pmrVeLZI_rvmKGKrUa2uCEVPAv9zQkFgPb8rBNV-g7yVT1d2Wf_ssMCv0mlBaSqZDiWUyjqe4rY7XwhJqbXN2jfJGTPFjr_KBgghWIv5new";
const KEY_B_N: &str = "zvfFPVU3DXGpt5bYIqWFXknk2yR21XPQ1GSQGuTAKA8MsvvQOx1b8odTYAeAe3cI37vbFPpCq8oKY-ymrwvilTuO-stKqt0VYB0Eh_UPgiDQpC7QhU5Xl7Wd0VpIbei0ZyojKSDxi3e5N4y1GNO79KrqLnK2KS75XBk4plI_UzmDdVYj7wCmF_s2lCFWz_W_6Ws5hIX_7bLvykICmh6OYG6YFgqZQCOV6m3k0SWlora7YfhttjPUN3yJZDWoVM4VIwrF5__ZVQq__-RLiFU-L-Dc-eLEq5f24VEe7Wc6mWfEnxWaaEoq-Z4iRb4r-lI8T7Td9hXimot3f3taYeFMLQ";
const KEY_B_SIGNATURE: &str = "t1OuuZzQvTwZiYB27-6xjdyEBJqpDO8sBKwWmWAPrCjQ9eMuG6Sqmg4kUokt1NdVdIjB3FbQ3Kxk92_sMy26uRVVAU4_wFFJO52lnW6mVN8PtIxVBAtJHhPK9LCodBqMNge6nyog4Lla8izR_8JDlQdSdNPXAo8wXUfGjODf4YvJjwwqthARSTat5W83pTzXArIL9M0teBK9PzsjZfZwcRVVXDVo7eqmJiwaaZ3cy3Ro8Ol9vqYXzFpGUelsozcc7lXvafiZL2KuLpnmLcpO3U0f98MMdx6wn06tcXgcmBfUFz36-7aTbliJ_ZAzDQY4iGjlkPXnlbCSX6_6Zvct6g";

fn decode(signature: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(signature).unwrap()
}

fn jwk(key_id: &str, modulus: &str) -> String {
    format!(r#"{{"kty":"RSA","use":"sig","kid":"{key_id}","n":"{modulus}","e":"AQAB"}}"#)
}

fn jwks(entries: &[String]) -> String {
    format!(r#"{{"keys":[{}]}}"#, entries.join(","))
}

fn url(port: u16, path: &str) -> String {
    ["http:", "", &format!("127.0.0.1:{port}{path}")].join("/")
}

type Route = (&'static str, Vec<(u16, Vec<u8>)>);

async fn bind() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

fn serve(listener: TcpListener, routes: Vec<Route>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut hits = vec![0_usize; routes.len()];
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(read) => request.extend_from_slice(&chunk[..read]),
                }
            }
            let text = String::from_utf8_lossy(&request).into_owned();
            let path = text.split_whitespace().nth(1).unwrap_or_default();
            let found = routes.iter().position(|(route, _)| *route == path);
            let (status, body) = match found {
                Some(index) => {
                    let responses = &routes[index].1;
                    let response = &responses[hits[index].min(responses.len() - 1)];
                    hits[index] += 1;
                    response.clone()
                }
                None => (404, Vec::new()),
            };
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&body).await;
            let _ = stream.shutdown().await;
        }
    })
}

fn config(port: u16) -> RefresherConfig {
    RefresherConfig {
        discovery_url: url(port, "/discovery"),
        fallback_service_uri: url(port, ""),
        refresh_interval: Duration::from_secs(3600),
        min_refresh_gap: Duration::ZERO,
        retry_delay: Duration::from_millis(20),
        allow_loopback_http: true,
    }
}

async fn trusted(keys: &OidcKeys, issuer: &str) {
    timeout(Duration::from_secs(5), async {
        while !keys.trusts_issuer(issuer) {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

async fn stays_without_keys(keys: &OidcKeys, issuer: &str) {
    for _ in 0..20 {
        sleep(Duration::from_millis(10)).await;
        assert!(!keys.trusts_issuer(issuer));
        assert!(!keys.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    }
}

fn ok(body: String) -> Vec<(u16, Vec<u8>)> {
    vec![(200, body.into_bytes())]
}

#[test]
fn parses_discovery_and_openid_configuration() {
    let service = ["https:", "", "auth.example"].join("/");
    let discovery = format!(
        r#"{{"result":{{"serviceEnvironments":{{"auth":{{"prod":{{"serviceUri":"{service}"}}}}}}}}}}"#
    );
    assert_eq!(parse_discovery(discovery.as_bytes()).unwrap(), service);
    assert_eq!(parse_discovery(b"{}"), Err(KeyError::InvalidJson));
    assert_eq!(
        parse_discovery(
            br#"{"result":{"serviceEnvironments":{"auth":{"prod":{"serviceUri":""}}}}}"#
        ),
        Err(KeyError::MissingField("serviceUri"))
    );

    let configuration =
        parse_openid_configuration(br#"{"issuer":"iss","jwks_uri":"keys","extra":1}"#).unwrap();
    assert_eq!(configuration.issuer, "iss");
    assert_eq!(configuration.jwks_uri, "keys");
    assert_eq!(
        parse_openid_configuration(br#"{"issuer":"","jwks_uri":"keys"}"#),
        Err(KeyError::MissingField("issuer"))
    );
}

#[test]
fn key_set_verifies_rs256_signatures_by_key_id() {
    let keys =
        OidcKeySet::from_jwks(jwks(&[jwk("a", KEY_A_N), jwk("b", KEY_B_N)]).as_bytes()).unwrap();

    assert!(keys.contains("a") && keys.contains("b") && !keys.contains("c"));
    assert!(keys.verify("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    assert!(keys.verify("b", MESSAGE, &decode(KEY_B_SIGNATURE)));
    assert!(!keys.verify("a", MESSAGE, &decode(KEY_B_SIGNATURE)));
    assert!(!keys.verify("a", b"other message", &decode(KEY_A_SIGNATURE)));
    assert!(!keys.verify("c", MESSAGE, &decode(KEY_A_SIGNATURE)));
    assert!(!keys.verify("a", MESSAGE, &[1, 2, 3]));
}

#[test]
fn key_set_skips_unusable_keys_and_rejects_bad_documents() {
    let skipped = [
        r#"{"kty":"EC","use":"sig","kid":"ec","x":"AA","y":"AA"}"#.to_owned(),
        r#"{"kty":"RSA","use":"enc","kid":"enc","n":"wQ","e":"AQAB"}"#.to_owned(),
        jwk("short", "wQ"),
        jwk("good", KEY_A_N),
    ];
    let keys = OidcKeySet::from_jwks(jwks(&skipped).as_bytes()).unwrap();
    assert!(keys.contains("good"));
    assert!(!keys.contains("short") && !keys.contains("enc") && !keys.contains("ec"));

    assert_eq!(
        OidcKeySet::from_jwks(jwks(&skipped[..3]).as_bytes()).unwrap_err(),
        KeyError::NoUsableKeys
    );
    assert_eq!(
        OidcKeySet::from_jwks(jwks(&[jwk("a", KEY_A_N), jwk("a", KEY_B_N)]).as_bytes())
            .unwrap_err(),
        KeyError::DuplicateKeyId("a".to_owned())
    );
    let many: Vec<String> = (0..=MAX_JWKS_KEYS)
        .map(|index| jwk(&index.to_string(), KEY_A_N))
        .collect();
    assert_eq!(
        OidcKeySet::from_jwks(jwks(&many).as_bytes()).unwrap_err(),
        KeyError::TooManyKeys
    );
    assert_eq!(
        OidcKeySet::from_jwks(b"not json").unwrap_err(),
        KeyError::InvalidJson
    );
}

#[test]
fn fixed_keys_implement_the_login_verifier_trait() {
    let keys = OidcKeySet::from_jwks(jwks(&[jwk("a", KEY_A_N)]).as_bytes()).unwrap();
    let verifier = OidcKeys::fixed("issuer".to_owned(), keys);
    assert!(verifier.trusts_issuer("issuer") && !verifier.trusts_issuer("other"));
    assert!(verifier.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    assert!(!verifier.verify_rs256("zzz", MESSAGE, &decode(KEY_A_SIGNATURE)));
}

#[tokio::test]
async fn refresher_follows_discovery_and_openid_configuration() {
    let (listener, port) = bind().await;
    let discovery = format!(
        r#"{{"result":{{"serviceEnvironments":{{"auth":{{"prod":{{"serviceUri":"{}"}}}}}}}}}}"#,
        url(port, "")
    );
    let configuration = format!(
        r#"{{"issuer":"mojang-issuer","jwks_uri":"{}"}}"#,
        url(port, "/jwks")
    );
    let server = serve(
        listener,
        vec![
            ("/discovery", ok(discovery)),
            ("/.well-known/openid-configuration", ok(configuration)),
            ("/jwks", ok(jwks(&[jwk("a", KEY_A_N)]))),
        ],
    );

    let (keys, refresher) = spawn_key_refresher(config(port)).unwrap();
    trusted(&keys, "mojang-issuer").await;
    assert!(keys.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    refresher.abort();
    server.abort();
}

#[tokio::test]
async fn refresher_falls_back_when_discovery_and_configuration_fail() {
    let (listener, port) = bind().await;
    let server = serve(
        listener,
        vec![("/.well-known/keys", ok(jwks(&[jwk("a", KEY_A_N)])))],
    );

    let (keys, refresher) = spawn_key_refresher(config(port)).unwrap();
    trusted(&keys, &url(port, "/")).await;
    assert!(keys.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    refresher.abort();
    server.abort();
}

#[tokio::test]
async fn unknown_key_id_triggers_a_refresh() {
    let (listener, port) = bind().await;
    let server = serve(
        listener,
        vec![(
            "/.well-known/keys",
            vec![
                (200, jwks(&[jwk("a", KEY_A_N)]).into_bytes()),
                (
                    200,
                    jwks(&[jwk("a", KEY_A_N), jwk("b", KEY_B_N)]).into_bytes(),
                ),
            ],
        )],
    );

    let (keys, refresher) = spawn_key_refresher(config(port)).unwrap();
    trusted(&keys, &url(port, "/")).await;
    assert!(!keys.verify_rs256("b", MESSAGE, &decode(KEY_B_SIGNATURE)));
    timeout(Duration::from_secs(5), async {
        while !keys.verify_rs256("b", MESSAGE, &decode(KEY_B_SIGNATURE)) {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(keys.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    refresher.abort();
    server.abort();
}

#[tokio::test]
async fn refresher_rejects_insecure_urls_and_oversized_bodies() {
    let (listener, insecure_port) = bind().await;
    let insecure_server = serve(
        listener,
        vec![("/.well-known/keys", ok(jwks(&[jwk("a", KEY_A_N)])))],
    );
    let mut insecure = config(insecure_port);
    insecure.allow_loopback_http = false;
    let (keys, refresher) = spawn_key_refresher(insecure).unwrap();
    stays_without_keys(&keys, &url(insecure_port, "")).await;
    refresher.abort();
    insecure_server.abort();

    let (listener, port) = bind().await;
    let server = serve(
        listener,
        vec![(
            "/.well-known/keys",
            vec![(200, vec![b' '; MAX_RESPONSE_BYTES + 1])],
        )],
    );
    let (keys, refresher) = spawn_key_refresher(config(port)).unwrap();
    stays_without_keys(&keys, &url(port, "")).await;
    refresher.abort();
    server.abort();
}

#[tokio::test]
async fn keys_arrive_once_the_service_answers() {
    let configuration = |port| {
        let keys = url(port, "/jwks");
        format!(r#"{{"issuer":"mojang-issuer","jwks_uri":"{keys}"}}"#).into_bytes()
    };
    let (listener, port) = bind().await;
    let unavailable = || (503, Vec::new());
    let server = serve(
        listener,
        vec![
            (
                "/.well-known/openid-configuration",
                vec![unavailable(), unavailable(), (200, configuration(port))],
            ),
            ("/jwks", ok(jwks(&[jwk("a", KEY_A_N)]))),
        ],
    );
    let (keys, refresher) = spawn_key_refresher(config(port)).unwrap();
    assert!(!keys.trusts_issuer("mojang-issuer"));
    assert!(!keys.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    trusted(&keys, "mojang-issuer").await;
    assert!(keys.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
    refresher.abort();
    server.abort();
}

#[tokio::test]
async fn a_failed_refresh_keeps_the_last_keys() {
    let (listener, port) = bind().await;
    let both = jwks(&[jwk("a", KEY_A_N), jwk("b", KEY_B_N)]);
    let server = serve(
        listener,
        vec![(
            "/.well-known/keys",
            vec![
                (200, jwks(&[jwk("a", KEY_A_N)]).into_bytes()),
                (503, Vec::new()),
                (503, Vec::new()),
                (200, both.into_bytes()),
            ],
        )],
    );
    let mut config = config(port);
    config.refresh_interval = Duration::from_millis(50);
    let (keys, refresher) = spawn_key_refresher(config).unwrap();
    trusted(&keys, &url(port, "/")).await;
    timeout(Duration::from_secs(5), async {
        while !keys.verify_rs256("b", MESSAGE, &decode(KEY_B_SIGNATURE)) {
            assert!(keys.verify_rs256("a", MESSAGE, &decode(KEY_A_SIGNATURE)));
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    refresher.abort();
    server.abort();
}

#[tokio::test]
async fn an_early_refresh_request_is_served_once_the_gap_passes() {
    assert!(RefresherConfig::mojang("1.26.70").min_refresh_gap <= Duration::from_secs(30));

    let gap = Duration::from_millis(400);
    let (listener, port) = bind().await;
    let old = jwks(&[jwk("a", KEY_A_N)]).into_bytes();
    let rotated = jwks(&[jwk("a", KEY_A_N), jwk("b", KEY_B_N)]).into_bytes();
    let server = serve(
        listener,
        vec![("/.well-known/keys", vec![(200, old), (200, rotated)])],
    );
    let mut config = config(port);
    config.min_refresh_gap = gap;
    let (keys, refresher) = spawn_key_refresher(config).unwrap();
    trusted(&keys, &url(port, "/")).await;
    assert!(!keys.verify_rs256("b", MESSAGE, &decode(KEY_B_SIGNATURE)));
    sleep(gap * 3).await;
    assert!(keys.verify_rs256("b", MESSAGE, &decode(KEY_B_SIGNATURE)));
    refresher.abort();
    server.abort();
}

#[tokio::test]
async fn unknown_key_ids_cause_at_most_one_download_per_gap() {
    let gap = Duration::from_millis(300);
    let (listener, port) = bind().await;
    let old = jwks(&[jwk("a", KEY_A_N)]).into_bytes();
    let rotated = jwks(&[jwk("a", KEY_A_N), jwk("b", KEY_B_N)]).into_bytes();
    let responses = vec![
        (200, old.clone()),
        (200, old.clone()),
        (200, old),
        (200, rotated),
    ];
    let server = serve(listener, vec![("/.well-known/keys", responses)]);
    let mut config = config(port);
    config.min_refresh_gap = gap;
    let (keys, refresher) = spawn_key_refresher(config).unwrap();
    let started = Instant::now();
    timeout(Duration::from_secs(5), async {
        while !keys.verify_rs256("b", MESSAGE, &decode(KEY_B_SIGNATURE)) {
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    assert!(started.elapsed() >= gap * 3 - Duration::from_millis(50));
    refresher.abort();
    server.abort();
}
