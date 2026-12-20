# xo-leveldb

Reads the LevelDB database of a Minecraft: Bedrock Edition world without ever writing to it. It is synchronous and starts no threads, so the caller decides where the disk may block.

## What this crate does

- **Opening (`Snapshot::open`)**:
  - Follows `CURRENT` to the manifest and replays it to learn which table files are part of the database, then loads the log files that hold writes not yet moved into a table. Files that the manifest no longer lists, such as those in a `lost` folder, are never read.
- **Reading (`Snapshot::visit`)**:
  - Calls back once for each key that exists, with its latest value. A key that was overwritten or deleted later is resolved by its sequence number, as LevelDB does. The order of the keys is not defined.
  - Reads the tables twice: first to find the latest version of every key, then to hand out the values. Only the keys stay in memory, so a large world does not have to fit in it.
  - Ends with `LevelDbError::Changed` if the manifest or a log differs from the one read at the start, which means that a game had the world open. The caller must then discard what it received.
- **Formats**:
  - Understands uncompressed, zlib, and raw DEFLATE blocks, which are those that Bedrock Edition writes. Snappy, the default of other LevelDB users, is an error.
  - Checks the CRC-32C of every block and every log record. A log that ends in the middle of a record is accepted up to that record, because that is what a crash leaves behind. Any other damage is an error that names the file, never a partly read database.
  - Limits a block to 64 MiB once decompressed and a manifest or a log to 256 MiB.

It does not write, compact, repair, or lock a database. Dragonfly, PocketMine-MP, Cloudburst, and MiNET use complete LevelDB engines, which can also save the world in this format.
