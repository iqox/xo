# xo-world

A pure, in-memory block world for a Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) server. It performs no I/O and keeps no clock.

## What this crate does

- **Flat world (`World`)**:
  - Generates an endless one-block-thick floor at `y = 63` that alternates between two blocks from chunk to chunk like a checkerboard, so chunk borders are visible, with air everywhere else between `y = -64` and `y = 319`.
  - Stores player edits per chunk column, forgets an edit when a block is set back to its generated value, and rejects positions outside the world height or more than `MAX_EDITED_BLOCKS` edits.
  - Works with block network IDs as hashes, so it holds no block registry of its own.
- **Chunk columns (`World::column`)**:
  - Encodes a `LevelChunk` payload in the network format: version 9 sub-chunks up to the highest one containing a non-air block, each a single paletted storage using the smallest of 0, 1, 2, 3, 4, 5, 6, 8, or 16 bits per block, followed by one plains biome for every sub-chunk and an empty border block list.
  - Columns with nothing but air, including those beyond the 32-bit block coordinate range, carry only their biomes.
