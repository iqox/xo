use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

use crate::http::{Parsed, ServerStatus, SignalingRequest, encode_response, parse_request};

pub const MAX_SIGNALING_CONNECTIONS: usize = 256;
pub const SIGNALING_TIMEOUT: Duration = Duration::from_secs(10);

const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(50);
const READ_CHUNK_BYTES: usize = 4096;
const CONTENT_JSON: &str = "application/json";
const CONTENT_TEXT: &str = "text/plain";

pub async fn bind(addr: SocketAddr) -> io::Result<TcpListener> {
    TcpListener::bind(addr).await
}

pub async fn serve(listener: TcpListener, status: watch::Receiver<ServerStatus>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    sleep(ACCEPT_RETRY_DELAY).await;
                    continue;
                };
                if connections.len() < MAX_SIGNALING_CONNECTIONS {
                    connections.spawn(answer(stream, status.clone()));
                }
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

async fn answer(mut stream: TcpStream, status: watch::Receiver<ServerStatus>) {
    let _ = timeout(SIGNALING_TIMEOUT, exchange(&mut stream, &status)).await;
}

async fn exchange(stream: &mut TcpStream, status: &watch::Receiver<ServerStatus>) {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; READ_CHUNK_BYTES];
    loop {
        let response = match parse_request(&buf) {
            Ok(Parsed::NeedMore) => match stream.read(&mut chunk).await {
                Ok(read) if read > 0 => {
                    buf.extend_from_slice(&chunk[..read]);
                    continue;
                }
                _ => return,
            },
            Ok(Parsed::TlsHandshake) => return,
            Ok(Parsed::Request {
                request: SignalingRequest::Ping,
                ..
            }) => {
                let body = status.borrow().to_json();
                encode_response(200, CONTENT_JSON, &body)
            }
            Ok(Parsed::Request {
                request: SignalingRequest::Offer { .. },
                ..
            }) => encode_response(
                501,
                CONTENT_TEXT,
                b"nethernet negotiation is not implemented",
            ),
            Err(err) => encode_response(err.status(), CONTENT_TEXT, b""),
        };
        let _ = stream.write_all(&response).await;
        let _ = stream.shutdown().await;
        return;
    }
}
