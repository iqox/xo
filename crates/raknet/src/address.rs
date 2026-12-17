use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};

use xo_binary::{Reader, Writer};

use crate::error::RakNetError;

pub const IPV4_WIRE_LEN: usize = 7;
pub const IPV6_WIRE_LEN: usize = 29;

const ADDRESS_VERSION_ZERO: u8 = 0;
const ADDRESS_VERSION_V4: u8 = 4;
const ADDRESS_VERSION_V6: u8 = 6;
const AF_INET6_WINDOWS: u16 = 23;

pub fn read_address(reader: &mut Reader<'_>) -> Result<SocketAddr, RakNetError> {
    match reader.read_u8()? {
        ADDRESS_VERSION_V4 | ADDRESS_VERSION_ZERO => {
            let [a, b, c, d] = reader.read_array::<4>()?;
            let port = reader.read_u16_be()?;
            Ok(SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::new(!a, !b, !c, !d),
                port,
            )))
        }
        ADDRESS_VERSION_V6 => {
            let _family = reader.read_u16_le()?;
            let port = reader.read_u16_be()?;
            let flowinfo = reader.read_u32_be()?;
            let ip = reader.read_array::<16>()?;
            let scope_id = reader.read_u32_be()?;
            Ok(SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::from(ip),
                port,
                flowinfo,
                scope_id,
            )))
        }
        version => Err(RakNetError::InvalidAddressVersion(version)),
    }
}

pub fn write_address(writer: &mut Writer<'_>, addr: SocketAddr) {
    match addr {
        SocketAddr::V4(v4) => {
            let [a, b, c, d] = v4.ip().octets();
            writer.write_u8(ADDRESS_VERSION_V4);
            writer.write_slice(&[!a, !b, !c, !d]);
            writer.write_u16_be(v4.port());
        }
        SocketAddr::V6(v6) => {
            writer.write_u8(ADDRESS_VERSION_V6);
            writer.write_u16_le(AF_INET6_WINDOWS);
            writer.write_u16_be(v6.port());
            writer.write_u32_be(v6.flowinfo());
            writer.write_slice(&v6.ip().octets());
            writer.write_u32_be(v6.scope_id());
        }
    }
}
