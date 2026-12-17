# xo-nbt

Minecraft stores structured data—such as block states, item details, and saved chunk metadata—as a compact binary tree called NBT (Named Binary Tag). Unlike JSON, every value carries an explicit numeric type (`Byte`, `Short`, `Int`, `Float`, `String`, `List`, `Compound`, and arrays). `xo-nbt` turns those trees into bytes and back again.

## How it works

Every NBT document begins with a named root `Compound` (a key-value map). Each entry writes a 1-byte type tag, its key name, and its value; a `0` byte marks the end of each compound. When an optional document contains only a single `0` byte (`TAG_End`), `decode_optional` cleanly returns `None`.

- **Two wire modes (`NbtEncoding`):**
  - `LittleEndian` writes integers and text lengths at fixed sizes. Minecraft Bedrock uses this layout on disk and when hashing block states.
  - `NetworkLittleEndian` writes `Int`, `Long`, and lengths as compact variable-size integers. Minecraft Bedrock uses this layout inside network packets.
- **Deterministic key order (`BTreeMap`):** `NbtTag::Compound` stores entries in sorted alphabetical order. Re-encoding a compound always yields the exact same bytes, which is required whenever those bytes are hashed.
- **Built-in safety bounds:** untrusted network input is stopped before it can crash the process or exhaust memory:
  - Maximum nesting depth of `64` (`MAX_NBT_DEPTH`).
  - Per-node limits for strings (`32,767` bytes), lists and arrays (`65,536` elements), and compound entries (`4,096` fields).
  - Global decode budgets capped at `65,536` total tags (`MAX_NBT_TOTAL_TAGS`) and `4 MiB` total bytes (`MAX_NBT_TOTAL_BYTES`), stopping wide NBT bombs even at shallow depth.
  - Lists must stay uniform (every element shares the same type tag) and non-empty roots must be `Compound`.

## Example

```rust
use std::collections::BTreeMap;
use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtTag, decode, encode};

let mut fields = BTreeMap::new();
fields.insert("name".to_owned(), NbtTag::String("minecraft:stone".to_owned()));
let root = NbtTag::Compound(fields);

let mut buffer = BytesMut::new();
let mut writer = Writer::new(&mut buffer);
encode(&mut writer, NbtEncoding::NetworkLittleEndian, "", &root)?;

let mut reader = Reader::new(&buffer);
let (_root_name, decoded) = decode(&mut reader, NbtEncoding::NetworkLittleEndian)?;
let block_name = decoded.get("name").and_then(NbtTag::as_str);
```

## Errors

Both `decode` and `encode` return `NbtError`, covering truncated input (`Decode`), non-compound roots (`RootNotCompound`), unknown tag IDs (`UnknownTag`), mixed list types (`ListTypeMismatch`), negative sizes (`NegativeLength`), and exceeded depth, size, or global budget limits (`DepthLimitExceeded`, `CollectionLimitExceeded`, `TotalTagsLimitExceeded`, `TotalBytesLimitExceeded`).
