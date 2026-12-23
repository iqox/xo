# xo-vanilla

Vanilla Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) data for the spawn sequence, decoded from tables shipped by Dragonfly, MiNET, and Cloudburst.

## What this crate does

- **Embedded sources**: Includes the original Dragonfly NBT files unchanged, so no derived format or generator can drift from them.
- **Item registry (`item_entries`)**: Decodes every vanilla item with its runtime ID, component flag, version, and component data, sorted by name.
- **Creative inventory (`creative_content`)**: Decodes the creative groups and items, resolves each item to its runtime ID, and fails with `UnknownItem` when an entry is missing from the registry instead of dropping it. Seeds, carrots, potatoes, and sweet berries carry the crop they plant, as in Dragonfly, while harvested wheat and beetroot carry no block, so they cannot be placed.
- **Block network IDs (`network_block_hash`)**: Computes the 32-bit FNV-1a hash of the little-endian NBT `{name, states}` with sorted keys, which the client accepts when `StartGame` enables block network ID hashes. Block items without explicit properties use the first state of that block in `block_states.nbt` (`default_block_states`).
- **Block palette (`block_palette`)**: Decodes every block state in `block_states.nbt` (at most `MAX_BLOCK_STATES`) and computes its network hash, so a hash can be resolved to its name and states and back.
- **Maximum stack sizes (`stack_sizes`)**: Reads `data/max_stack_sizes.txt` (`MAX_STACK_SIZES`), which lists every item whose stack holds fewer than 64, rejects unknown items, duplicates, and sizes outside 1 to 64, and lets an explicit `minecraft:max_stack_size` component in the item registry take precedence.
- **Equipment slots (`equipment_slots`)**: Reads `data/equipment_slots.txt` (`EQUIPMENT_SLOTS`), which assigns each wearable item to `head`, `chest`, `legs`, or `feet` and lists the items allowed in the offhand, rejecting unknown items, unknown slots, and duplicates.
- **Voxel shapes (`voxel_shapes`)**: Decodes the shapes the client receives at spawn and their name map. They are not tied to blocks.
- **Collision shapes (`collision_shapes`)**: Reads `data/collision_shapes.nbt` (`COLLISION_SHAPES_NBT`), which assigns one of 287 lists of boxes to every block state. The table carries a hash of the palette it was made for, so one that does not match `block_states.nbt` is a `PaletteMismatch` instead of wrong shapes. Boxes can leave the cube of their block: a fence is 1.5 blocks tall. Blocks the game shifts by a position-dependent offset, such as bamboo, have the box without the offset.
- **Biomes (`biome_definitions`)**: Decodes the name, climate, map colour, and tags of the 90 vanilla biomes the client is told about at spawn.
- **Block upgrades (`BLOCK_UPGRADES_NBT`)**: The changes the game made to the names and properties of blocks in every version, for `xo-world` `BlockUpgrades::decode` to read.
- **Item upgrades (`item_upgrades`)**: The items the game renamed or split in every version, so an item stored by an older game can be recognised.
- **Armour (`armour_table`)**: Reads `data/armour.txt` (`ARMOUR`) into an `ArmourTable`, rejecting unknown items, duplicates, and numbers out of range.
- **Mining (`mining_table`)**: Reads three tables into a `MiningTable`. `data/block_mining.txt` (`BLOCK_MINING`) has the hardness of every block that can be broken, whether it needs its tool to drop anything, that tool and its lowest tier, and the tools with a speed of their own. `data/tools.txt` (`TOOLS`) has the kind, tier, speed, durability, and attack damage of each tool, counting the damage of the bare hand. `data/block_drops.txt` (`BLOCK_DROPS`) lists only the blocks that do not simply drop themselves. A block missing from the first table is unbreakable. Unknown blocks and items, block properties with a value no state has, duplicates, and numbers out of range are errors at startup.
- **Catalog (`load`)**: Builds an immutable `SpawnCatalog` once at startup that connections share through `Arc` without locks.

Every source is decoded with the depth, tag, and byte budgets of `xo-nbt`, and mistyped or out-of-range fields are reported as `VanillaError`.

## Sources

Copied from Dragonfly (`https://github.com/df-mc/dragonfly`) at commit `c57ad881c65cfb68e23b572e58c9f72b4a8db106`, which targets gophertunnel `v1.64.0`. Dragonfly is distributed under the MIT License, included as `data/LICENSE-dragonfly`.

| File | Origin | SHA-256 |
|---|---|---|
| `data/vanilla_items.nbt` | `server/world/vanilla_items.nbt` | `266ebcc21dc1a211e60ebff442edd76d194fa9ac51a4fce3ad937959d01905d0` |
| `data/creative_items.nbt` | `server/item/creative/creative_items.nbt` | `3b237f08287e8c0a15cc3ba6e3ae929f118463ab16bbe404594942ae96196e5b` |
| `data/voxel_shapes.nbt` | `server/world/voxel_shapes.nbt` | `481f8e36f0eed573e929333fc8a209ae5235493cab9fdee1d9dca6ceb51d0afb` |
| `data/block_states.nbt` | `server/world/block_states.nbt` | `51dd86845922794a3973aeed9b84a88be596b048255757dd9f880112aac9c9d6` |

