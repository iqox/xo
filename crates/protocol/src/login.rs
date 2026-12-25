use serde::Deserialize;

use crate::auth::{
    AuthError, LoginVerifier, OidcTokenVerifier, VerifiedLogin, server_handshake_jwt,
};
use crate::batch::{BatchCodec, BatchStage, DEFAULT_COMPRESSION_LEVEL};
use crate::crypto::{ENCRYPTION_KEY_LEN, derive_shared_key_from_scalar};
use crate::error::ProtocolError;
use crate::handshake::{
    Disconnect, HandshakePacket, Login, NetworkSettings, PROTOCOL_VERSION, PlayStatus,
    PlayStatusKind, ServerToClientHandshake,
};

pub const DISCONNECT_REASON_NO_REASON: i32 = 40;
pub const DISCONNECT_REASON_NOT_AUTHENTICATED: i32 = 46;

const MESSAGE_AUTHENTICATION_FAILED: &str = "Authentication failed";
const MESSAGE_XBOX_REQUIRED: &str = "You must be logged in with Xbox Live to join";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoginSettings {
    pub network_settings: NetworkSettings,
    pub require_xbox_auth: bool,
    pub encryption: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoginRejection {
    IncompatibleProtocol(i32),
    Unauthenticated,
    Auth(AuthError),
    TransportKeyMismatch,
    NonceMismatch,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoginAction {
    Send(HandshakePacket),
    EnableCompression(BatchStage),
    EnableEncryption([u8; ENCRYPTION_KEY_LEN]),
    Authenticated(VerifiedLogin),
    Reject(LoginRejection),
}

#[derive(Default, Deserialize)]
struct ClientNonce {
    #[serde(rename = "Nonce", default)]
    nonce: String,
}

enum Stage {
    AwaitSettings,
    AwaitLogin,
    AwaitClientHandshake(Box<VerifiedLogin>),
    Complete,
    Closed,
}

pub struct LoginSequence {
    stage: Stage,
    settings: LoginSettings,
    server_scalar: [u8; 48],
    salt: [u8; 16],
    transport_key: Option<Vec<u8>>,
    expected_nonce: Option<String>,
}

impl LoginSequence {
    #[must_use]
    pub const fn new(settings: LoginSettings, server_scalar: [u8; 48], salt: [u8; 16]) -> Self {
        Self {
            stage: Stage::AwaitSettings,
            settings,
            server_scalar,
            salt,
            transport_key: None,
            expected_nonce: None,
        }
    }

    #[must_use]
    pub fn with_transport_key(mut self, client_public_key: Vec<u8>) -> Self {
        self.transport_key = Some(client_public_key);
        self
    }

    #[must_use]
    pub fn with_expected_nonce(mut self, nonce: String) -> Self {
        self.expected_nonce = Some(nonce);
        self
    }

    #[must_use]
    pub const fn is_complete(&self) -> bool {
        matches!(self.stage, Stage::Complete)
    }

    pub fn receive<V: OidcTokenVerifier>(
        &mut self,
        codec: &mut BatchCodec,
        frame: &[u8],
        verifier: &LoginVerifier<V>,
        now_unix_secs: i64,
        out: &mut Vec<LoginAction>,
    ) -> Result<(), ProtocolError> {
        let mut payloads = Vec::new();
        codec.decode(frame, &mut payloads)?;
        let Some((first, rest)) = payloads.split_first() else {
            self.stage = Stage::Closed;
            return Err(ProtocolError::EmptyPacket);
        };
        if matches!(self.stage, Stage::AwaitClientHandshake(_)) && !codec.is_encrypted() {
            self.stage = Stage::Closed;
            return Err(ProtocolError::UnencryptedLogin);
        }
        let (_, packet) = HandshakePacket::decode(first)?;
        let handled = out.len();
        self.handle(verifier, packet, now_unix_secs, out)?;
        if !rest.is_empty() && !matches!(self.stage, Stage::Complete | Stage::Closed) {
            self.stage = Stage::Closed;
            out.truncate(handled);
            return Err(ProtocolError::TrailingLoginPackets);
        }
        Ok(())
    }

    fn handle<V: OidcTokenVerifier>(
        &mut self,
        verifier: &LoginVerifier<V>,
        packet: HandshakePacket,
        now_unix_secs: i64,
        out: &mut Vec<LoginAction>,
    ) -> Result<(), ProtocolError> {
        match (std::mem::replace(&mut self.stage, Stage::Closed), packet) {
            (Stage::AwaitSettings, HandshakePacket::RequestNetworkSettings(request)) => {
                self.on_request_network_settings(request.client_protocol, out);
                Ok(())
            }
            (Stage::AwaitLogin, HandshakePacket::Login(login)) => {
                self.on_login(verifier, &login, now_unix_secs, out)
            }
            (Stage::AwaitClientHandshake(login), HandshakePacket::ClientToServerHandshake) => {
                complete(*login, out);
                self.stage = Stage::Complete;
                Ok(())
            }
            (_, other) => Err(ProtocolError::UnexpectedLoginPacket(other.packet_id())),
        }
    }

    fn on_request_network_settings(&mut self, client_protocol: i32, out: &mut Vec<LoginAction>) {
        if client_protocol != PROTOCOL_VERSION {
            reject_protocol(client_protocol, out);
            return;
        }
        let settings = self.settings.network_settings;
        out.push(LoginAction::Send(HandshakePacket::NetworkSettings(
            settings,
        )));
        out.push(LoginAction::EnableCompression(BatchStage::PostSettings {
            algorithm: settings.compression_algorithm,
            threshold: usize::from(settings.compression_threshold),
            level: DEFAULT_COMPRESSION_LEVEL,
        }));
        self.stage = Stage::AwaitLogin;
    }

    fn on_login<V: OidcTokenVerifier>(
        &mut self,
        verifier: &LoginVerifier<V>,
        login: &Login,
        now_unix_secs: i64,
        out: &mut Vec<LoginAction>,
    ) -> Result<(), ProtocolError> {
        if login.client_protocol != PROTOCOL_VERSION {
            reject_protocol(login.client_protocol, out);
            return Ok(());
        }
        let verified = match verifier.verify(&login.connection_request, now_unix_secs) {
            Ok(verified) => verified,
            Err(err) => {
                reject_with_disconnect(
                    MESSAGE_AUTHENTICATION_FAILED,
                    LoginRejection::Auth(err),
                    out,
                );
                return Ok(());
            }
        };
        if self.settings.require_xbox_auth && !verified.xbox_authenticated {
            reject_with_disconnect(MESSAGE_XBOX_REQUIRED, LoginRejection::Unauthenticated, out);
            return Ok(());
        }
        if self
            .transport_key
            .as_ref()
            .is_some_and(|key| *key != verified.client_public_key)
        {
            reject_with_disconnect(
                MESSAGE_AUTHENTICATION_FAILED,
                LoginRejection::TransportKeyMismatch,
                out,
            );
            return Ok(());
        }
        if let Some(expected) = &self.expected_nonce {
            let sent: ClientNonce =
                serde_json::from_slice(&verified.client_data).unwrap_or_default();
            if sent.nonce != *expected {
                reject_with_disconnect(
                    MESSAGE_AUTHENTICATION_FAILED,
                    LoginRejection::NonceMismatch,
                    out,
                );
                return Ok(());
            }
        }
        if !self.settings.encryption {
            complete(verified, out);
            self.stage = Stage::Complete;
            return Ok(());
        }

        let key = derive_shared_key_from_scalar(
            &self.server_scalar,
            &verified.client_public_key,
            &self.salt,
        )?;
        let jwt = server_handshake_jwt(&self.server_scalar, &self.salt)?;
        out.push(LoginAction::Send(HandshakePacket::ServerToClientHandshake(
            ServerToClientHandshake { jwt },
        )));
        out.push(LoginAction::EnableEncryption(key));
        self.stage = Stage::AwaitClientHandshake(Box::new(verified));
        Ok(())
    }
}

fn complete(login: VerifiedLogin, out: &mut Vec<LoginAction>) {
    out.push(LoginAction::Send(HandshakePacket::PlayStatus(PlayStatus {
        status: PlayStatusKind::LoginSuccess,
    })));
    out.push(LoginAction::Authenticated(login));
}

fn reject_protocol(client_protocol: i32, out: &mut Vec<LoginAction>) {
    let status = if client_protocol > PROTOCOL_VERSION {
        PlayStatusKind::LoginFailedServer
    } else {
        PlayStatusKind::LoginFailedClient
    };
    out.push(LoginAction::Send(HandshakePacket::PlayStatus(PlayStatus {
        status,
    })));
    out.push(LoginAction::Reject(LoginRejection::IncompatibleProtocol(
        client_protocol,
    )));
}

fn reject_with_disconnect(message: &str, rejection: LoginRejection, out: &mut Vec<LoginAction>) {
    out.push(LoginAction::Send(HandshakePacket::Disconnect(
        Disconnect::new(DISCONNECT_REASON_NOT_AUTHENTICATED, message),
    )));
    out.push(LoginAction::Reject(rejection));
}
