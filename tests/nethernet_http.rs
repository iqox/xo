use std::time::Duration;

use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use xo_nethernet::{
    HttpError, MAX_BODY_BYTES, MAX_HEADER_BYTES, NetherNetConnection, Parsed, ServerIdentity,
    ServerStatus, Signaling, SignalingRequest, TLS_HANDSHAKE_RECORD, bind, encode_response,
    parse_request, serve,
};
use xo_protocol::{LoginVerifier, OidcTokenVerifier};

const MAX_CONNECTIONS_PER_IP: usize = 3;

struct FakeOidc;

impl OidcTokenVerifier for FakeOidc {
    fn trusts_issuer(&self, issuer: &str) -> bool {
        issuer == "test-issuer"
    }

    fn verify_rs256(&self, _key_id: &str, _signing_input: &[u8], _signature: &[u8]) -> bool {
        false
    }
}

fn signaling(
    status: watch::Receiver<ServerStatus>,
) -> (Signaling<FakeOidc>, mpsc::Receiver<NetherNetConnection>) {
    let mut scalar = [0_u8; 48];
    scalar[47] = 3;
    let (accept, accepted) = mpsc::channel(4);
    let signaling = Signaling {
        status,
        verifier: Arc::new(LoginVerifier::new(FakeOidc).unwrap()),
        identity: Arc::new(ServerIdentity::new(&scalar, "self").unwrap()),
        require_identity: true,
        max_connections_per_ip: MAX_CONNECTIONS_PER_IP,
        listen_address: None,
        public_address: None,
        peer_ports: None,
        accept,
    };
    (signaling, accepted)
}

fn status(players: u32) -> ServerStatus {
    ServerStatus {
        name: "xo".to_owned(),
        protocol: 2259,
        version: "1.26.70".to_owned(),
        level: "world".to_owned(),
        players,
        max_players: 20,
        game_type: 0,
        accepts_self_signed: false,
        nonce: "deadbeef".to_owned(),
    }
}

fn offer(network_id: &str, body: &[u8]) -> Vec<u8> {
    let mut request = format!(
        "POST /v1/join/{network_id} HTTP/1.1\r\nHost: xo\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(body);
    request
}

#[test]
fn parses_ping_and_offer_requests() {
    let ping = b"GET /v1/join?x=1 HTTP/1.1\r\nHost: xo\r\n\r\n";
    assert_eq!(
        parse_request(ping),
        Ok(Parsed::Request {
            request: SignalingRequest::Ping,
            consumed: ping.len()
        })
    );

    let request = offer("9876543210123456789", b"v=0");
    assert_eq!(
        parse_request(&request),
        Ok(Parsed::Request {
            request: SignalingRequest::Offer {
                network_id: 9_876_543_210_123_456_789,
                sdp: b"v=0".to_vec()
            },
            consumed: request.len()
        })
    );
}

#[test]
fn waits_for_the_full_request_and_detects_tls() {
    assert_eq!(parse_request(b""), Ok(Parsed::NeedMore));
    assert_eq!(parse_request(b"GET /v1/join HTT"), Ok(Parsed::NeedMore));
    let request = offer("1", b"abcdef");
    assert_eq!(
        parse_request(&request[..request.len() - 1]),
        Ok(Parsed::NeedMore)
    );
    assert_eq!(
        parse_request(&[TLS_HANDSHAKE_RECORD, 3, 1, 0, 5]),
        Ok(Parsed::TlsHandshake)
    );
}

#[test]
fn rejects_malformed_and_oversized_requests() {
    let cases: [(&[u8], HttpError); 9] = [
        (b"GET /v1/other HTTP/1.1\r\n\r\n", HttpError::NotFound),
        (
            b"POST /v1/join HTTP/1.1\r\n\r\n",
            HttpError::MethodNotAllowed,
        ),
        (
            b"GET /v1/join/1 HTTP/1.1\r\n\r\n",
            HttpError::MethodNotAllowed,
        ),
        (b"GET /v1/join\r\n\r\n", HttpError::BadRequest),
        (b"GET /v1/join HTTP/2.0\r\n\r\n", HttpError::BadRequest),
        (
            b"POST /v1/join/abc HTTP/1.1\r\nContent-Length: 0\r\n\r\n",
            HttpError::BadRequest,
        ),
        (
            b"POST /v1/join/18446744073709551616 HTTP/1.1\r\nContent-Length: 0\r\n\r\n",
            HttpError::BadRequest,
        ),
        (
            b"POST /v1/join/1 HTTP/1.1\r\n\r\n",
            HttpError::LengthRequired,
        ),
        (
            b"POST /v1/join/1 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            HttpError::BadRequest,
        ),
    ];
    for (request, expected) in cases {
        assert_eq!(parse_request(request), Err(expected));
    }

    let double = b"POST /v1/join/1 HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\nx";
    assert_eq!(parse_request(double), Err(HttpError::BadRequest));

    let huge = format!(
        "POST /v1/join/1 HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        MAX_BODY_BYTES + 1
    );
    assert_eq!(parse_request(huge.as_bytes()), Err(HttpError::BodyTooLarge));

    let long_header = vec![b'a'; MAX_HEADER_BYTES + 1];
    assert_eq!(parse_request(&long_header), Err(HttpError::HeadersTooLarge));

    assert_eq!(HttpError::NotFound.status(), 404);
    assert_eq!(HttpError::BodyTooLarge.status(), 413);
}

#[test]
fn status_serializes_with_client_field_names_and_responses_are_framed() {
    let json = String::from_utf8(status(3).to_json()).unwrap();
    assert_eq!(
        json,
        r#"{"dataVersion":7,"name":"xo","protocol":2259,"version":"1.26.70","level":"world","players":3,"maxPlayers":20,"gameType":0,"selfSignedAuth":false,"nonce":"deadbeef","editor":false,"hardcore":false,"onlineAuth":true,"transportLayer":2,"connection":4}"#
    );

    let response = String::from_utf8(encode_response(404, "text/plain", b"no")).unwrap();
    assert_eq!(
        response,
        "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"
    );
}

async fn exchange(addr: std::net::SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request).await.unwrap();
    let mut response = Vec::new();
    timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    String::from_utf8(response).unwrap()
}

