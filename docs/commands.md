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
| `help [command]` | Lists the commands you can use, or explains one. Also `?` |
| `list` | Shows the players |
| `ping [player]` | Shows the network delay |
| `tell <player> <message>` | Sends a private message (also `msg`, `w`) |

## Commands for operators

| Command | What it does |
| --- | --- |
| `gamemode <mode> [player]` | `survival`, `creative`, `adventure`, or `spectator` |
| `give <player> <item> [amount]` | Gives an item |
| `enchant <player> <enchantment> [level]` | Enchants the item in the hand of a player |
| `tp <place or player>` | Moves you. `tp <player> <place or player>` moves someone else |
| `setworldspawn [place]` | Chooses where new players appear |
| `spawnpoint [player] [place]` | Chooses where a player appears after dying |
| `fill <from> <to> <block>` | Fills a zone of up to 32,768 blocks. Add `replace`, `keep`, `hollow`, or `outline`, or `replace <block>` to change only that block |
| `time set <value>` | Also `time set day`, `noon`, `sunset`, `night`, `midnight`, `sunrise` |
| `time add <value>`, `time query <daytime, day, or gametime>` | Adds to the time, or tells it |
| `weather <clear, rain, or thunder>` | Changes the weather |
| `effect <player> <effect> [seconds] [amplifier]` | Gives an effect. `0` is the first level and `1` the second. `effect <player> clear` removes all |
| `clear [player]` | Removes all items |
| `kill [player]` | Kills a player |
| `say <message>` | Message to everyone |
| `title <player> <title, subtitle, or actionbar> <text>` | Shows a big text. `title <player> clear` removes it |
| `playsound <sound> [player]` | Plays a sound |
| `kick <player> [reason]` | Disconnects a player |
| `ban <player> [reason]`, `unban <player>`, `banlist` | Keeps players out |
| `allowlist on`, `off`, `list` | Only listed players and operators can join while it is on |
| `allowlist add <player>`, `allowlist remove <player>` | Changes the list |
| `op <player>`, `deop <player>` | Gives or takes the operator permission |
| `world ...` | See [worlds and copies](worlds.md) |
| `backup now` | Copies every world, the data of the modules, and the settings into the folder `backups` |
| `status` | Shows the memory in use, and the players and speed of each world. A healthy world runs at 20 ticks per second |
| `reload` | Reads `xo.toml` and the [options of the modules](modules.md#texts-and-options) again. The name, the description, the player limit, the backups, the logs, and what the modules read change at once |
| `stop` | Saves and stops the server |

A place is three numbers: `10 64 -5`. `~` counts from where you are, as in `~ ~5 ~` for 5 blocks up. A player is a name, `@s` for yourself, or `@a` for everyone.

There are two permissions, everyone and operators. To give some players only part of the commands, use a [module](modules.md#commands).

[Modules](first-module.md) can add more commands.
