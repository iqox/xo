# xo-world

A pure, in-memory block world for a Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) server. It performs no I/O and keeps no clock.

## What this crate does

- **Flat world (`World`)**:
  - Generates an endless flat world from a list of layers, the first one at `y = -64`, with air above up to `y = 319`. The columns are built once: every generated column shares the same blocks and the same encoded packet until it is edited, so a column nobody changed costs no block storage of its own. PocketMine-MP copies a prepared chunk in the same way, while Dragonfly and Cloudburst fill each one.
  - Holds only the columns its owner loads: `generate` builds a column, `load` adds it without replacing one already present, and `unload_unused` drops those nobody uses. Edited columns are never dropped until their latest revision is saved: `unsaved_columns` returns a copy of each one with its revision, and `mark_saved` records the revisions that reached the disk, so an edit made during a save is saved by the next one.
  - Answers `block` and `packet` with `None` for a column that is not loaded, and `set` with `WorldError::NotLoaded`, so a missing column is never mistaken for air. A column marked with `Column::protect` is shown but rejects every change, for data that could not be read and must not be overwritten. Edits have no limit other than the world height.
  - Works with block network IDs as hashes, so it holds no block registry of its own.
- **Chunk columns (`Column`)**:
  - Stores up to 24 sub-chunks of 16×16×16 blocks. A sub-chunk with nothing but air takes no storage.
  - Keeps the second block layer, where the game puts the water of a waterlogged fence or seagrass, only for the sub-chunks that have one. Setting air uncovers what was below, so breaking a waterlogged block leaves its water, as in the game; `drain` removes the second layer of a position, for a block that takes the whole place. Any other change keeps it.
  - Each sub-chunk holds a palette of its distinct blocks and packs one palette index per block into 32-bit words, using the smallest of 0, 1, 2, 3, 4, 5, 6, 8, or 16 bits that fits. This is the layout the client reads, so encoding copies the words instead of examining every block. Dragonfly, PocketMine-MP, and Cloudburst store blocks the same way.
  - Counts how many blocks use each palette entry. A new block takes the place of an entry nobody uses, so replacing the same block over and over does not grow the palette, and a sub-chunk returns to no storage when its last block becomes air. The index width never shrinks while the sub-chunk holds blocks.
- **Block data (`World::block_data`, `World::set_block_data`)**:
  - Holds the NBT a block has besides its state, such as the items of a chest or the text of a sign, under the position of the block. The game calls these block entities.
  - `set` removes the data together with the block it belonged to; `set_state` gives the same block another state, such as an open barrel, and keeps it.
  - `visible_block_data` is what a client may see. It leaves out the items of containers, their loot tables and seeds, and the account that wrote a sign, which the game keeps in the same place: a modified client could otherwise read every closed chest around it.
  - Reads and writes the block data of the disk format, whatever its type, so data nobody interprets survives. Data that repeats a position or lies outside its column is kept apart and written back; data left where there is only air is dropped.
- **Entities**
  - Keeps the NBT of the entities a column holds, under the key the Bedrock format gave them (`0x32`). `World::entities` reads the list and `World::set_entities` replaces it whole, so whoever interprets some of them must hand back the rest. The crate does not look inside them.
- **Chunk packets (`Column::packet`, `World::packet`)**:
  - Encodes a `LevelChunk` payload in the network format: version 9 sub-chunks, with their second layer if they have one, up to the highest one containing a block, followed by the biomes of every sub-chunk, an empty border block list, and the visible data of its blocks.
  - Keeps the encoded payload until a block of the column changes, so sending the same column to many players encodes it once.
  - Columns with nothing but air, including those beyond the 32-bit block coordinate range, carry only their biomes.
- **Disk format (`Column::to_disk`, `Column::from_disk`)**:
  - Converts a column to and from the records a Bedrock world keeps in its LevelDB database: chunk version 42 (versions from `OLDEST_CHUNK_VERSION`, 39, the first release of Minecraft 1.18, are also read), one version 9 sub-chunk record for each sub-chunk with blocks, the biomes, and the finalisation state, under the same binary keys (`column_prefix` followed by the record tag). It only builds and reads records; storing them is up to the caller.
  - Writes every palette entry as NBT with the block name, its properties, and `BLOCK_STATE_VERSION`, as the game, Dragonfly, and PocketMine-MP do, so stored worlds do not depend on network IDs. A record without a value tells the caller to delete that key, which is how an emptied sub-chunk disappears.
  - Upgrades blocks an older game stored (`BlockUpgrades`): the rules of every later version are applied in order, as PocketMine-MP and Dragonfly do, until the block has its current name and properties. The caller supplies the rules. A property the block gained later and the rules do not know, such as the sides a fence connects to, takes its default, and `take_unconnected` lists those blocks so that the owner of the world can connect them.
  - Refuses what it cannot represent instead of replacing it: an unknown block, a third block layer, another format version, or damaged data is a `DiskError`, never a partly loaded column. PocketMine-MP replaces unknown blocks when it loads them, so saving the column again loses them.
  - Reads the biomes of every sub-chunk, checks them, and keeps their bytes, height map included, so saving a column returns them exactly as they came. A new column is plains with an empty height map. The height map of an edited column is not recalculated. It neither reads nor writes entities or scheduled ticks.
