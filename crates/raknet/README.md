# xo-raknet

Minecraft Bedrock clients discover and connect to servers over UDP using the RakNet protocol (version 11). `xo-raknet` decodes and encodes RakNet packets safely so incoming network datagrams become structured Rust values.

## Offline Discovery and Handshake

Before any session exists, a client sends small unconnected UDP packets to find servers in its server list and agree on a packet size (MTU):

- **`ServerAdvertisement` (`MCPE;...`):** formats the status string returned in `UnconnectedPong`, replacing semicolons inside text fields so field boundaries stay valid and keeping the compatibility field at `1`.
- **Ping and pong (`UnconnectedPing`, `UnconnectedPong`):** answer server list probes without allocating session state.
- **MTU negotiation and anti-spoofing (`OpenConnectionRequest1`, `OpenConnectionReply1`, `OpenConnectionRequest2`, `OpenConnectionReply2`):** measures the client's padded UDP packet size (adding 28 bytes for IP/UDP headers), clamps it within `400..=1492` bytes (`MIN_MTU..=MAX_MTU`) to avoid IP fragmentation, and supports optional 4-byte anti-spoofing cookies echoed back before session allocation.
- **Connection rejection (`AlreadyConnected`, `NoFreeIncomingConnections`, `IncompatibleProtocolVersion`):** immediate replies when a slot limit is hit, a client already holds a session, or the RakNet protocol version mismatches.
- **Address format (`read_address`, `write_address`):** RakNet stores IPv4 (and unset `version 0`) addresses in 7 bytes with bitwise-inverted octets (`!octet`) and IPv6 addresses in 29 bytes using Windows `AF_INET6` (`23` in little-endian).

## Connected Framing and Acknowledgements

Once the offline handshake completes, traffic moves inside numbered datagrams:

- **24-bit wrap-around sequence numbers (`Seq24`):** RakNet counters live in 3 little-endian bytes (`0..=16,777,215`). `Seq24` compares sequence order modulo `2^24` so long-lived sessions never break when counters wrap back to zero.
- **Range-compressed receipts (`AckPacket`, `decode_ack`, `encode_ack`):** `ACK` (`0xc0`) and `NACK` (`0xa0`) group consecutive sequence numbers into compact ranges while fitting within the negotiated MTU and rejecting inverted ranges or expansions above `8,192` sequences (`MAX_ACK_SEQUENCES`).
- **Datagrams, frames, and splitting (`Datagram`, `Frame`, `Reliability`, `split_payload`):** bundles one or more frames inside a single UDP datagram, validates exact bit lengths (positive multiples of `8`), enforces `order_channel < 32` and `<= 512` split fragments (`MAX_SPLIT_PARTS`), and slices payloads zero-copy with `bytes::Bytes`.
- **Connected session packets (`ConnectedPacket`):** decodes and encodes `ConnectedPing`, `ConnectedPong`, `ConnectionRequest`, `ConnectionRequestAccepted`, `NewIncomingConnection` (handling both 10- and 20-address variants), and `DisconnectNotification`.

## Example

```rust
use bytes::BytesMut;
use xo_binary::Writer;
use xo_raknet::{OfflinePacket, ServerAdvertisement, decode_offline, encode_offline};

let ad = ServerAdvertisement {
    motd: "xo server".to_owned(),
    protocol: 2259,
    version: "1.26.70".to_owned(),
    online_players: 0,
    max_players: 20,
    server_guid: 12345,
    sub_motd: "xo".to_owned(),
    gamemode: "Survival".to_owned(),
    port_v4: 19132,
    port_v6: 19133,
};

let pong = OfflinePacket::UnconnectedPong {
    ping_time: 100,
    server_guid: ad.server_guid,
    data: ad.format(),
};

let mut buffer = BytesMut::new();
encode_offline(&pong, &mut Writer::new(&mut buffer))?;
let decoded = decode_offline(&buffer, false)?;
```

## Errors

All decoding and encoding operations return `RakNetError`, rejecting truncated input (`Decode`), invalid offline magic bytes (`InvalidMagic`), unsupported address versions (`InvalidAddressVersion`), unknown packet IDs (`UnknownPacket`), invalid MTU bounds (`MtuOutOfRange`), and oversized advertisement strings (`PongDataTooLong`).
