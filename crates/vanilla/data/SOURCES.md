# Sources of the Game Data


Copied from Dragonfly (`https://github.com/df-mc/dragonfly`) at commit `c57ad881c65cfb68e23b572e58c9f72b4a8db106`, which targets gophertunnel `v1.64.0`. Dragonfly is distributed under the MIT License, included as `LICENSE-dragonfly`.

| File | Origin | SHA-256 |
|---|---|---|
| `vanilla_items.nbt` | `server/world/vanilla_items.nbt` | `266ebcc21dc1a211e60ebff442edd76d194fa9ac51a4fce3ad937959d01905d0` |
| `creative_items.nbt` | `server/item/creative/creative_items.nbt` | `3b237f08287e8c0a15cc3ba6e3ae929f118463ab16bbe404594942ae96196e5b` |
| `voxel_shapes.nbt` | `server/world/voxel_shapes.nbt` | `481f8e36f0eed573e929333fc8a209ae5235493cab9fdee1d9dca6ceb51d0afb` |
| `block_states.nbt` | `server/world/block_states.nbt` | `51dd86845922794a3973aeed9b84a88be596b048255757dd9f880112aac9c9d6` |

`max_stack_sizes.txt` (SHA-256 `597edd3c7012848c934b3a9987ce542e117970ef28d5bead95ff68b0fa180db8`) lists facts, not code. Its values were taken from the `maxStackSize` field of `src/MiNET/MiNET.BdsExtract/Data/items-runtime.json` in MiNET (`https://github.com/NiclasOlofsson/MiNET`, commit `096d724a667a58ffe974b8397ce9ca109b630e16`), which was read from the Bedrock Dedicated Server `1.26.60.30`. That field holds the base value of each item, so the entries the game overrides at runtime were corrected: `minecraft:bucket` holds 16, every filled bucket holds 1, `minecraft:cake` holds 1, and `minecraft:armor_stand` holds 16. `minecraft:music_disc_flurry`, added in `1.26.70`, holds 1 like every other music disc.

`equipment_slots.txt` (SHA-256 `618ee87f001467c8e4563c5ea6994a956452893d402e13428173afb69ba296b7`) lists facts, not code, taken from the same MiNET file: the 30 items with an `armorMaterial` field, with the slot given by their name (`minecraft:elytra` uses the chest), and the 8 items whose `allowOffhand` field is true. That file does not mark the blocks worn on the head, so `minecraft:carved_pumpkin` and the seven mob heads were added following the armour inventory rules of PocketMine-MP and Dragonfly.

`collision_shapes.nbt` (SHA-256 `f67fb5f50c8998f2c065665de4ea59b551435aea232f9ad85c94a6e88434b7ad`) is a conversion of the `geometry.collision.boxes` field of `server/src/main/resources/data/blocks.json` in Cloudburst (`https://github.com/CloudburstMC/Cloudburst`, commit `07927599a7c4edf97ecd98be9a238233d244b012`). Equal shapes are stored once, the blocks are ordered by their network hash, and everything else in that file was left out. The directory of that file is distributed under the Apache License 2.0, included as `LICENSE-cloudburst`; the rest of Cloudburst uses another license and nothing was taken from it.

`block_mining.txt` (SHA-256 `c2133a08c6c06957306480ffc6ccee0529eed87835e6b0ad3a39a52bde0baef0`) takes the hardness, the need for a tool, and the resistance to explosions (`blast`, when it is not the hardness) from the `hardness`, `requiresCorrectToolForDrops`, and `explosionResistance` fields of the same `blocks.json` of Cloudburst, under the same license. The tool and tier of each block were written for this crate and compared with the `is_*_item_destructible` and `*_tier_destructible` tags the Bedrock Dedicated Server gives to the 1,479 blocks it shares with MiNET's extraction. `minecraft:unknown` is left out on purpose: it stands for a block of a map that xo does not know, so only creative mode and modules remove it.

`block_drops.txt` (SHA-256 `6b7b1886246235153c81b147b4d9bc689d47f784bca94e8b7047dec293a0e31a`) and `tools.txt` (SHA-256 `6a8466342ac97267e421d98600ae598db1faa2dc146ca3d16b46c16e9151132e`) were written for this crate and list facts, not code. The attack damage of the swords, axes, pickaxes, and shovels is the same in PocketMine-MP and Dragonfly.

`armour.txt` (SHA-256 `360af227d69bb3afceed2e49179a80d5bdb2662a098bdd899af499bd564d44ce`) was written for this crate and lists the defence points, the durability, and the percentage of knockback that each piece of armour resists, compared with `server/item` in Dragonfly.

Each line of `block_drops.txt` is one case of a block, and the first case whose conditions hold is used. The conditions are `silk`, `shears`, `silk/shears`, `pickaxe`, `property=value`, and `%` with a chance in percent, or `-` for none; several are joined with commas. An item is written `name:count:chance`. A count is `2`, `2-5`, `2-5*` when Fortune multiplies it, `2-4+4` when each level of Fortune adds one to the maximum up to 4, or `3b57.14` for three attempts of 57.14 percent where each level adds one attempt. A chance with several values has one for each level of Fortune.

`biome_definitions.nbt` (SHA-256 `5965c0138a4d353f8f0e5b363b34bd6ecbbb351a4d0adb09f6fb154eed09fbc7`) is a conversion of `stripped_biome_definitions.json` from the same directory of Cloudburst, under the same license. The fields the packet does not carry were left out.

`block_upgrades.nbt` (SHA-256 `ea0a51f11a7fc10eda265d803487b2e4855181d46edb9598b84805685c02fcac`) is a conversion of the 34 files in `nbt_upgrade_schema/` of BedrockBlockUpgradeSchema (`https://github.com/pmmp/BedrockBlockUpgradeSchema`), which the PocketMine-MP project releases under CC0 1.0. The rules are grouped by block and the shared lists of values are written in full; the order of the files is kept.

`item_upgrades.nbt` (SHA-256 `f11a832f02a9dee04654271771824bfd836ee19487bc9711fc6d35433ba2812d`) is a conversion of the 27 files in `id_meta_upgrade_schema/` of BedrockItemUpgradeSchema (`https://github.com/pmmp/BedrockItemUpgradeSchema`), which the PocketMine-MP project releases under CC0 1.0. The order of the files is kept.
