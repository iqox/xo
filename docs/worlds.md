# Worlds and Copies

The **main world** is called `main`. Its file is `world.redb`, and it also keeps the players. A new world is flat, unless `xo.toml` names another generator.

## More worlds

Type these in the game as an operator, or in the server window without `/`.

| Command | What it does |
| --- | --- |
| `/world list` | Shows the open worlds and their players |
| `/world create <name>` | Makes a world in the folder `worlds`, flat unless `xo.toml` says otherwise |
| `/world tp <name> [player]` | Sends you, or a player, to a world |
| `/world unload <name>` | Saves and closes a world. Its players go to `main` |
| `/world load <name>` | Opens a closed world |

A name has 1 to 32 characters: small letters `a` to `z`, digits, `-`, and `_`.

Every world in the folder `worlds` opens when the server starts. It uses the game mode of the main world, unless [`xo.toml`](settings.md) says another one.

Players keep their items when they change world. When they join again, they return to the world they left.

## The land of a world

The land is flat unless a world names another generator. xo brings `terrain`, with mountains, seas, forests, deserts, and snow, and a module can bring more. This gives the world `arena` mountains:

```toml
[[worlds]]
name = "arena"
generator = "terrain"
seed = 1234
```

- The world file remembers the name, the seed, and the version of its generator. If you remove the lines from `xo.toml`, the land stays the same.
- If the module is gone, the world does not open, so flat land never appears in the middle of the mountains. Install the module again.
- Only the places that somebody changed are saved. If you write another generator or seed, or the module changes its version, those places stay as they were and everything around them is new, with cliffs at the borders. The server warns you in the log. To undo it, write the old values again.
- To start again with other land, stop the server and move the world file away.

## Copies

A copy is a temporary world for one match, for example `arena#3`. A module makes it from the world `arena`, so every match starts with a clean map. A copy has the generator and the seed of its world, and lives only in memory: it is never saved.

You can visit a copy with `/world tp arena#3` and close it with `/world unload arena#3`. The limit is `max_copies` in `xo.toml`. To make copies in your own game, read [Writing a Module](modules.md).

## Import a Minecraft world

You can copy a world saved by Minecraft 1.18 or newer. Close the world in the game, stop the server, and give the folder that has `level.dat`:

```sh
cargo run --release -- import "path/to/world"
```

With a downloaded server, type `xo import "path/to/world"` (`./xo` on Linux).

The original is not changed. The copy becomes the main world, so the command stops if that world file already exists. Add a name at the end to import it as another world:

```sh
cargo run --release -- import "path/to/world" arena
```

Player inventories, mobs, the Nether, and the End are not imported. A world cannot be exported back to the game.
