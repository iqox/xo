# xo-command

Defines the commands of a server, reads what a player types, and describes the commands to the client so that it can complete them. It knows nothing about the level, and it never runs a command.

## Features

- **Definitions (`Command`)**: A name, aliases, a description, the `Access` it needs, and one or more ways to call it (`overloads`). Each way is a list of `Parameter` values with a kind: a bounded integer, a player, a position, an item, one of several choices, one word, or the rest of the line.
- **One source**: `CommandSet::parse` and `CommandSet::available` read the same definitions, so what the client completes is what the server accepts.
- **Validation (`CommandSet::new`)**: Rejects repeated or invalid names, commands without overloads, required parameters after optional ones, and parameters after free text. Names are lowercase because the client does not accept uppercase letters.
- **Reading (`CommandSet::parse`)**: Accepts names with spaces between double quotes, with `\"` for a quote. A player is a name, `@s` for the caller, or `@a` for everyone. A coordinate may be relative with `~`, and a whole `x` or `z` means the centre of the block. Numbers that are not finite are rejected.
- **Errors (`CommandError`)**: Carry the values that the messages of the game need: the text around the unexpected word, or the limit of a number. With several overloads, the error is the one that read furthest.
- **Access**: A command that the caller may not use gives the same `Unknown` error as one that does not exist, and it is left out of the list for the client.

## Limits

- Selectors other than `@s` and `@a`, and positions relative to the view (`^`), are not supported.

## Example

```rust
use xo_command::{Access, Command, CommandSet, Parameter, ParameterKind};

let commands = CommandSet::new(vec![Command {
    name: "heal",
    aliases: &[],
    description: "Heals a player",
    access: Access::Operator,
    overloads: vec![vec![Parameter::optional("player", ParameterKind::Player)]],
}])?;
let call = commands.parse("/heal \"Some Player\"", Access::Operator)?;
```
