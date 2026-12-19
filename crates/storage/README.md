# xo-storage

Keeps the chunk columns and the players of a world on disk for a Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) server. It is synchronous and starts no threads, so the caller decides where the disk may block.

## What this crate does

- **World file (`Storage::open`)**:
  - Stores the world in a single [redb](https://github.com/cberner/redb) database, an embedded key-value store with atomic transactions. Only one process can open a world at a time.
  - Creates a new world under a temporary name (the path followed by `.new`) and renames it once it is complete, so a server stopped while creating its world can start again.
- **Columns (`Storage::load`, `Storage::save`)**:
  - Keeps the records of `xo-world` `Column::to_disk` under the keys a Bedrock world uses in LevelDB, so the contents follow the format of the game although the container does not. The game and other server software cannot open the file directly.
  - `load` returns `None` for a column that was never saved, and an error for one that cannot be read. It never changes the stored data.
  - `save` writes every column and player of a call in one transaction, so a crash leaves either the previous save or the new one, and every save includes what redb needs to reopen the file after a crash without checking all of it. It returns a `SaveReport` with the revisions written and the columns that could not be represented, which do not prevent the others from being saved.
- **Players (`Storage::load_player`, `Storage::save`)**:
  - Keeps opaque bytes under an opaque key (`StoredPlayer`), so the caller owns the format. A world saved before players existed gets the missing table when it is opened.
  - Players share the file and the transaction with the columns. A crash can never bring back a block a player placed together with the item spent on it, or lose both, as can happen in PocketMine-MP, Dragonfly, Nukkit, and Cloudburst, which store players apart from the world.
