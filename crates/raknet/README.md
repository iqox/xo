# xo-raknet

Minecraft Bedrock clients discover and connect to servers over UDP using the RakNet protocol (version 11). `xo-raknet` decodes and encodes RakNet packets safely so incoming network datagrams become structured Rust values.

## Offline Discovery and Handshake

Before any session exists, a client sends small unconnected UDP packets to find servers in its server list and agree on a packet size (MTU):

- **`ServerAdvertisement` (`MCPE;...`):** formats the status string returned in `UnconnectedPong`, replacing semicolons inside text fields so field boundaries stay valid and keeping the compatibility field at `1` and appending the two trailing zero fields that current Bedrock servers send.
- **Ping and pong (`UnconnectedPing`, `UnconnectedPong`):** answer server list probes without allocating session state.
- **MTU negotiation and anti-spoofing (`OpenConnectionRequest1`, `OpenConnectionReply1`, `OpenConnectionRequest2`, `OpenConnectionReply2`):** measures the client's padded UDP packet size (adding 28 bytes for IP/UDP headers), clamps it within `400..=1492` bytes (`MIN_MTU..=MAX_MTU`) to avoid IP fragmentation, and supports optional 4-byte anti-spoofing cookies echoed back before session allocation.
- **Connection rejection (`AlreadyConnected`, `NoFreeIncomingConnections`, `IncompatibleProtocolVersion`):** immediate replies when a slot limit is hit, a client already holds a session, or the RakNet protocol version mismatches.
- **Address format (`read_address`, `write_address`):** RakNet stores IPv4 (and unset `version 0`) addresses in 7 bytes with bitwise-inverted octets (`!octet`) and IPv6 addresses in 29 bytes using Windows `AF_INET6` (`23` in little-endian).

## Connected Framing and Acknowledgements

Once the offline handshake completes, traffic moves inside numbered datagrams:

- **24-bit wrap-around sequence numbers (`Seq24`):** RakNet counters live in 3 little-endian bytes (`0..=16,777,215`). `Seq24` compares sequence order modulo `2^24` so long-lived sessions never break when counters wrap back to zero.
- **Range-compressed receipts (`AckPacket`, `decode_ack`, `encode_ack`):** `ACK` (`0xc0`) and `NACK` (`0xa0`) group consecutive sequence numbers into compact ranges while fitting within the negotiated MTU and rejecting inverted ranges or expansions above `8,192` sequences (`MAX_ACK_SEQUENCES`).
- **Datagrams, frames, and splitting (`Datagram`, `Frame`, `Reliability`, `split_payload`):** bundles one or more frames inside a single UDP datagram, validates exact bit lengths (positive multiples of `8`), enforces `order_channel < 32` and `<= 4,096` received split fragments (`MAX_SPLIT_PARTS`), never sends a message in more than `2,048` fragments (`MAX_SENT_SPLIT_PARTS`), the most a Bedrock client reassembles, and slices payloads zero-copy with `bytes::Bytes`.
- **Connected session packets (`ConnectedPacket`):** decodes and encodes `ConnectedPing`, `ConnectedPong`, `ConnectionRequest`, `ConnectionRequestAccepted`, `NewIncomingConnection` (handling both 10- and 20-address variants), and `DisconnectNotification`.

## Reliable Session Engine (`Session` and `Reassembler`)

On top of the frame codecs, `Session` implements a deterministic RakNet state machine driven by caller-supplied timestamps (`now_ms`):

- **Session lifecycle (`SessionState`):** validates the full connected handshake (`Connecting -> Connected -> Disconnected`), dropping application payloads received before `NewIncomingConnection`.
- **Independent ordered and sequenced channels:** maintains all 32 `OrderChannel` queues (`Seq24` modular ordering up to `512` queued items per channel, plus sequenced stale-packet dropping).
- **Split reassembly (`Reassembler`):** reassembles fragmented frames across up to `16` concurrent splits (`4,096` parts max, `4 MiB` total in-flight limit) and expires incomplete splits after `10` seconds (`SPLIT_TIMEOUT_MS`).
- **Latency:** sends a `ConnectedPing` two seconds after the last answer, accepts only the `ConnectedPong` that echoes it, and reports the round trip as `SessionEvent::Latency`. `Connection::latency` watches the latest value.
- **Loss recovery and congestion control:** bundles multiple small frames into single MTU-sized datagrams, emits delayed `NACK`s (`15 ms` threshold), adapts retransmission timeouts (`RTO`) with an O(1) EWMA RTT estimator, and throttles both new transmissions and resends via an AIMD sliding congestion window (`16..=512`) that shrinks once per loss burst rather than once per lost datagram. A datagram that arrives after it was reported missing is dropped without an `ACK`, so the peer resends it.
- **Split pacing:** keeps at most `256` sent split messages unacknowledged (`MAX_SPLITS_IN_FLIGHT`), the most a Bedrock client reassembles at once, and holds further splits until earlier ones are acknowledged.

## Asynchronous UDP Listener (`RakNetListener` and `Connection`)

`RakNetListener` binds a single `tokio` UDP socket and drives all peer sessions from one task, returning accepted `Connection` handles over bounded queues:

- **Stateless anti-spoofing cookies (`CookieJar`):** derives 32-bit handshake tokens from rotating per-process random salts (`120 s` interval) and the sender address, preventing session allocation on forged source IPs.
- **Lock-free status updates:** `ServerAdvertisement` strings propagate via a `watch` channel so ping responses reflect live player counts or MOTD edits without locking the socket loop.
- **Datagram rate limiting (`RateLimiter`):** admits at most `120` datagrams per IP and `100,000` in total per `10 ms` window (configurable through `ListenerConfig`), tracks at most `4,096` addresses per window, and blocks an IP that exceeds its budget.
- **Transient socket resilience and IP rate blocking:** filters non-fatal OS socket resets (such as Windows `WSAECONNRESET` after ICMP errors), drops datagrams above `2,048` bytes after reading them whole (Windows reports a datagram larger than the buffer as a socket error), closes only after `100` consecutive unknown socket errors and logs the cause, and applies bounded temporary IP blocks when an address exceeds its datagram budget. Datagrams from addresses without a session are ignored, and `8` malformed datagrams close only the session that sent them.
- **Connection limits:** accepts at most `256` sessions in total and `8` per address (configurable through `ListenerConfig`), counting an IPv6 `/64` as one address.
- **No silent loss:** a message that does not fit in a session's outbound queue closes that session with a `DisconnectNotification` instead of being skipped, since a gap would corrupt an encrypted stream.
- **Clean backpressure and shutdown:** configures OS UDP send/receive socket buffers (`4 MiB` default), exchanges payloads through bounded `mpsc` channels per `Connection`, and closing the listener sends `DisconnectNotification` to active peers before stopping the driver task.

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
