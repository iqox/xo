use serde::Serialize;

use crate::discovery::{LAN_CONNECTION_TYPE, SERVER_DATA_VERSION};

pub const MAX_HEADER_BYTES: usize = 8 * 1024;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
pub const TLS_HANDSHAKE_RECORD: u8 = 0x16;

const HEADER_TERMINATOR: &[u8] = b"\r\n\r\n";
const NETHERNET_LAYER: u8 = 2;
const JOIN_PATH: &str = "/v1/join";
const JOIN_PREFIX: &str = "/v1/join/";

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ServerStatus {
    pub name: String,
    pub protocol: u32,
    pub version: String,
    pub level: String,
    pub players: u32,
    #[serde(rename = "maxPlayers")]
    pub max_players: u32,
    #[serde(rename = "gameType")]
    pub game_type: u8,
    #[serde(rename = "selfSignedAuth")]
    pub accepts_self_signed: bool,
    pub nonce: String,
}

#[derive(Serialize)]
struct StatusDocument<'a> {
    #[serde(rename = "dataVersion")]
    data_version: u8,
    #[serde(flatten)]
    status: &'a ServerStatus,
    editor: bool,
    hardcore: bool,
    #[serde(rename = "onlineAuth")]
    accepts_online: bool,
    #[serde(rename = "transportLayer")]
    transport_layer: u8,
    connection: i32,
}

impl ServerStatus {
    #[must_use]
    pub fn to_json(&self) -> Vec<u8> {
        let document = StatusDocument {
            data_version: SERVER_DATA_VERSION,
            status: self,
            editor: false,
            hardcore: false,
            accepts_online: true,
            transport_layer: NETHERNET_LAYER,
            connection: LAN_CONNECTION_TYPE,
        };
        serde_json::to_vec(&document).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SignalingRequest {
    Ping,
    Offer { network_id: u64, sdp: Vec<u8> },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Parsed {
    NeedMore,
    TlsHandshake,
    Request {
        request: SignalingRequest,
        consumed: usize,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpError {
    BadRequest,
    NotFound,
    MethodNotAllowed,
    LengthRequired,
    HeadersTooLarge,
    BodyTooLarge,
}

impl HttpError {
    #[must_use]
    pub const fn status(self) -> u16 {
        match self {
            Self::BadRequest => 400,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::LengthRequired => 411,
            Self::BodyTooLarge => 413,
            Self::HeadersTooLarge => 431,
        }
    }
}

pub fn parse_request(buf: &[u8]) -> Result<Parsed, HttpError> {
    if buf.first() == Some(&TLS_HANDSHAKE_RECORD) {
        return Ok(Parsed::TlsHandshake);
    }
    let Some(header_end) = buf
        .windows(HEADER_TERMINATOR.len())
        .position(|window| window == HEADER_TERMINATOR)
    else {
        return if buf.len() > MAX_HEADER_BYTES {
            Err(HttpError::HeadersTooLarge)
        } else {
            Ok(Parsed::NeedMore)
        };
    };
    if header_end > MAX_HEADER_BYTES {
        return Err(HttpError::HeadersTooLarge);
    }

    let head = std::str::from_utf8(&buf[..header_end]).map_err(|_| HttpError::BadRequest)?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or(HttpError::BadRequest)?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(HttpError::BadRequest);
    };
    if !version.starts_with("HTTP/1.") {
        return Err(HttpError::BadRequest);
    }

    let mut content_length: Option<usize> = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(HttpError::BadRequest)?;
        let name = name.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(HttpError::BadRequest);
        }
        if name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(HttpError::BadRequest);
            }
            content_length = Some(parse_decimal(value.trim())?);
        }
    }

    let body_start = header_end + HEADER_TERMINATOR.len();
    let path = target.split('?').next().unwrap_or(target);
    if path == JOIN_PATH {
        if method != "GET" {
            return Err(HttpError::MethodNotAllowed);
        }
        return Ok(Parsed::Request {
            request: SignalingRequest::Ping,
            consumed: body_start,
        });
    }
    let Some(network_id) = path.strip_prefix(JOIN_PREFIX) else {
        return Err(HttpError::NotFound);
    };
    if method != "POST" {
        return Err(HttpError::MethodNotAllowed);
    }
    let network_id = network_id
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| network_id.parse::<u64>().ok())
        .flatten()
        .ok_or(HttpError::BadRequest)?;
    let length = content_length.ok_or(HttpError::LengthRequired)?;
    if length > MAX_BODY_BYTES {
        return Err(HttpError::BodyTooLarge);
    }
    let consumed = body_start + length;
    if buf.len() < consumed {
        return Ok(Parsed::NeedMore);
    }
    Ok(Parsed::Request {
        request: SignalingRequest::Offer {
            network_id,
            sdp: buf[body_start..consumed].to_vec(),
        },
        consumed,
    })
}

#[must_use]
pub fn encode_response(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reason(status),
        body.len()
    );
    let mut out = Vec::with_capacity(head.len() + body.len());
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(body);
    out
}

const fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn parse_decimal(value: &str) -> Result<usize, HttpError> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(HttpError::BadRequest);
    }
    value.parse().map_err(|_| HttpError::BadRequest)
}
