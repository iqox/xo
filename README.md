# xo

[![CI](https://github.com/iqox/xo/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/iqox/xo/actions/workflows/ci.yml)

`xo` is a minimal, fast Minecraft: Bedrock Edition server foundation written from scratch in Rust.

Rather than forcing every server to carry the weight of full vanilla gameplay out of the box, `xo` gives developers and communities a clean, complete base they can understand, control, and shape into their own custom servers.

## Why xo Exists

Every year, creative Minecraft servers and passionate communities shut down. Most of them do not close because they ran out of ideas or players — they close because hardware is expensive, and heavy server software demands far more memory and processing power than it should.

`xo` is built from the ground up to change that equation. By writing every component cleanly in Rust with strict attention to memory, speed, and simplicity, a server can handle far more players and ideas on a fraction of the hardware. Better engineering directly means lower hosting bills, longer-lived communities, and a fair chance for anyone with a good idea to keep their world online.

## Free and Open Source, Forever

This project is not driven by money. Nothing is being sold here, and there is no profit motive behind building `xo`.

`xo` is released under the MIT License and will remain free and open source forever. The goal is straightforward and ambitious: to craft a server software that is simple to read, complete at its core, effortless to build upon, and genuinely fast — built for the community, owned by the community.

## Guiding Principles

- **Do more with less:** Keep memory use and CPU overhead low so small machines can power ambitious servers.
- **Clarity over complexity:** Keep the codebase clean, modular, and readable so anyone willing to learn can understand how every piece works.
- **Complete foundations, zero bloat:** Provide solid, production-grade networking and core building blocks without locking you into rigid frameworks.
- **Built to last:** Every layer is designed with care from scratch so servers stay stable under real load.

## Status

`xo` is in early development and has no releases yet. It supports Minecraft: Bedrock Edition **1.26.70** (protocol **2259**) only.

**What works**

- Joining with an Xbox account, over NetherNet or RakNet
- A flat world, or the Overworld of an imported Bedrock world
- Several worlds at once, each on its own thread, and players moving between them
- Temporary copies of a world for each match, kept only in memory
- Placing and breaking blocks in creative mode and in survival mode, where each block takes its time, wears the tool, and drops its items
- The creative inventory, armour, and the offhand
- Doors, trapdoors, fence gates, levers, buttons, chests, barrels, shulker boxes, and signs
- Chatting, with limits against spam and forged messages
- Commands with completion, for players, operators, and the console
- Bans and an allowlist that follow the Xbox account
- Seeing other players, their skins, movement, and equipment
- Dropping items, picking them up, and saving them with the world
- Day and night, with the same time for everyone
- Health, armour, fall damage, and combat between players
- Hunger, healing with food, cakes, starvation, and experience
- Effects, such as poison and regeneration, from golden apples, potions, milk, and bad food
- Bows, crossbows, tridents, pearls, splash potions, lingering potions, wind charges, experience bottles, snowballs, and eggs
- Crafting by hand and at the crafting table, furnaces, blast furnaces, and smokers, with the recipes of the game
- Enchanting tables with bookshelves, and anvils that repair, combine, and rename
- Water and lava that flow, buckets, sand that falls, and crops that grow
- Beds, where everyone sleeping skips the night and where players appear after dying
- Item frames, glow item frames, and paintings
- Flat land, or mountains, forests, deserts, snow, and seas with `generator = "terrain"`
- Fireballs, explosions, floating texts, and the weather, for the modules that use them
- Modules in Rust that change the rules, react to what players do, and add commands, timers, protected zones, menus, forms, scoreboards, and players controlled by code
- Coins, records, and top lists that modules save apart from the worlds, and halls: parts of a module that live once for the whole server
- Saving the world and the players every 30 seconds and on shutdown
- Backups of every world while the server runs
- A log file for each day, and `status` with the memory in use and the speed of each world

**What does not exist yet**

- Experience orbs
- The Nether and the End
- Vehicles, armour stands, and other entities

**What `xo` will not have**

- Mobs with artificial intelligence
- Redstone

`xo` has been tested mainly on Windows, with few players, and by clients on the same computer. Do not run it as a public server yet.

## Guides

Short pages in simple English:

- [Starting a server](docs/starting.md): download, source, or Docker
- [Settings](docs/settings.md)
- [Worlds and copies](docs/worlds.md)
- [Operators and commands](docs/commands.md)
- [Plugins](docs/plugins.md): the new and simplest way to add something to a server
- [Your first module](docs/first-module.md)
- [Publishing a module](docs/publishing.md)
- [Writing a module](docs/modules.md): everything a module can do
- [Common problems](docs/problems.md)

## Getting Started

You need [Git](https://git-scm.com) and [Rust](https://rustup.rs) 1.100 or newer, with a C compiler: the Visual Studio C++ Build Tools on Windows, or `gcc` or `clang` on Linux.

```sh
git clone https://github.com/iqox/xo
cd xo
cargo run --release
```

The first build takes several minutes. The server needs an internet connection for players to join, because it downloads the keys that verify Xbox accounts; without one it starts and tries again every minute. It is ready when it prints `nethernet signaling listening`.

In Minecraft, add a server with the address of the computer and port `19132`, or the one you set in `xo.toml`. Press `Ctrl+C` in the terminal to save the world and stop. Closing the window, logging off, and turning off the computer also save it, as do `SIGTERM` and `SIGHUP` on Linux. Windows allows about five seconds after the window is closed.

The server listens on port `19132`, both TCP and UDP. NetherNet also opens a UDP port for each player, chosen by the operating system, so a firewall that only allows `19132` blocks those connections.

### Files

The server creates these files in the folder you run it from:

| File | Contents |
| --- | --- |
| `xo.toml` | The settings. It is created once and never overwritten. |
| `access.toml` | The operators, the banned players, and the allowlist. It is created with the first change. |
| `data.redb` | What the modules save, such as coins. It is empty without modules that use it. |
| `world.redb` | The world and its players. Do not copy it while the server runs, use `backup now`. |
| `worlds` | The other worlds, one file for each. The players are always in the main one. |
| `config` | The options of the modules, one file for each. Edit them and type `reload`. |
| `plugins` | The plugins in use, one `.wasm` file for each. Change them and type `reload`. |
| `modules.toml` | The modules in use. |
| `backups` | The copies of the worlds, one folder for each backup. |
| `logs` | What the terminal shows, one file for each day in UTC. The last 14 days are kept. They hold names and addresses of players, so do not publish them. |
| `nethernet_identity.key` | The private key that identifies the server. Never share it. |

### Commands and Operators

Type commands in the terminal of the server, without `/`. To make a connected player an operator:

```text
op "Player Name"
```

Operators are kept by Xbox account in `access.toml`, so changing name does not affect them. Type `help` to see every command, such as `gamemode`, `give`, `enchant`, `fill`, `setworldspawn`, `title`, `time`, and `weather`, and `stop` to save the world and stop. Use `ban "Player Name" reason` and `unban` to keep a player out, and `allowlist on` with `allowlist add` to admit only the players you choose. If `xbox_auth` is `false`, bans and the allowlist are not available, and only the terminal can run operator commands, because names are not verified.

### Several Worlds

An operator, or the terminal without the `/`, can open more worlds while the server runs:

| Command | Effect |
| --- | --- |
| `/world list` | Shows the open worlds and their players |
| `/world create <name>` | Makes a flat world in the folder `worlds` |
| `/world tp <name> [player]` | Sends you, or another player, to a world |
| `/world unload <name>` | Saves and closes a world, and sends its players to the main one |
| `/world load <name>` | Opens a world that was closed |

A name such as `arena#3` is a temporary copy of `arena`, opened by a module: it can be visited and unloaded, but never loaded or saved. Unloading a world leaves its copies open. The main world is called `main`. Players keep their items when they change world, and return to the one they left when they join again. The worlds of the folder are opened every time the server starts.

### Backups

While it runs, the server copies every world, `data.redb`, `access.toml`, and the settings (`xo.toml`, `modules.toml`, and the `.toml` files of `config`) into a new folder of `backups` every six hours, and keeps the last ten copies. Change both numbers in the `[backups]` part of `xo.toml`. Type `backup now` to make one at once, for example before trying a new module.

The game does not stop meanwhile. The players and the main world are always of the same moment; the other worlds are copied a few moments apart. Each folder is named with its date and hour in UTC, as in `2026-12-24_18-00-00`, and one ending in `.unfinished` was interrupted and is not complete.

To restore a backup:

1. Stop the server.
2. Move the files `world.redb`, `data.redb`, `access.toml`, and the folder `worlds` of the server to another place.
3. Copy the ones of the backup to where they were. The file `xo-backup.txt` is only a list and is not needed.
4. If you lost your settings too, copy `xo.toml`, `modules.toml`, and the folder `config` of the backup.
5. Start the server.

To restore one world only, replace only its file. The players are in the main one, and what the modules save is in `data.redb`.

Old backups are removed by themselves, but never the last copy of a world that newer backups do not have, nor files that you put there. The key `nethernet_identity.key` and the folders `modules` and `packs` are not copied. The backups are on the same disk as the worlds, so copy them to another computer from time to time.

### Importing a World

`xo` can copy a Bedrock world saved by Minecraft 1.18 or newer. Close the world in the game first, then pass the folder that contains `level.dat`:

```sh
cargo run --release -- import "path/to/world"
```

The original is only read. The copy becomes the world file named in `xo.toml`, so the command refuses to run if that file already exists. Add a name at the end, as in `import "path/to/world" arena`, to make it one of the other worlds. Blocks that `xo` does not know, such as those of an add-on or a newer game, look like the game's unknown block, stay in the file as they were, and are only broken in creative mode or by a module. Player inventories, mobs, and other dimensions are not used yet, and a world cannot be exported back to the game.

### Settings

Edit `xo.toml` and restart the server, or type `reload` to apply the name, the description, the player limit, the backups, and the logs at once. Modules keep their texts and options in the folder `config`, and `reload` reads them too. The file explains each option: the name and description in the server list, the port, the player limit, Xbox accounts, connections per address, the worlds and their game modes, the view distance, the backups, and the days of logs to keep. The server does not start if an option is misspelled or has a value that is not allowed, and says which one. Set the `RUST_LOG` environment variable to `debug` to see more detail in the log.

### Installing Modules

A module adds a game or a feature to the whole server. To install one, copy its folder into `modules`:

```text
xo/
  modules.toml
  modules/
    xo-bots/
      Cargo.toml
```

Write the name of the folder in `modules.toml`, which is created the first time the server starts, and start the server as always:

```toml
modules = ["xo-bots"]
```

```sh
cargo run --release
```

`xo` builds a server with the modules of the list and starts it. This takes a while the first time and a few seconds later. A folder that is not in the list is not even built, so removing its name is enough to stop using it. To update a module, replace its folder. Restart the server after each change. To update `xo` itself, see [starting a server](docs/starting.md#update-to-a-newer-version).

Modules work in all the worlds, also in those created later. When two modules answer the same thing, the one written first is asked first.

If a module is missing or does not compile, the server does not start, and says which one. A module is a program with full access to your computer, so install only those you trust.

### Making Your Own Server

Games are written in Rust as modules. The [guide](docs/modules.md) starts with a small one, and the folder `examples` has complete modules that are installed like any other module: copy `examples/spleef` into `modules`, write `"spleef"` in `modules.toml`, start the server, and type `/spleef`. `examples/duel` shows combat between two players: type `/duel` in both games. `examples/arsenal` has snowballs, pearls, fireballs, and a bow: type `/arsenal`. `examples/ruby` adds an item and two blocks with their own pictures: look for them in the creative menu.

Modules can be [tested in milliseconds](docs/modules.md#testing-a-module) with simulated players, without opening the game.

## Project Structure

The program starts in [`main.rs`](main.rs), next to the workspace file. Everything else is in `crates/`.

| Crate | Purpose |
| --- | --- |
| [`binary`](crates/binary) | Bounded reading and writing of the basic data types |
| [`nbt`](crates/nbt) | The NBT data format |
| [`raknet`](crates/raknet) | The RakNet transport over UDP |
| [`nethernet`](crates/nethernet) | The NetherNet transport over WebRTC |
| [`protocol`](crates/protocol) | Packets, compression, encryption, and login |
| [`auth`](crates/auth) | The keys that verify Xbox accounts |
| [`world`](crates/world) | Blocks and chunks in memory |
| [`leveldb`](crates/leveldb) | Reading the database of a Bedrock world |
| [`storage`](crates/storage) | Saving the world to disk and importing worlds |
| [`vanilla`](crates/vanilla) | Items, blocks, and other data of the game |
| [`command`](crates/command) | Defining, reading, and completing commands |
| [`player`](crates/player) | Players, inventories, and everything they do in the level |
| [`testing`](crates/testing) | A server with simulated players, to test modules |
| [`config`](crates/config) | The format of the settings and access files |
| [`server`](crates/server) | The server as a library: startup, connections, saving, and shutdown |
| [`launcher`](crates/launcher) | Finding the modules in `modules` and building the server that has them |

## Community

Report bugs and suggest features in [GitHub Issues](https://github.com/iqox/xo/issues). For vulnerabilities, follow the [security policy](SECURITY.md) instead.

Follow development, ask questions, share ideas, or help shape the project by joining our community on [Discord](https://discord.gg/Fqr6gmwGcE).

## License

`xo` is licensed under the [MIT License](LICENSE).
