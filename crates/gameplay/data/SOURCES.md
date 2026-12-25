# Sources of the Recipes

`recipes.txt` (SHA-256 `d6469a797426325ed9fb0ed84f246059d4fc6803c68b6ab8df32f01cc3ff44c3`) is a conversion of `server/src/main/resources/data/recipes.json` in Cloudburst (`https://github.com/CloudburstMC/Cloudburst`, commit `07927599a7c4edf97ecd98be9a238233d244b012`), changed to one recipe on each line. The directory of that file is distributed under the Apache License 2.0, included as `LICENSE-cloudburst`; the rest of Cloudburst uses another license and nothing was taken from it. Only the shaped and shapeless recipes of the crafting table are here. These were left out: the recipes that keep the data of an item (dyed shulker boxes, bundles, and harnesses), the 41 firework stars and rockets, the recipes the game computes (maps, books, banner patterns, and repairs), and those of other blocks.

`tags.txt` (SHA-256 `f45764da72d7af359dfa9981c9a3fcb96dabcc8272c989f071b717a1870d43fd`) holds the item tags those recipes use, taken from `server/item/recipe/item_tags.json` in Dragonfly (`https://github.com/df-mc/dragonfly`, commit `c57ad881c65cfb68e23b572e58c9f72b4a8db106`), distributed under the MIT License, included as `LICENSE-dragonfly`.

A line of `recipes.txt` is the name, the priority, the size (`any` when the order does not matter), the ingredients, `>`, and the results with their count. `-` is an empty place, `#` starts a tag, and `=` gives the number of an item that has several. The hashes are of the files with Unix line endings.

`smelting.txt` (SHA-256 `eb7a1de974dd30de345114a672e3344f0b293ed9676fd30a340143680008c068`) is a conversion of the furnace, blast furnace, and smoker entries of `server/src/main/resources/data/recipes.json` in Cloudburst (`https://github.com/CloudburstMC/Cloudburst`, commit `07927599a7c4edf97ecd98be9a238233d244b012`), changed to one recipe on each line. The directory of that file is distributed under the Apache License 2.0, included as `LICENSE-cloudburst`; the rest of Cloudburst uses another license and nothing was taken from it. The recipe of charcoal, which accepts any wood, was written once for each kind.

`fuels.txt` (SHA-256 `e3a5d585a1a81322a38f8617b5a17032c6224a0591706bdc65a27f6755f32576`) lists the ticks each fuel burns in a furnace, from the values in the Go code of Dragonfly (`https://github.com/df-mc/dragonfly`, commit `c57ad881c65cfb68e23b572e58c9f72b4a8db106`), distributed under the MIT License, included as `LICENSE-dragonfly`.

`experience.txt` (SHA-256 `d85e6456d6a4f7de162dee65b5484268a19d307b8e171ddf7e27616f4356d624`) lists the points that each smelted item gives, from the values in the Go code of the same commit of Dragonfly. Dragonfly does not smelt green dye, leaf litter, popped chorus fruit, resin bricks, or smooth basalt: they have 0.1 here, the usual value of the others.

A line of `smelting.txt` is the block, the name, the ingredient, `>`, and the result with its count; `=` gives the number of an item that has several. The hashes are of the files with Unix line endings.

The power each enchantment needs, its rarity, how easily each material is enchanted, and the way the enchanting table and the anvil count levels, in `src/enchanting.rs` and `src/anvils.rs`, were compared with the Go code of the same commit of Dragonfly, distributed under the MIT License, included as `LICENSE-dragonfly`.