#[tokio::test]
async fn listener_answers_status_offers_and_garbage() {
    let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (publisher, receiver) = watch::channel(status(0));
    let (signaling, _accepted) = signaling(receiver);
    let server = tokio::spawn(serve(listener, signaling));

    let reply = exchange(addr, b"GET /v1/join HTTP/1.1\r\nHost: xo\r\n\r\n").await;
    assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(reply.ends_with(r#""players":0,"maxPlayers":20,"gameType":0,"selfSignedAuth":false,"nonce":"deadbeef","editor":false,"hardcore":false,"onlineAuth":true,"transportLayer":2,"connection":4}"#));

    publisher.send_replace(status(7));
    let reply = exchange(addr, b"GET /v1/join HTTP/1.1\r\nHost: xo\r\n\r\n").await;
    assert!(reply.contains(r#""players":7"#));

    let reply = exchange(addr, &offer("42", b"v=0")).await;
    assert!(reply.starts_with("HTTP/1.1 403 Forbidden\r\n"));

    let reply = exchange(addr, &offer("42", &[0xff, 0xfe])).await;
    assert!(reply.starts_with("HTTP/1.1 400 Bad Request\r\n"));

    let reply = exchange(addr, b"nonsense\r\n\r\n").await;
    assert!(reply.starts_with("HTTP/1.1 400 Bad Request\r\n"));

    let reply = exchange(addr, &[TLS_HANDSHAKE_RECORD, 3, 1, 0, 5, 1]).await;
    assert!(reply.is_empty());

    server.abort();
}

#[tokio::test]
async fn listener_limits_connections_per_address() {
    let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_sender, receiver) = watch::channel(status(0));
    let (signaling, _accepted) = signaling(receiver);
    let server = tokio::spawn(serve(listener, signaling));

    let mut held = Vec::new();
    for _ in 0..MAX_CONNECTIONS_PER_IP {
        held.push(TcpStream::connect(addr).await.unwrap());
    }
    let mut refused = TcpStream::connect(addr).await.unwrap();
    let mut byte = [0_u8; 1];
    let closed = timeout(Duration::from_secs(5), refused.read(&mut byte))
        .await
        .unwrap();
    assert!(matches!(closed, Ok(0) | Err(_)));

    let still_open = timeout(Duration::from_millis(200), held[0].read(&mut byte)).await;
    assert!(still_open.is_err());

    server.abort();
}