`data/max_stack_sizes.txt` (SHA-256 `597edd3c7012848c934b3a9987ce542e117970ef28d5bead95ff68b0fa180db8`) lists facts, not code. Its values were taken from the `maxStackSize` field of `src/MiNET/MiNET.BdsExtract/Data/items-runtime.json` in MiNET (`https://github.com/NiclasOlofsson/MiNET`, commit `096d724a667a58ffe974b8397ce9ca109b630e16`), which was read from the Bedrock Dedicated Server `1.26.60.30`. That field holds the base value of each item, so the entries the game overrides at runtime were corrected: `minecraft:bucket` holds 16, every filled bucket holds 1, `minecraft:cake` holds 1, and `minecraft:armor_stand` holds 16. `minecraft:music_disc_flurry`, added in `1.26.70`, holds 1 like every other music disc.

`data/equipment_slots.txt` (SHA-256 `618ee87f001467c8e4563c5ea6994a956452893d402e13428173afb69ba296b7`) lists facts, not code, taken from the same MiNET file: the 30 items with an `armorMaterial` field, with the slot given by their name (`minecraft:elytra` uses the chest), and the 8 items whose `allowOffhand` field is true. That file does not mark the blocks worn on the head, so `minecraft:carved_pumpkin` and the seven mob heads were added following the armour inventory rules of PocketMine-MP and Dragonfly.

`data/collision_shapes.nbt` (SHA-256 `f67fb5f50c8998f2c065665de4ea59b551435aea232f9ad85c94a6e88434b7ad`) is a conversion of the `geometry.collision.boxes` field of `server/src/main/resources/data/blocks.json` in Cloudburst (`https://github.com/CloudburstMC/Cloudburst`, commit `07927599a7c4edf97ecd98be9a238233d244b012`). Equal shapes are stored once, the blocks are ordered by their network hash, and everything else in that file was left out. The directory of that file is distributed under the Apache License 2.0, included as `data/LICENSE-cloudburst`; the rest of Cloudburst uses another license and nothing was taken from it.

`data/block_mining.txt` (SHA-256 `5753284b4515a6cbacba2e7bb267b95154e005b78d72169575dfaa0ad0526b7a`) takes the hardness and the need for a tool from the `hardness` and `requiresCorrectToolForDrops` fields of the same `blocks.json` of Cloudburst, under the same license. The tool and tier of each block were written for this crate and compared with the `is_*_item_destructible` and `*_tier_destructible` tags the Bedrock Dedicated Server gives to the 1,479 blocks it shares with MiNET's extraction.

`data/block_drops.txt` (SHA-256 `6b7b1886246235153c81b147b4d9bc689d47f784bca94e8b7047dec293a0e31a`) and `data/tools.txt` (SHA-256 `6a8466342ac97267e421d98600ae598db1faa2dc146ca3d16b46c16e9151132e`) were written for this crate and list facts, not code. The attack damage of the swords, axes, pickaxes, and shovels is the same in PocketMine-MP and Dragonfly.

`data/armour.txt` (SHA-256 `360af227d69bb3afceed2e49179a80d5bdb2662a098bdd899af499bd564d44ce`) was written for this crate and lists the defence points, the durability, and the percentage of knockback that each piece of armour resists, compared with `server/item` in Dragonfly.

Each line of `data/block_drops.txt` is one case of a block, and the first case whose conditions hold is used. The conditions are `silk`, `shears`, `silk/shears`, `pickaxe`, `property=value`, and `%` with a chance in percent, or `-` for none; several are joined with commas. An item is written `name:count:chance`. A count is `2`, `2-5`, `2-5*` when Fortune multiplies it, `2-4+4` when each level of Fortune adds one to the maximum up to 4, or `3b57.14` for three attempts of 57.14 percent where each level adds one attempt. A chance with several values has one for each level of Fortune.

`data/biome_definitions.nbt` (SHA-256 `5965c0138a4d353f8f0e5b363b34bd6ecbbb351a4d0adb09f6fb154eed09fbc7`) is a conversion of `stripped_biome_definitions.json` from the same directory of Cloudburst, under the same license. The fields the packet does not carry were left out.

`data/block_upgrades.nbt` (SHA-256 `ea0a51f11a7fc10eda265d803487b2e4855181d46edb9598b84805685c02fcac`) is a conversion of the 34 files in `nbt_upgrade_schema/` of BedrockBlockUpgradeSchema (`https://github.com/pmmp/BedrockBlockUpgradeSchema`), which the PocketMine-MP project releases under CC0 1.0. The rules are grouped by block and the shared lists of values are written in full; the order of the files is kept.

`data/item_upgrades.nbt` (SHA-256 `f11a832f02a9dee04654271771824bfd836ee19487bc9711fc6d35433ba2812d`) is a conversion of the 27 files in `id_meta_upgrade_schema/` of BedrockItemUpgradeSchema (`https://github.com/pmmp/BedrockItemUpgradeSchema`), which the PocketMine-MP project releases under CC0 1.0. The order of the files is kept.
