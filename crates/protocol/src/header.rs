use xo_binary::{Reader, Writer};

use crate::error::ProtocolError;

pub const MAX_PACKET_ID: u16 = 0x3FF;
pub const MAX_SUBCLIENT_ID: u8 = 0x03;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PacketHeader {
    pub packet_id: u16,
    pub sender_subclient: u8,
    pub target_subclient: u8,
}

impl PacketHeader {
    #[must_use]
    pub const fn new(packet_id: u16) -> Self {
        Self {
            packet_id,
            sender_subclient: 0,
            target_subclient: 0,
        }
    }

    pub fn encode(&self, writer: &mut Writer<'_>) -> Result<(), ProtocolError> {
        if self.packet_id > MAX_PACKET_ID {
            return Err(ProtocolError::InvalidPacketId(self.packet_id));
        }
        if self.sender_subclient > MAX_SUBCLIENT_ID {
            return Err(ProtocolError::InvalidSubclientId(self.sender_subclient));
        }
        if self.target_subclient > MAX_SUBCLIENT_ID {
            return Err(ProtocolError::InvalidSubclientId(self.target_subclient));
        }
        let packed = u32::from(self.packet_id)
            | (u32::from(self.sender_subclient) << 10)
            | (u32::from(self.target_subclient) << 12);
        writer.write_var_u32(packed);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let raw = reader.read_var_u32()?;
        if raw >> 14 != 0 {
            return Err(ProtocolError::InvalidPacketHeader(raw));
        }
        Ok(Self {
            packet_id: (raw & u32::from(MAX_PACKET_ID)) as u16,
            sender_subclient: ((raw >> 10) & u32::from(MAX_SUBCLIENT_ID)) as u8,
            target_subclient: ((raw >> 12) & u32::from(MAX_SUBCLIENT_ID)) as u8,
        })
    }
}
