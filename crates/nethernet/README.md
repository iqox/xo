# xo-nethernet

NetherNet HTTP signaling for Minecraft: Bedrock Edition `1.26.70`.

## What this crate does

Current Bedrock clients that join a server by address first look for a NetherNet endpoint over HTTP and only fall back to RakNet when nothing answers. `xo-nethernet` provides that endpoint.

- **Request parsing (`parse_request`)**:
  - Parses the two routes the client uses, `GET /v1/join` (server status) and `POST /v1/join/{networkId}` (SDP offer), from a byte buffer without any I/O.
  - Bounds the headers to 8 KiB and the body to 1 MiB before reading further, requires a `Content-Length` for offers, and rejects chunked transfer encoding, duplicate lengths, and non-numeric network ids.
  - Recognizes a TLS handshake sent to the plain HTTP port so the caller can close it immediately and let the client retry over plain HTTP.
- **Server status (`ServerStatus`)**: Serializes the JSON document the client shows in its server list: name, protocol, version, level, player counts, and game type.
- **Listener (`bind`, `serve`, `Signaling`)**:
  - Serves one request per TCP connection, with a 10 second deadline, at most 256 concurrent connections, and at most `Signaling::max_connections_per_ip` per IP address.
  - Reads the status from a `watch` channel, so the owner can update the player count without sharing locks.
  - Answers an offer by parsing it, verifying its `a=identity` assertion, binding a UDP socket on the local address the client reached (or, for a client on the same machine that reached loopback, on its first IPv4 host candidate, since loopback never pairs with LAN candidates), and replying with the signed SDP answer.
  - Rejects an invalid SDP with `400`, a missing or invalid identity with `403` when identity is required, and replies `503` when 256 peers are already active or the address already holds `max_connections_per_ip`, counting an IPv6 `/64` as one address.
- **SDP parsing (`parse_offer`)**:
  - Extracts the DTLS fingerprints, the `a=identity` attribute, and up to 8 UDP host candidate addresses from an SDP document, and returns the SDP without the identity line so a WebRTC stack accepts it.
  - Bounds the line count, line length, number of fingerprints, and identity size before iterating, and rejects malformed or duplicate fingerprints.
- **Identity assertions (`verify_client_assertion`, `ServerIdentity`)**:
  - Verifies the player's offer: the game server token is validated through `xo-protocol` (signature, issuer, audience, and time window), then the detached ES384 signature over the canonical fingerprint JSON is checked with the token's `cpk` key.
  - Signs the server's answer with a long-lived P-384 key: a self-signed token carrying the key as a JWK, plus a detached signature over the answer fingerprints, inserted as `a=identity` after the last fingerprint line.
- **Data channel framing (`Reassembler`, `encode_segments`)**:
  - Each data channel message starts with one byte that counts the segments still to come, where `0` marks the last or only segment.
  - `Reassembler` joins segments into a message bounded to 4 MiB, checks the countdown, rejects fragments on the unreliable channel, and discards partial state on any error.
  - `encode_segments` splits a payload into at most 256 segments of at most 10,000 bytes and appends to the output only when the whole payload is valid.
- **WebRTC session (`PeerSession`)**:
  - Wraps the Sans-I/O `str0m` stack. The caller supplies the clock and every datagram, and receives `PeerEvent` values to transmit, deliver, or schedule, so the type never touches a socket.
  - Reports the round trip of the selected network path every two seconds with `PeerEvent::Latency`, and `NetherNetConnection::latency` watches it.
  - Accepts an SDP offer and returns the answer, requires exactly one `ReliableDataChannel` and one `UnreliableDataChannel`, and reports `Opened` only when both exist.
  - Reassembles reliable messages through the frame layer, buffers at most 64 messages that arrive before the channels open, queues at most 1,024 outbound frames, and closes the session on handshake or idle timeout, malformed frames, or an unexpected channel.
- **Peers (`NetherNetConnection`)**:
  - Each accepted offer runs one task that owns its UDP socket and `PeerSession`, and waits on datagrams, outbound messages, and the session's next timer.
  - Hands a `NetherNetConnection` to the owner through a bounded channel once both data channels open. It carries the verified client identity and exchanges whole messages through bounded queues of 256 messages.
  - Closes the peer when a queue overflows, the owner drops the connection, or the session closes.
