use std::net::SocketAddr;

use xo_binary::{DecodeError, Reader, Writer};

use crate::address::{read_address, write_address};
use crate::error::RakNetError;

pub const RAKNET_PROTOCOL_VERSION: u8 = 11;
pub const RAKNET_MAGIC: [u8; 16] = [
    0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78,
];
pub const MIN_MTU: u16 = 400;
pub const MAX_MTU: u16 = 1492;
pub const UDP_HEADER_OVERHEAD: u16 = 28;
pub const MAX_PONG_DATA_LEN: usize = 1024;

const ID_UNCONNECTED_PING: u8 = 0x01;
const ID_UNCONNECTED_PING_OPEN: u8 = 0x02;
const ID_OPEN_CONNECTION_REQUEST_1: u8 = 0x05;
const ID_OPEN_CONNECTION_REPLY_1: u8 = 0x06;
const ID_OPEN_CONNECTION_REQUEST_2: u8 = 0x07;
const ID_OPEN_CONNECTION_REPLY_2: u8 = 0x08;
const ID_ALREADY_CONNECTED: u8 = 0x12;
const ID_NO_FREE_INCOMING_CONNECTIONS: u8 = 0x14;
const ID_INCOMPATIBLE_PROTOCOL_VERSION: u8 = 0x19;
const ID_UNCONNECTED_PONG: u8 = 0x1c;
const OPEN_REQUEST_1_HEADER_LEN: usize = 18;
const ZERO_PADDING: [u8; 64] = [0; 64];

