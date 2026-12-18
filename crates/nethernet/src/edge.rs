use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

use crate::http::{Parsed, ServerStatus, SignalingRequest, encode_response, parse_request};

pub const MAX_SIGNALING_CONNECTIONS: usize = 256;
pub const MAX_SIGNALING_CONNECTIONS_PER_IP: usize = 8;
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
    let mut per_ip: HashMap<IpAddr, usize> = HashMap::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else {
                    sleep(ACCEPT_RETRY_DELAY).await;
                    continue;
                };
                let ip = peer.ip();
                let held = per_ip.get(&ip).copied().unwrap_or(0);
                if connections.len() < MAX_SIGNALING_CONNECTIONS
                    && held < MAX_SIGNALING_CONNECTIONS_PER_IP
                {
                    per_ip.insert(ip, held + 1);
                    connections.spawn(answer(stream, ip, status.clone()));
                }
            }
            Some(finished) = connections.join_next(), if !connections.is_empty() => {
                if let Ok(ip) = finished {
                    release(&mut per_ip, ip);
                }
            }
        }
    }
}

fn release(per_ip: &mut HashMap<IpAddr, usize>, ip: IpAddr) {
    if let Some(held) = per_ip.get_mut(&ip) {
        *held = held.saturating_sub(1);
        if *held == 0 {
            per_ip.remove(&ip);
        }
    }
}

async fn answer(
    mut stream: TcpStream,
    ip: IpAddr,
    status: watch::Receiver<ServerStatus>,
) -> IpAddr {
    let _ = timeout(SIGNALING_TIMEOUT, exchange(&mut stream, &status)).await;
    ip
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
