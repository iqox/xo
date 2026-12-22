# xo-storage

Keeps the chunk columns and the players of a world on disk for a Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) server. It is synchronous and starts no threads, so the caller decides where the disk may block.

## What this crate does

- **World file (`Storage::open`)**:
  - Stores the world in a single [redb](https://github.com/cberner/redb) database, an embedded key-value store with atomic transactions. Only one process can open a world at a time.
  - Creates a new world under a temporary name (the path followed by `.new`) and renames it once it is complete, so a server stopped while creating its world can start again.
  - Keeps at most `CACHE_BYTES` (64 MiB) of the file in memory, whatever the size of the world.
- **Columns (`Storage::load`, `Storage::save`)**:
  - Keeps the records of `xo-world` `Column::to_disk` under the keys a Bedrock world uses in LevelDB, so the contents follow the format of the game although the container does not. The game and other server software cannot open the file directly.
  - `load` returns `None` for a column that was never saved, and an error for one that cannot be read. It never changes the stored data.
  - `save` writes every column and player of a call in one transaction, so a crash leaves either the previous save or the new one, and every save includes what redb needs to reopen the file after a crash without checking all of it. It returns a `SaveReport` with the revisions written and the columns that could not be represented, which do not prevent the others from being saved.
- **Players (`Storage::load_player`, `Storage::save`)**:
  - Keeps opaque bytes under an opaque key (`StoredPlayer`), so the caller owns the format. A world saved before players existed gets the missing table when it is opened.
  - Players share the file and the transaction with the columns. A crash can never bring back a block a player placed together with the item spent on it, or lose both, as can happen in PocketMine-MP, Dragonfly, Nukkit, and Cloudburst, which store players apart from the world.
- **Time (`Storage::time`, `Storage::save`)**:
  - Every save writes the time of the world in the same transaction. `time` returns `None` until the first one.
- **Disk errors**:
  - redb refuses every operation after a disk error until its file is opened again. `Storage` closes the file, opens it, and tries the operation once more, so a disk that was full or briefly unavailable works again without restarting the server. While the error lasts, each call returns it and the last completed save stays intact.
  - `Storage::opened_by` takes the function that opens the database, for a file with other settings or another storage backend.
- **Importing a world of the game (`import`)**:
  - Reads the folder of a Minecraft: Bedrock Edition world through `xo-leveldb`, which never writes to it, and creates a new world file. It refuses to replace an existing file, and the new one is compacted and gets its name only when it is complete, so a failed import leaves nothing that could be mistaken for a world.
  - Copies every record byte for byte. The columns of the Overworld go where `load` finds them, with their block entities, with their entities, and with their scheduled ticks, which nothing reads yet; the records of other dimensions, players, villages, and maps are kept apart in `other_records`, together with `level.dat`.
  - Reads every copied column once and returns an `ImportReport`: how many can be used, how many are older than Minecraft 1.18, and why each of the others cannot be read. Those stay in the file as they came.
  - `Storage::level` returns the `LevelData` of an imported world: its name, its spawn position, whose height is out of range when the game left it undecided, the time it had, whether day and night pass, and the blocks of each layer if the game generates it flat with the current height limits.
  - The way back does not exist: the game cannot open the new file. Dragonfly, PocketMine-MP, Nukkit, Cloudburst, and MiNET work on the original world instead.
