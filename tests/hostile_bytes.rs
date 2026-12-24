use bytes::Bytes;
use xo_binary::Reader;
use xo_nbt::NbtEncoding;
use xo_nethernet::{parse_offer, parse_request};
use xo_protocol::{GameMode, GamePacket, HandshakePacket, ProtocolError, Skin};
use xo_raknet::{decode_ack, decode_connected, decode_datagram, decode_offline};
use xo_testing::TestServer;

const CLIENT_PACKETS: [u8; 17] = [
    8, 69, 113, 33, 31, 34, 47, 147, 56, 144, 36, 45, 9, 77, 30, 101, 115,
];
const HANDSHAKE_PACKETS: [u8; 7] = [193, 143, 1, 3, 4, 2, 5];
const FLOATS: [f32; 8] = [
    0.0,
    0.5,
    64.0,
    65.62,
    -1.0e9,
    f32::NAN,
    f32::INFINITY,
    f32::MAX,
];

struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.roll() >> 32).unwrap_or_default() % limit
    }

    fn byte(&mut self) -> u8 {
        self.roll().to_le_bytes()[4]
    }

    fn bytes(&mut self, pieces: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        for _ in 0..self.below(pieces) {
            match self.below(8) {
                0 => bytes.push(self.byte()),
                1 => bytes.extend(FLOATS[self.below(FLOATS.len())].to_le_bytes()),
                2 => bytes.extend([0xff; 5]),
                3 => bytes.extend(b"\x05hello"),
                4 | 5 => bytes.push(0),
                _ => bytes.push(self.byte() % 12),
            }
        }
        bytes
    }

    fn packet(&mut self, kinds: &[u8]) -> Vec<u8> {
        let kind = kinds[self.below(kinds.len())];
        let mut packet = if kind < 128 {
            vec![kind]
        } else {
            vec![kind, 1]
        };
        packet.extend(self.bytes(60));
        packet
    }
}

#[test]
fn no_reader_breaks_with_hostile_bytes() {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    for _ in 0..60_000 {
        let bytes = dice.bytes(80);
        for encoding in [NbtEncoding::LittleEndian, NbtEncoding::NetworkLittleEndian] {
            let _ = xo_nbt::decode(&mut Reader::new(&bytes), encoding);
            let compound = [&[10, 0, 0], bytes.as_slice()].concat();
            let _ = xo_nbt::decode(&mut Reader::new(&compound), encoding);
        }
        let _ = decode_ack(&bytes);
        let _ = decode_connected(&bytes);
        let _ = decode_offline(&bytes, dice.below(2) == 0);
        let datagram = [&[0x84], bytes.as_slice()].concat();
        let _ = decode_datagram(Bytes::from(datagram));
        let _ = parse_request(&bytes);
        let _ = parse_offer(&bytes);
        let _ = Skin::from_client_data(&bytes);
        let _ = HandshakePacket::decode(&dice.packet(&HANDSHAKE_PACKETS));
    }
}

#[test]
fn whatever_a_client_sends_the_level_goes_on() {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let mut dice = Dice(0x2545_f491_4f6c_dd1d);
    let mut understood = [0_u32; CLIENT_PACKETS.len()];
    let mut player = server.join("Ana");
    let witness = server.join("Leo");
    server.ticks(20);
    for step in 0..150_000 {
        let mut bytes = dice.packet(&CLIENT_PACKETS);
        if let Err(ProtocolError::TrailingBytes { remaining }) = GamePacket::decode(&bytes) {
            bytes.truncate(bytes.len() - remaining);
        }
        if let Ok(packet) = GamePacket::decode(&bytes) {
            let kind = CLIENT_PACKETS.iter().position(|kind| *kind == bytes[0]);
            understood[kind.unwrap_or_default()] += 1;
            server.send(player, packet);
        }
        if step % 50 == 0 {
            server.tick();
            server.packets(player);
            server.packets(witness);
        }
        if server.kicked(player).is_some() {
            server.leave(player);
            player = server.join("Ana");
            server.ticks(20);
        }
    }
    assert!(server.kicked(witness).is_none());
    assert!(server.player(witness).is_some());
    let position = server.player(player).map(|player| player.position());
    assert!(position.is_none_or(|position| position.iter().all(|axis| axis.is_finite())));
    assert!(understood.iter().all(|count| *count > 0));
}
