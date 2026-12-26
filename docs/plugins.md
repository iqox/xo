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

Copy `examples/welcome`, point its `xo` dependency to `crates/plugin`, and write
functions in `src/lib.rs`:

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

Build it and copy the result:

```
cargo build --release --target wasm32-wasip1
```

The file is `target/wasm32-wasip1/release/<name>.wasm`. Put it in `plugins/` and
start the server.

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
and completes them for the player.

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

## Limits

A plugin cannot open files or the network. In each tick it may use 50 million
units of work, about 25 ms, and speak 10,000 times to the server; it may use 64 MiB of
memory. When it goes over a limit or panics, xo writes why in the log and starts
it again, without what it remembered. After three failures it stays off until
the server restarts, and the world goes on without it.

`println!` writes to the log of the server.
