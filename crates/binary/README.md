# xo-binary

Minecraft Bedrock clients and servers do not exchange plain text over the network; they exchange compact streams of bytes. `xo-binary` provides the shared byte-level building blocks used across `xo` (`nbt`, `net`, `protocol`, and `world`) to read and write those streams safely.

## Binary I/O (`io`)

Every network packet is built from a few basic pieces: numbers, text, raw byte blocks, and player IDs. The `io` module provides two types to handle them safely:

- **`Reader`** walks through incoming bytes from start to finish without copying them.
- **`Writer`** appends values in order into a reusable `BytesMut` buffer so memory does not have to be allocated again for every packet.

### Why these formats exist

- **Fixed numbers (`u8`, `u16_le`, `u24_le`, `u32_be`, `f32_le`):** fields that always take the same number of bytes. The suffix states byte order: `le` (little-endian, least-significant byte first) or `be` (big-endian, most-significant byte first).
- **Compact numbers (`VarInt` / `VarLong`):** most values sent by Minecraft are small, so instead of always spending 4 or 8 bytes, small numbers fit in 1 byte. Reading stops after 5 bytes (`u32`/`i32`) or 10 bytes (`u64`/`i64`) so broken input cannot loop forever.
- **Length limits (`max_len`):** strings and byte arrays declare their size before their contents. Requiring an explicit maximum length rejects forged packets before the server trusts their size.
- **UUIDs (`read_uuid` / `write_uuid`):** Minecraft Bedrock transmits each 16-byte player ID as two reversed 8-byte halves. These methods handle that conversion automatically.

### Example

```rust
use bytes::BytesMut;
use xo_binary::{Reader, Writer};

let mut buffer = BytesMut::new();
let mut writer = Writer::new(&mut buffer);
writer.write_var_u32(7);
writer.write_str("Steve")?;

let mut reader = Reader::new(&buffer);
let id = reader.read_var_u32()?;
let name = reader.read_str(32)?;
```

### Errors

Reading returns `DecodeError` when input ends early (`UnexpectedEof`), a compact number is too long (`VarIntTooLong`), a length passes `max_len` (`LengthLimitExceeded`), or text is not valid UTF-8 (`InvalidUtf8`). Writing returns `EncodeError::LengthLimitExceeded` if a value is larger than its length header can represent.
