# Plugins

A plugin is one `.wasm` file in the `plugins/` folder. xo loads every file of
that folder when it starts, and each world runs its own copy of the plugin.

Plugins are new. For now they know players, chat, commands, screens, items and
blocks; what is missing here can still be done with a [module](modules.md).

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
| `click_block` | `player: Player`, `block: Block` | yes |
| `drop_item` | `player: Player`, `item: String` | yes |
| `hurt` | `player: Player`, `attacker: Option<Player>`, `amount: f32` | yes |
| `moved` | `player: Player`, `position: Position` | no |
| `death` | `player: Player`, `killer: Option<Player>` | no |
| `respawn` | `player: Player` | no |

An event that can answer returns an `Answer`: `allow()` or `deny("the reason")`.
In `break_block`, `allow().without_drops()` breaks the block without dropping
items; in other events it acts like `allow()`. Without an answer it is allowed.
Orders given inside these events, such as `player.message`, happen on the next
tick.

`drop_item` gives the short name of the item, such as `"diamond"`. `moved` only
runs when the player enters a different block.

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

## Showing things and playing sounds

- `player.title("Go!")` shows a title on screen. For a subtitle or custom times,
  build `Title::new("Go!").subtitle("Last one wins").times(0, 20, 5)` and call
  `player.show_title(&title)`.
- `player.action_bar("3 left")` shows text above the hotbar.
- `player.sidebar("Spleef", ["Players: 3", "Time: 20"])` shows up to 15 lines on
  the side of the screen, and `player.hide_sidebar()` removes it.
- `player.sound("random.click")` plays a sound to the player.
- `Menu::new("Spleef").text("Players waiting: 3").button("Play", enter).button_with_image("Play", "textures/items/diamond_shovel", enter).button("Not now", |_| {})`
  builds a menu, and `player.show_menu(menu)` shows it. Each button takes a
  function or closure `fn(Player)` or `fn(Player, &mut State)`. A player has one
  open menu at a time, and a menu has up to 64 buttons.

## Game mode, state and items

- `player.set_game_mode(GameMode::Adventure)` changes the mode, and
  `player.game_mode()` returns `Option<GameMode>`.
- `player.keep_state()` saves a player's items, position, health and mode before
  a match, and `player.restore_state()` puts them back.
- `Item::new("diamond_shovel").count(1).named("Snow breaker").unbreakable().enchant("efficiency", 5)`
  builds an item. `player.give("apple")` accepts either an `Item` or a plain name.
- `player.set_item(slot, item)` puts an item in a slot (or clears it with
  `None`), `player.hold(slot)` chooses the hotbar slot, `player.clear_items()`
  empties the inventory, and `player.held_item()` returns `Option<Item>` with
  `name()` and `is("diamond_shovel")`.

## Blocks, positions and worlds

- `fill([x, y, z], [x, y, z], "snow")` and `set_block([x, y, z], "snow")` work
  even in places that are not loaded yet, such as in `start`, loading the chunks
  for the edit and releasing them after. Errors such as positions outside the
  world height or too many kept columns are written once in the server log with
  the name of the plugin.
- `is_main_world()` returns `true` in the main world and `false` in other worlds.
- `Position` can be built from both `[f32; 3]` and `[i32; 3]`, so
  `player.teleport([4, 64, 4])` works directly.
- Unknown item, block, enchantment or sound names do nothing and are written once
  in the server log with the name of the plugin.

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
units of work, about 25 ms, and speak 10,000 times to the server and fill 262,144 blocks; it may use 64 MiB of
memory. When it goes over a limit or panics, xo writes why in the log and starts
it again, without what it remembered. After three failures it stays off until
the server restarts, and the world goes on without it.

`println!` writes to the log of the server.
