use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use xo_binary::{Reader, Writer};

use crate::address::{read_address, write_address};
use crate::error::RakNetError;

pub const SYSTEM_ADDRESS_COUNT: usize = 20;

const ID_CONNECTED_PING: u8 = 0x00;
const ID_CONNECTED_PONG: u8 = 0x03;
const ID_CONNECTION_REQUEST: u8 = 0x09;
const ID_CONNECTION_REQUEST_ACCEPTED: u8 = 0x10;
const ID_NEW_INCOMING_CONNECTION: u8 = 0x13;
const ID_DISCONNECT_NOTIFICATION: u8 = 0x15;
const TRAILING_TIMESTAMPS_LEN: usize = 16;

#[must_use]
pub fn default_system_addresses() -> [SocketAddr; SYSTEM_ADDRESS_COUNT] {
    let unspecified = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
    [unspecified; SYSTEM_ADDRESS_COUNT]
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum ConnectedPacket {
    ConnectedPing {
        ping_time: i64,
    },
    ConnectedPong {
        ping_time: i64,
        pong_time: i64,
    },
    ConnectionRequest {
        client_guid: i64,
        request_time: i64,
        secure: bool,
    },
    ConnectionRequestAccepted {
        client_address: SocketAddr,
        system_index: u16,
        system_addresses: [SocketAddr; SYSTEM_ADDRESS_COUNT],
        ping_time: i64,
        pong_time: i64,
    },
    NewIncomingConnection {
        server_address: SocketAddr,
        system_addresses: [SocketAddr; SYSTEM_ADDRESS_COUNT],
        ping_time: i64,
        pong_time: i64,
    },
    DisconnectNotification,
}

pub fn decode_connected(payload: &[u8]) -> Result<ConnectedPacket, RakNetError> {
    let mut reader = Reader::new(payload);
    match reader.read_u8()? {
        ID_CONNECTED_PING => Ok(ConnectedPacket::ConnectedPing {
            ping_time: reader.read_i64_be()?,
        }),
        ID_CONNECTED_PONG => Ok(ConnectedPacket::ConnectedPong {
            ping_time: reader.read_i64_be()?,
            pong_time: reader.read_i64_be()?,
        }),
        ID_CONNECTION_REQUEST => Ok(ConnectedPacket::ConnectionRequest {
            client_guid: reader.read_i64_be()?,
            request_time: reader.read_i64_be()?,
            secure: reader.read_bool()?,
        }),
        ID_CONNECTION_REQUEST_ACCEPTED => {
            let client_address = read_address(&mut reader)?;
            let system_index = reader.read_u16_be()?;
            let system_addresses = read_system_addresses(&mut reader)?;
            let ping_time = reader.read_i64_be()?;
            let pong_time = reader.read_i64_be()?;
            Ok(ConnectedPacket::ConnectionRequestAccepted {
                client_address,
                system_index,
                system_addresses,
                ping_time,
                pong_time,
            })
        }
        ID_NEW_INCOMING_CONNECTION => {
            let server_address = read_address(&mut reader)?;
            let system_addresses = read_system_addresses(&mut reader)?;
            let ping_time = reader.read_i64_be()?;
            let pong_time = reader.read_i64_be()?;
            Ok(ConnectedPacket::NewIncomingConnection {
                server_address,
                system_addresses,
                ping_time,
                pong_time,
            })
        }
        ID_DISCONNECT_NOTIFICATION => Ok(ConnectedPacket::DisconnectNotification),
        other => Err(RakNetError::UnknownConnectedPacket(other)),
    }
}

pub fn encode_connected(packet: &ConnectedPacket, writer: &mut Writer<'_>) {
    match packet {
        ConnectedPacket::ConnectedPing { ping_time } => {
            writer.write_u8(ID_CONNECTED_PING);
            writer.write_i64_be(*ping_time);
        }
        ConnectedPacket::ConnectedPong {
            ping_time,
            pong_time,
        } => {
            writer.write_u8(ID_CONNECTED_PONG);
            writer.write_i64_be(*ping_time);
            writer.write_i64_be(*pong_time);
        }
        ConnectedPacket::ConnectionRequest {
            client_guid,
            request_time,
            secure,
        } => {
            writer.write_u8(ID_CONNECTION_REQUEST);
            writer.write_i64_be(*client_guid);
            writer.write_i64_be(*request_time);
            writer.write_bool(*secure);
        }
        ConnectedPacket::ConnectionRequestAccepted {
            client_address,
            system_index,
            system_addresses,
            ping_time,
            pong_time,
        } => {
            writer.write_u8(ID_CONNECTION_REQUEST_ACCEPTED);
            write_address(writer, *client_address);
            writer.write_u16_be(*system_index);
            for &addr in system_addresses {
                write_address(writer, addr);
            }
            writer.write_i64_be(*ping_time);
            writer.write_i64_be(*pong_time);
        }
        ConnectedPacket::NewIncomingConnection {
            server_address,
            system_addresses,
            ping_time,
            pong_time,
        } => {
            writer.write_u8(ID_NEW_INCOMING_CONNECTION);
            write_address(writer, *server_address);
            for &addr in system_addresses {
                write_address(writer, addr);
            }
            writer.write_i64_be(*ping_time);
            writer.write_i64_be(*pong_time);
        }
        ConnectedPacket::DisconnectNotification => {
            writer.write_u8(ID_DISCONNECT_NOTIFICATION);
        }
    }
}

fn read_system_addresses(
    reader: &mut Reader<'_>,
) -> Result<[SocketAddr; SYSTEM_ADDRESS_COUNT], RakNetError> {
    let mut addresses = default_system_addresses();
    for slot in &mut addresses {
        if reader.remaining() == TRAILING_TIMESTAMPS_LEN {
            break;
        }
        *slot = read_address(reader)?;
    }
    Ok(addresses)
}
