# Plugins

A plugin is one `.wasm` file in the `plugins/` folder. xo loads every file of
that folder when it starts, and each world runs its own copy of the plugin.

Plugins are new. For now they know players, chat, commands and blocks; what is
missing here can still be done with a [module](modules.md).

## Your first plugin

You need Rust and its WebAssembly target:

```
rustup target add wasm32-wasip1
```

In the folder of the server:

```
xo new greeter
```

It creates the folder `greeter` with a plugin that works. Change
`greeter/src/lib.rs`, build it, and write `reload` in the server:

```
xo build greeter
```

With the source code of xo, write `cargo run -- new greeter` and `cargo run --
build greeter` instead.

A plugin is made of functions:

```rust
use xo::*;

#[event]
fn join(player: Player) {
    player.message("Welcome!");
}

#[event]
fn break_block(player: Player, block: Block) -> Answer {
    if block.is("bedrock") {
        return deny("You cannot break that");
    }
    allow()
}

#[command("Heals you")]
fn heal(player: Player, amount: Option<u8>) {
    player.heal(amount.unwrap_or(20));
    after(seconds(3), move || player.message("Feeling better?"));
}
```

## Reload

`reload` reads the `plugins/` folder again. It opens the new files, closes the
ones that are gone and restarts the ones that changed; the others keep what they
remember. A restarted plugin receives `start`, not a `join` for each player who
was already inside: use `players()` there. If a file is wrong, nothing changes
and the answer says why.

## Events

The name of the function says which event it wants. Write only the parameters
that you need.

| Event | Parameters | Can answer |
|---|---|---|
| `start` | | no |
| `join` | `player: Player` | no |
| `leave` | `player: Player`, `name: String` | no |
| `chat` | `player: Player`, `message: String` | yes |
| `break_block` | `player: Player`, `block: Block` | yes |
| `place_block` | `player: Player`, `block: Block` | yes |

An event that can answer returns an `Answer`: `allow()` or `deny("the reason")`.
Without an answer it is allowed. Orders given inside these three events, such as
`player.message`, happen on the next tick.

## Commands

The parameters of the function are the arguments of the command. xo checks them
and completes them for the player. The function `go_home` is the command `/go-home`.

| Type | The player writes |
|---|---|
| `u8`, `u16`, `u32`, `i32` | a whole number that fits |
| `f32` | a number |
| `Player` | the name of a player |
| `String` | a word |
| `Option<..>` | any of these, or nothing |

When the first parameter is a `Player`, it is who typed the command. Return a
text to answer, or a `Result` to answer with an error. `#[command("Heals you",
operator)]` keeps the command for operators.

## Timers

`after(seconds(3), || ..)` runs once and `every(seconds(1), || ..)` repeats. Both
return a `Timer` with `cancel()`.

## Remembering things

Write a struct with `Default` and ask for it with `&mut`. xo keeps it while the
plugin is open and hands it to any event, command or timer that asks:

```rust
#[derive(Default)]
struct Match {
    players: Vec<Player>,
}

#[command("Joins the next match")]
fn play(player: Player, game: &mut Match) {
    game.players.push(player);
}

#[event]
fn leave(player: Player, game: &mut Match) {
    game.players.retain(|other| *other != player);
}
```

A function can ask for one struct. Each world has its own, and it is lost when
the server stops or the plugin changes. `examples/countdown` uses one with a
timer.

## Limits

A plugin cannot open files or the network. In each tick it may use 50 million
units of work, about 25 ms, and speak 10,000 times to the server; it may use 64 MiB of
memory. When it goes over a limit or panics, xo writes why in the log and starts
it again, without what it remembered. After three failures it stays off until
the server restarts, and the world goes on without it.

`println!` writes to the log of the server.
