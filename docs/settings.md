# Settings

The settings are in `xo.toml`, in the folder where you start the server. The server creates the file the first time and never changes it after that.

Stop the server, edit the file, and start it again. If an option is misspelled or has a wrong value, the server does not start and tells you which one. A missing option uses the default.

`name`, `description`, `max_players`, `[backups]`, and `[logs]` can change without a restart: save the file and type `reload`. If the file has a mistake, nothing changes and the server says where it is.

## [server]

| Option | Default | Meaning |
| --- | --- | --- |
| `name` | `"A xo server"` | Name in the server list, 1 to 64 characters |
| `description` | the address of the project | Second line, up to 64 characters |
| `port` | `19132` | Port, used for TCP and UDP |
| `public_address` | `""` | Public IPv4 or IPv6 address that your router forwards here, or empty |
| `peer_ports` | `""` | Small UDP port range for NetherNet players, up to 1024 ports, such as `"20000-20099"`, or empty for any free port |
| `max_players` | `20` | Players at the same time, 1 to 256 |
| `xbox_auth` | `true` | Only players with an Xbox account can join |
| `lan` | `true` | Show the server in the LAN list on UDP port 7551 |
| `max_connections_per_address` | `8` | Connections from one IP address, 1 to 256 |
| `max_copies` | `128` | Temporary world copies at the same time, 0 to 512 |

Keep `xbox_auth = true`. With `false` anyone can join under any name, and there are no operators, bans, or allowlist in the game.

## [world]

| Option | Default | Meaning |
| --- | --- | --- |
| `file` | `"world.redb"` | File with the main world and the players. Write folders with `/` |
| `game_mode` | `"creative"` | `"creative"`, `"survival"`, `"adventure"`, or `"spectator"` |
| `generator` | the one the world had, or `"flat"` | What makes the land nobody has changed yet: `"flat"`, or a name that a [module](modules.md#land-of-your-own) brings |
| `seed` | the one the world had, or `0` | Whole number that decides the shape of the land. `"flat"` does not use it |

The server does not start if no module brings that generator. See [the land of a world](worlds.md#the-land-of-a-world) before you change it in a world you already use.

## [[worlds]]

One block for each extra world that needs its own file, game mode, or land. A world without `generator` does not take the one of the main world. See [worlds and copies](worlds.md).

```toml
[[worlds]]
name = "arena"
file = "worlds/arena.redb"
game_mode = "survival"
generator = "terrain"
seed = 1234
```

## [gameplay]

Parts of the game that come with the server. All of them are on. `false` turns one off in every world.

| Option | What it does |
| --- | --- |
| `combat` | Falls, the void, and other players hurt |
| `projectiles` | Bows, crossbows, tridents, pearls, and splash potions |
| `hunger` | Running and jumping tire, food feeds, and a full bar heals |
| `hazards` | Lava, fire, cactus, drowning, and being buried hurt |
| `meals` | Golden apples, potions, milk, and bad food give or take away effects |
| `experience` | Ores, furnaces, and beaten players give experience |
| `crafting` | Recipes of the game, by hand and at the crafting table |
| `furnaces` | Furnaces, blast furnaces, and smokers cook |
| `enchanting` | The enchanting table offers enchantments for levels and lapis lazuli |
| `anvils` | Anvils repair, combine, and rename, and they wear out |
| `liquids` | Water and lava flow, and buckets work |
| `gravity` | Sand, gravel, and concrete powder fall |
| `plants` | Hoes till the ground, shovels make paths, axes strip logs, bone meal makes plants grow, water and rain wet farmland and landing on it ruins it, crops need light, leaves without a tree wither, and crops, trees, melons, pumpkins, berries, nether wart, sugar cane, and cactus grow |
| `beds` | Sleeping skips the night and sets where a player appears after dying |
| `frames` | Item frames and glow item frames show an item, turn it, and give it back |
| `paintings` | Paintings hang on walls and break when hit |

Levels come from `experience`. Without it, only creative players can use the enchanting table and the anvil, unless a module gives levels.

## [view]

| Option | Default | Meaning |
| --- | --- | --- |
| `max_chunk_radius` | `8` | How far players see, in chunks, 4 to 12. More uses more memory and network |

## [backups]

| Option | Default | Meaning |
| --- | --- | --- |
| `interval` | `360` | Minutes between automatic copies of every world and the settings, up to 10080. `0` leaves only those made with `/backup now` |
| `keep` | `10` | Backups kept, 1 to 1000 |

The copies go to the folder `backups`.

## [logs]

| Option | Default | Meaning |
| --- | --- | --- |
| `keep` | `14` | Days kept in the folder `logs`, up to 1000. `0` writes no files |

There is one file for each day, in UTC. The files hold names and addresses of players: read them before you send them to someone.

## [panel]

| Option | Default | Meaning |
| --- | --- | --- |
| `port` | `19190` | Port of the health panel. `0` turns it off |

Open `http://localhost:19190` in a browser of the same computer. The page shows the players, the slowest tick, the memory, and every world, with the last hour in two charts. It only reads, and it never shows names or addresses of players. No other computer can open it: for a rented server, use `ssh -L 19190:localhost:19190 user@server` and open the same address at home. If another program uses the port, the server starts without the panel.

## [packs]

Put resource packs, as `.mcpack` or `.zip` files, in a folder named `packs`. Up to 16 packs, 64 MiB each and 256 MiB together. Without packs, players notice nothing.

| Option | Default | Meaning |
| --- | --- | --- |
| `required` | `false` | A player who does not accept the packs cannot join |
| `order` | `[]` | File names in the order they are applied. The others go after them |

Players download from the server at up to 640 KiB per second, so a pack of 10 MiB takes at least 16 seconds. For large packs, give an address:

```toml
[packs.urls]
"base.mcpack" = "https://example.com/base.mcpack"
```

- The same file must also be in the folder `packs`. The files of a pack with an address should be inside a folder of the zip.
- For an encrypted pack, write its key of 32 characters in `base.mcpack.key`, next to the pack. xo does not encrypt packs.
- When you change a pack, raise the `version` in its `manifest.json`. Players keep the old one if the version is the same.
- A damaged pack, or a file that is not a resource pack, stops the start and says why. Folders are not packs: zip them first.

## Other files

| File | Contents |
| --- | --- |
| `access.toml` | Operators, bans, and allowlist. Stop the server before you edit it |
| `modules.toml` | The [modules](first-module.md) in use |
| `config/combat.toml` | How many blocks a player can fall unhurt, and how much each block beyond them hurts. It starts at 4, one more than the game. Type `reload` after changing it |
| `config/<name>.toml` | The texts and options of each module that has them. The server creates the file the first time; edit it and type `reload` |
| `nethernet_identity.key` | The private key of your server. Never share it |

To see more detail in the log, set the environment variable `RUST_LOG` to `debug`.
