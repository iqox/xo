# Operators and Commands

## Make yourself an operator

1. Join the server.
2. In the server window type `op` and your name, without `/`:

```text
op "Player Name"
```

Use quotes if the name has spaces. The player must be connected. The server remembers the Xbox account, so a new name keeps the permission. This needs `xbox_auth = true`.

In the game, commands start with `/`. In the server window, they do not. `help` lists what you can use.

## Commands for everyone

| Command | What it does |
| --- | --- |
| `help [command]` | Lists the commands |
| `list` | Shows the players |
| `ping [player]` | Shows the network delay |
| `tell <player> <message>` | Sends a private message (also `msg`, `w`) |

## Commands for operators

| Command | What it does |
| --- | --- |
| `gamemode <mode> [player]` | `survival`, `creative`, `adventure`, or `spectator` |
| `give <player> <item> [amount]` | Gives an item |
| `tp <place or player>` | Moves you. `tp <player> <place or player>` moves someone else |
| `time set <value>` | Also `time set day`, `noon`, `sunset`, `night`, `midnight`, `sunrise` |
| `time add <value>`, `time query <daytime, day, or gametime>` | Adds to the time, or tells it |
| `weather <clear, rain, or thunder>` | Changes the weather |
| `effect <player> <effect> [seconds] [level]` | Gives an effect. `effect <player> clear` removes all |
| `clear [player]` | Removes all items |
| `kill [player]` | Kills a player |
| `say <message>` | Message to everyone |
| `kick <player> [reason]` | Disconnects a player |
| `ban <player> [reason]`, `unban <player>`, `banlist` | Keeps players out |
| `allowlist on`, `off`, `list` | Only listed players and operators can join while it is on |
| `allowlist add <player>`, `allowlist remove <player>` | Changes the list |
| `op <player>`, `deop <player>` | Gives or takes the operator permission |
| `world ...` | See [worlds and copies](worlds.md) |
| `backup now` | Copies every world and the data of the modules into the folder `backups` |
| `status` | Shows the memory in use, and the players and speed of each world. A healthy world runs at 20 ticks per second |
| `reload` | Reads `xo.toml` and the [options of the modules](modules.md#texts-and-options) again. The name, the description, the player limit, the backups, the logs, and what the modules read change at once |
| `stop` | Saves and stops the server |

[Modules](first-module.md) can add more commands.