#[must_use]
#[inline]
pub const fn clamp_mtu(mtu: u16) -> u16 {
    if mtu < MIN_MTU {
        MIN_MTU
    } else if mtu > MAX_MTU {
        MAX_MTU
    } else {
        mtu
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ServerAdvertisement {
    pub motd: String,
    pub protocol: u32,
    pub version: String,
    pub online_players: u32,
    pub max_players: u32,
    pub server_guid: i64,
    pub sub_motd: String,
    pub gamemode: String,
    pub port_v4: u16,
    pub port_v6: u16,
}

impl ServerAdvertisement {
    #[must_use]
    pub fn format(&self) -> String {
        let motd = sanitize_field(&self.motd);
        let version = sanitize_field(&self.version);
        let sub_motd = sanitize_field(&self.sub_motd);
        let gamemode = sanitize_field(&self.gamemode);
        format!(
            "MCPE;{motd};{};{version};{};{};{};{sub_motd};{gamemode};1;{};{};0;0;",
            self.protocol,
            self.online_players,
            self.max_players,
            self.server_guid,
            self.port_v4,
            self.port_v6,
        )
    }
}

fn sanitize_field(value: &str) -> String {
    value.replace(';', " ")
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum OfflinePacket {
    UnconnectedPing {
        ping_time: i64,
        client_guid: i64,
    },
    UnconnectedPong {
        ping_time: i64,
        server_guid: i64,
        data: String,
    },
    OpenConnectionRequest1 {
        protocol_version: u8,
        mtu: u16,
    },
    OpenConnectionReply1 {
        server_guid: i64,
        cookie: Option<u32>,
        mtu: u16,
    },
    OpenConnectionRequest2 {
        cookie: Option<u32>,
        client_supports_security: bool,
        server_address: SocketAddr,
        mtu: u16,
        client_guid: i64,
    },
    OpenConnectionReply2 {
        server_guid: i64,
        client_address: SocketAddr,
        mtu: u16,
        encryption_enabled: bool,
    },
    AlreadyConnected {
        server_guid: i64,
    },
    NoFreeIncomingConnections {
        server_guid: i64,
    },
    IncompatibleProtocolVersion {
        server_protocol: u8,
        server_guid: i64,
    },
}

pub fn decode_offline(datagram: &[u8], expect_cookie: bool) -> Result<OfflinePacket, RakNetError> {
    let mut reader = Reader::new(datagram);
    let packet_id = reader.read_u8()?;
    match packet_id {
        ID_UNCONNECTED_PING | ID_UNCONNECTED_PING_OPEN => {
            let ping_time = reader.read_i64_be()?;
            read_magic(&mut reader)?;
            let client_guid = reader.read_i64_be()?;
            Ok(OfflinePacket::UnconnectedPing {
                ping_time,
                client_guid,
            })
        }
        ID_UNCONNECTED_PONG => {
            let ping_time = reader.read_i64_be()?;
            let server_guid = reader.read_i64_be()?;
            read_magic(&mut reader)?;
            let data = if reader.remaining() >= 2 {
                let len = usize::from(reader.read_u16_be()?);
                if len > MAX_PONG_DATA_LEN {
                    return Err(RakNetError::PongDataTooLong {
                        max: MAX_PONG_DATA_LEN,
                        got: len,
                    });
                }
                let raw = reader.read_slice(len)?;
                std::str::from_utf8(raw)
                    .map_err(|_| DecodeError::InvalidUtf8)?
                    .to_owned()
            } else {
                String::new()
            };
            Ok(OfflinePacket::UnconnectedPong {
                ping_time,
                server_guid,
                data,
            })
        }
        ID_OPEN_CONNECTION_REQUEST_1 => {
            read_magic(&mut reader)?;
            let protocol_version = reader.read_u8()?;
            let raw_mtu = u16::try_from(datagram.len())
                .unwrap_or(u16::MAX)
                .saturating_add(UDP_HEADER_OVERHEAD);
            Ok(OfflinePacket::OpenConnectionRequest1 {
                protocol_version,
                mtu: clamp_mtu(raw_mtu),
            })
        }
        ID_OPEN_CONNECTION_REPLY_1 => {
            read_magic(&mut reader)?;
            let server_guid = reader.read_i64_be()?;
            let has_security = reader.read_bool()?;
            let cookie = if has_security {
                Some(reader.read_u32_be()?)
            } else {
                None
            };
            let mtu = reader.read_u16_be()?;
            Ok(OfflinePacket::OpenConnectionReply1 {
                server_guid,
                cookie,
                mtu,
            })
        }
        ID_OPEN_CONNECTION_REQUEST_2 => {
            read_magic(&mut reader)?;
            let (cookie, client_supports_security) = if expect_cookie {
                (Some(reader.read_u32_be()?), reader.read_bool()?)
            } else {
                (None, false)
            };
            let server_address = read_address(&mut reader)?;
            let mtu = reader.read_u16_be()?;
            let client_guid = reader.read_i64_be()?;
            Ok(OfflinePacket::OpenConnectionRequest2 {
                cookie,
                client_supports_security,
                server_address,
                mtu,
                client_guid,
            })
        }
        ID_OPEN_CONNECTION_REPLY_2 => {
            read_magic(&mut reader)?;
            let server_guid = reader.read_i64_be()?;
            let client_address = read_address(&mut reader)?;
            let mtu = reader.read_u16_be()?;
            let encryption_enabled = reader.read_bool()?;
            Ok(OfflinePacket::OpenConnectionReply2 {
                server_guid,
                client_address,
                mtu,
                encryption_enabled,
            })
        }
        ID_ALREADY_CONNECTED => {
            read_magic(&mut reader)?;
            let server_guid = reader.read_i64_be()?;
            Ok(OfflinePacket::AlreadyConnected { server_guid })
        }
        ID_NO_FREE_INCOMING_CONNECTIONS => {
            read_magic(&mut reader)?;
            let server_guid = reader.read_i64_be()?;
            Ok(OfflinePacket::NoFreeIncomingConnections { server_guid })
        }
        ID_INCOMPATIBLE_PROTOCOL_VERSION => {
            let server_protocol = reader.read_u8()?;
            read_magic(&mut reader)?;
            let server_guid = reader.read_i64_be()?;
            Ok(OfflinePacket::IncompatibleProtocolVersion {
                server_protocol,
                server_guid,
            })
        }
        other => Err(RakNetError::UnknownPacket(other)),
    }
}

pub fn encode_offline(packet: &OfflinePacket, writer: &mut Writer<'_>) -> Result<(), RakNetError> {
    match packet {
        OfflinePacket::UnconnectedPing {
            ping_time,
            client_guid,
        } => {
            writer.write_u8(ID_UNCONNECTED_PING);
            writer.write_i64_be(*ping_time);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_i64_be(*client_guid);
        }
        OfflinePacket::UnconnectedPong {
            ping_time,
            server_guid,
            data,
        } => {
            if data.len() > MAX_PONG_DATA_LEN {
                return Err(RakNetError::PongDataTooLong {
                    max: MAX_PONG_DATA_LEN,
                    got: data.len(),
                });
            }
            let len = u16::try_from(data.len()).map_err(|_| RakNetError::PongDataTooLong {
                max: MAX_PONG_DATA_LEN,
                got: data.len(),
            })?;
            writer.write_u8(ID_UNCONNECTED_PONG);
            writer.write_i64_be(*ping_time);
            writer.write_i64_be(*server_guid);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_u16_be(len);
            writer.write_slice(data.as_bytes());
        }
        OfflinePacket::OpenConnectionRequest1 {
            protocol_version,
            mtu,
        } => {
            if !(MIN_MTU..=MAX_MTU).contains(mtu) {
                return Err(RakNetError::MtuOutOfRange {
                    min: MIN_MTU,
                    max: MAX_MTU,
                    got: *mtu,
                });
            }
            writer.write_u8(ID_OPEN_CONNECTION_REQUEST_1);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_u8(*protocol_version);
            let mut padding =
                usize::from(*mtu - UDP_HEADER_OVERHEAD).saturating_sub(OPEN_REQUEST_1_HEADER_LEN);
            while padding > 0 {
                let chunk = padding.min(ZERO_PADDING.len());
                writer.write_slice(&ZERO_PADDING[..chunk]);
                padding -= chunk;
            }
        }
        OfflinePacket::OpenConnectionReply1 {
            server_guid,
            cookie,
            mtu,
        } => {
            writer.write_u8(ID_OPEN_CONNECTION_REPLY_1);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_i64_be(*server_guid);
            match cookie {
                Some(c) => {
                    writer.write_bool(true);
                    writer.write_u32_be(*c);
                }
                None => writer.write_bool(false),
            }
            writer.write_u16_be(*mtu);
        }
        OfflinePacket::OpenConnectionRequest2 {
            cookie,
            client_supports_security,
            server_address,
            mtu,
            client_guid,
        } => {
            writer.write_u8(ID_OPEN_CONNECTION_REQUEST_2);
            writer.write_slice(&RAKNET_MAGIC);
            if let Some(cookie) = cookie {
                writer.write_u32_be(*cookie);
                writer.write_bool(*client_supports_security);
            }
            write_address(writer, *server_address);
            writer.write_u16_be(*mtu);
            writer.write_i64_be(*client_guid);
        }
        OfflinePacket::OpenConnectionReply2 {
            server_guid,
            client_address,
            mtu,
            encryption_enabled,
        } => {
            writer.write_u8(ID_OPEN_CONNECTION_REPLY_2);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_i64_be(*server_guid);
            write_address(writer, *client_address);
            writer.write_u16_be(*mtu);
            writer.write_bool(*encryption_enabled);
        }
        OfflinePacket::AlreadyConnected { server_guid } => {
            writer.write_u8(ID_ALREADY_CONNECTED);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_i64_be(*server_guid);
        }
        OfflinePacket::NoFreeIncomingConnections { server_guid } => {
            writer.write_u8(ID_NO_FREE_INCOMING_CONNECTIONS);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_i64_be(*server_guid);
        }
        OfflinePacket::IncompatibleProtocolVersion {
            server_protocol,
            server_guid,
        } => {
            writer.write_u8(ID_INCOMPATIBLE_PROTOCOL_VERSION);
            writer.write_u8(*server_protocol);
            writer.write_slice(&RAKNET_MAGIC);
            writer.write_i64_be(*server_guid);
        }
    }
    Ok(())
}

fn read_magic(reader: &mut Reader<'_>) -> Result<(), RakNetError> {
    let bytes = reader.read_array::<16>()?;
    if bytes != RAKNET_MAGIC {
        return Err(RakNetError::InvalidMagic);
    }
    Ok(())
}
