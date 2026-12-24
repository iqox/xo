use std::fmt::{Display, Formatter, Result as FormatResult};

use bytes::{Bytes, BytesMut};
use xo_binary::{EncodeError, Reader, Writer};

use crate::compression::CompressionAlgorithm;
use crate::error::ProtocolError;
use crate::header::PacketHeader;

pub const PROTOCOL_VERSION: i32 = 2259;
pub const GAME_VERSION: &str = "1.26.70";

pub const ID_LOGIN: u16 = 1;
pub const ID_PLAY_STATUS: u16 = 2;
pub const ID_SERVER_TO_CLIENT_HANDSHAKE: u16 = 3;
pub const ID_CLIENT_TO_SERVER_HANDSHAKE: u16 = 4;
pub const ID_DISCONNECT: u16 = 5;
pub const ID_NETWORK_SETTINGS: u16 = 143;
pub const ID_REQUEST_NETWORK_SETTINGS: u16 = 193;

pub const MAX_LOGIN_REQUEST_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_HANDSHAKE_JWT_BYTES: usize = 16 * 1024;
pub const MAX_DISCONNECT_MESSAGE_BYTES: usize = 4 * 1024;

pub const DISCONNECT_SKIN_ISSUE: i32 = 9;
pub const DISCONNECT_SERVER_FULL: i32 = 25;
pub const DISCONNECT_TIMEOUT: i32 = 32;
pub const DISCONNECT_LOGGED_IN_ELSEWHERE: i32 = 43;
pub const DISCONNECT_SHUTDOWN: i32 = 68;
pub const DISCONNECT_BAD_PACKET: i32 = 90;
pub const DISCONNECT_KICKED: i32 = 55;
pub const DISCONNECT_NOT_ALLOWED: i32 = 45;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SctpRecoveryProfile {
    #[default]
    Default,
    Fast,
    Balanced,
}

impl SctpRecoveryProfile {
    #[must_use]
    pub const fn to_wire(self) -> u8 {
        match self {
            Self::Default => 0,
            Self::Fast => 1,
            Self::Balanced => 2,
        }
    }

    pub const fn from_wire(raw: u8) -> Result<Self, ProtocolError> {
        match raw {
            0 => Ok(Self::Default),
            1 => Ok(Self::Fast),
            2 => Ok(Self::Balanced),
            _ => Err(ProtocolError::UnknownSctpRecoveryProfile(raw)),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlayStatusKind {
    LoginSuccess,
    LoginFailedClient,
    LoginFailedServer,
    PlayerSpawn,
    LoginFailedInvalidTenant,
    LoginFailedVanillaEdu,
    LoginFailedEduVanilla,
    LoginFailedServerFull,
    LoginFailedEditorVanilla,
    LoginFailedVanillaEditor,
}

impl PlayStatusKind {
    #[must_use]
    pub const fn to_wire(self) -> i32 {
        match self {
            Self::LoginSuccess => 0,
            Self::LoginFailedClient => 1,
            Self::LoginFailedServer => 2,
            Self::PlayerSpawn => 3,
            Self::LoginFailedInvalidTenant => 4,
            Self::LoginFailedVanillaEdu => 5,
            Self::LoginFailedEduVanilla => 6,
            Self::LoginFailedServerFull => 7,
            Self::LoginFailedEditorVanilla => 8,
            Self::LoginFailedVanillaEditor => 9,
        }
    }

    pub const fn from_wire(raw: i32) -> Result<Self, ProtocolError> {
        match raw {
            0 => Ok(Self::LoginSuccess),
            1 => Ok(Self::LoginFailedClient),
            2 => Ok(Self::LoginFailedServer),
            3 => Ok(Self::PlayerSpawn),
            4 => Ok(Self::LoginFailedInvalidTenant),
            5 => Ok(Self::LoginFailedVanillaEdu),
            6 => Ok(Self::LoginFailedEduVanilla),
            7 => Ok(Self::LoginFailedServerFull),
            8 => Ok(Self::LoginFailedEditorVanilla),
            9 => Ok(Self::LoginFailedVanillaEditor),
            _ => Err(ProtocolError::UnknownPlayStatus(raw)),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestNetworkSettings {
    pub client_protocol: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetworkSettings {
    pub compression_threshold: u16,
    pub compression_algorithm: CompressionAlgorithm,
    pub client_throttle: bool,
    pub client_throttle_threshold: u8,
    pub client_throttle_scalar: f32,
    pub sctp_recovery_profile: SctpRecoveryProfile,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Login {
    pub client_protocol: i32,
    pub connection_request: Bytes,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerToClientHandshake {
    pub jwt: Bytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlayStatus {
    pub status: PlayStatusKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Disconnect {
    pub reason: i32,
    pub hide_disconnection_screen: bool,
    pub message: String,
    pub filtered_message: String,
}

impl Disconnect {
    #[must_use]
    pub fn new(reason: i32, message: &str) -> Self {
        Self {
            reason,
            hide_disconnection_screen: false,
            message: message.to_owned(),
            filtered_message: message.to_owned(),
        }
    }
}

impl Display for Disconnect {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FormatResult {
        write!(formatter, "{} {:?}", self.reason, self.message)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HandshakePacket {
    RequestNetworkSettings(RequestNetworkSettings),
    NetworkSettings(NetworkSettings),
    Login(Login),
    ServerToClientHandshake(ServerToClientHandshake),
    ClientToServerHandshake,
    PlayStatus(PlayStatus),
    Disconnect(Disconnect),
}

impl HandshakePacket {
    #[must_use]
    pub const fn packet_id(&self) -> u16 {
        match self {
            Self::RequestNetworkSettings(_) => ID_REQUEST_NETWORK_SETTINGS,
            Self::NetworkSettings(_) => ID_NETWORK_SETTINGS,
            Self::Login(_) => ID_LOGIN,
            Self::ServerToClientHandshake(_) => ID_SERVER_TO_CLIENT_HANDSHAKE,
            Self::ClientToServerHandshake => ID_CLIENT_TO_SERVER_HANDSHAKE,
            Self::PlayStatus(_) => ID_PLAY_STATUS,
            Self::Disconnect(_) => ID_DISCONNECT,
        }
    }

    pub fn encode(&self, out: &mut BytesMut) -> Result<(), ProtocolError> {
        self.encode_for_subclients(0, 0, out)
    }

    pub fn encode_for_subclients(
        &self,
        sender_subclient: u8,
        target_subclient: u8,
        out: &mut BytesMut,
    ) -> Result<(), ProtocolError> {
        match self {
            Self::Login(packet) => {
                check_encode_len(packet.connection_request.len(), MAX_LOGIN_REQUEST_BYTES)?;
            }
            Self::ServerToClientHandshake(packet) => {
                check_encode_len(packet.jwt.len(), MAX_HANDSHAKE_JWT_BYTES)?;
            }
            Self::Disconnect(packet) if !packet.hide_disconnection_screen => {
                check_encode_len(packet.message.len(), MAX_DISCONNECT_MESSAGE_BYTES)?;
                check_encode_len(packet.filtered_message.len(), MAX_DISCONNECT_MESSAGE_BYTES)?;
            }
            _ => {}
        }

        let start_len = out.len();
        let mut writer = Writer::new(out);
        let header = PacketHeader {
            packet_id: self.packet_id(),
            sender_subclient,
            target_subclient,
        };
        if let Err(err) = header.encode(&mut writer) {
            out.truncate(start_len);
            return Err(err);
        }

        let result: Result<(), ProtocolError> = match self {
            Self::RequestNetworkSettings(packet) => {
                writer.write_u32_be(packet.client_protocol as u32);
                Ok(())
            }
            Self::NetworkSettings(packet) => {
                writer.write_u16_le(packet.compression_threshold);
                writer.write_u16_le(packet.compression_algorithm.network_settings_id());
                writer.write_bool(packet.client_throttle);
                writer.write_u8(packet.client_throttle_threshold);
                writer.write_f32_le(packet.client_throttle_scalar);
                writer.write_u8(packet.sctp_recovery_profile.to_wire());
                Ok(())
            }
            Self::Login(packet) => {
                writer.write_u32_be(packet.client_protocol as u32);
                writer
                    .write_byte_array(&packet.connection_request)
                    .map_err(Into::into)
            }
            Self::ServerToClientHandshake(packet) => {
                writer.write_byte_array(&packet.jwt).map_err(Into::into)
            }
            Self::ClientToServerHandshake => Ok(()),
            Self::PlayStatus(packet) => {
                writer.write_u32_be(packet.status.to_wire() as u32);
                Ok(())
            }
            Self::Disconnect(packet) => {
                writer.write_var_i32(packet.reason);
                writer.write_var_u32(u32::from(packet.hide_disconnection_screen));
                if packet.hide_disconnection_screen {
                    Ok(())
                } else {
                    writer
                        .write_str(&packet.message)
                        .and_then(|()| writer.write_str(&packet.filtered_message))
                        .map_err(Into::into)
                }
            }
        };

        if result.is_err() {
            out.truncate(start_len);
        }
        result
    }

    pub fn decode(bytes: &[u8]) -> Result<(PacketHeader, Self), ProtocolError> {
        let mut reader = Reader::new(bytes);
        let header = PacketHeader::decode(&mut reader)?;

        let packet = match header.packet_id {
            ID_REQUEST_NETWORK_SETTINGS => {
                let client_protocol = reader.read_u32_be()? as i32;
                Self::RequestNetworkSettings(RequestNetworkSettings { client_protocol })
            }
            ID_NETWORK_SETTINGS => {
                let compression_threshold = reader.read_u16_le()?;
                let compression_algorithm =
                    CompressionAlgorithm::from_network_settings_id(reader.read_u16_le()?)?;
                let client_throttle = reader.read_bool()?;
                let client_throttle_threshold = reader.read_u8()?;
                let client_throttle_scalar = reader.read_f32_le()?;
                let sctp_recovery_profile = SctpRecoveryProfile::from_wire(reader.read_u8()?)?;
                Self::NetworkSettings(NetworkSettings {
                    compression_threshold,
                    compression_algorithm,
                    client_throttle,
                    client_throttle_threshold,
                    client_throttle_scalar,
                    sctp_recovery_profile,
                })
            }
            ID_LOGIN => {
                let client_protocol = reader.read_u32_be()? as i32;
                let connection_request =
                    Bytes::copy_from_slice(reader.read_byte_array(MAX_LOGIN_REQUEST_BYTES)?);
                Self::Login(Login {
                    client_protocol,
                    connection_request,
                })
            }
            ID_SERVER_TO_CLIENT_HANDSHAKE => {
                let jwt = Bytes::copy_from_slice(reader.read_byte_array(MAX_HANDSHAKE_JWT_BYTES)?);
                Self::ServerToClientHandshake(ServerToClientHandshake { jwt })
            }
            ID_CLIENT_TO_SERVER_HANDSHAKE => Self::ClientToServerHandshake,
            ID_PLAY_STATUS => {
                let status = PlayStatusKind::from_wire(reader.read_u32_be()? as i32)?;
                Self::PlayStatus(PlayStatus { status })
            }
            ID_DISCONNECT => {
                let reason = reader.read_var_i32()?;
                let hide_disconnection_screen = reader.read_var_u32()? != 0;
                let (message, filtered_message) = if hide_disconnection_screen {
                    (String::new(), String::new())
                } else {
                    let message = reader.read_str(MAX_DISCONNECT_MESSAGE_BYTES)?.to_owned();
                    let filtered_message =
                        reader.read_str(MAX_DISCONNECT_MESSAGE_BYTES)?.to_owned();
                    (message, filtered_message)
                };
                Self::Disconnect(Disconnect {
                    reason,
                    hide_disconnection_screen,
                    message,
                    filtered_message,
                })
            }
            other => return Err(ProtocolError::UnknownPacketId(other)),
        };

        if !reader.is_empty() {
            return Err(ProtocolError::TrailingBytes {
                remaining: reader.remaining(),
            });
        }

        Ok((header, packet))
    }
}

const fn check_encode_len(got: usize, max: usize) -> Result<(), ProtocolError> {
    if got > max {
        return Err(ProtocolError::BinaryEncode(
            EncodeError::LengthLimitExceeded { max, got },
        ));
    }
    Ok(())
}
