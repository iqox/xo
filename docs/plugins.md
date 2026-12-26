# Plugins

A plugin is one `.wasm` file in the `plugins/` folder. xo loads every file of
that folder when it starts, and each world runs its own copy of the plugin.

Plugins are new. For now they know players, chat, commands, screens, items and
blocks; what is missing here can still be done with a [module](modules.md).

`examples/spleef-plugin` is a whole minigame in fewer than 200 lines: a menu, a
countdown, an arena, winners, and texts that the owner can edit.
`examples/duel-plugin` is a 1v1 duel in fewer than 160 lines that keeps wins
with `Saved` and shows them in the player list.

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
| `prepare` | | no |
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
| `use_item` | `player: Player`, `item: String` | no |
| `release_item` | `player: Player`, `item: String`, `ticks: u32` | no |
| `consume` | `player: Player`, `item: String` | no |
| `click_player` | `player: Player`, `other: Player` | no |
| `projectile_hit` | `projectile: String`, `thrower: Option<Player>`, `player: Option<Player>`, `block: Option<Block>`, `position: Position`, `velocity: [f32; 3]` | no |
| `tick` | | no |
| `swing` | `player: Player` | no |
| `was_hurt` | `player: Player`, `attacker: Option<Player>`, `amount: f32` | no |
| `dying` | `player: Player`, `killer: Option<Player>` | yes |

`use_item` happens when a player clicks with an item in the hand and the click
did not open or use a block, `release_item`
when they let go of a bow (`ticks` says how long it was held) and `consume` when
they finish eating or drinking. `tick` runs once in each tick of the world for
plugins that write it. `was_hurt` runs after the damage is done, while `hurt` is
asked before.

An event that can answer returns an `Answer`: `allow()` or `deny("the reason")`.
`allow_if(is_right)` allows or refuses without a text. In `break_block`, `allow().without_drops()` breaks the block without dropping
items. In `hurt`, `allow().with_damage(0.5)` sets the damage and `allow().without_critical()` removes the critical hit (both can be used together). In `dying`, `allow().keep_items()` keeps the player's items and `allow().respawn_at([x, y, z])` brings the player back at once at that place. In other events these act like `allow()`. Without an answer it is allowed.
In `chat`, `drop_item`, `hurt` and `dying`, `block_at` gives `None`. Orders given inside these events, such as `player.message`, happen on the next
tick. In events that can answer, `player.take_item` takes nothing and returns
`false`, `player.count_item` gives 0, `player.is_cooling_down` gives `false`,
and `Bot::spawn` gives `None`.

`click_block` runs once for each click on any block. `deny` stops everything that
the click would do: open the block, use it, or place what is in the hand.

`drop_item` gives the short name of the item, such as `"diamond"`. `moved` only
runs when the player enters a different block.

`block.positions()` returns every position that changes, starting with
`block.position()`, or only its own position in `click_block`, `block_at`, and
`projectile_hit`. If a break or placement would change more than 64 positions,
it is refused when a plugin hears that event.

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
text (or `Option`) to answer, or a `Result` to answer with an error. `#[command("Heals you",
operator)]` keeps the command for operators.

## Showing things and playing sounds

- `player.title("Go!")` shows a title on screen. For a subtitle or custom times,
  build `Title::new("Go!").subtitle("Last one wins").times(0, 20, 5)` and call
  `player.show_title(&title)`.
- `player.action_bar("3 left")` shows text above the hotbar.
- `player.sidebar("Spleef", ["Players: 3", "Time: 20"])` shows up to 15 lines on
  the side of the screen, and `player.hide_sidebar()` removes it.
- `player.sound("random.click")` plays a sound to the player.
- `player.show_menu(menu)` shows a menu with up to 64 buttons. Each button runs
  a function of yours, which takes the player and, if it wants, what the plugin
  remembers:

  ```rust
  let menu = Menu::new("Spleef")
      .text("Players waiting: 3")
      .button("Play", enter)
      .button("Not now", |_| {});
  player.show_menu(menu);
  ```

  `button_with_image("Play", "textures/items/diamond_shovel", enter)` adds a
  picture. In a closure write the type: `|player: Player| player.message("Hi")`.
  A new menu replaces the one that is open.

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
- `player.set_armour(Armour::Head, "iron_helmet")` equips `Armour::{Head,
  Chest, Legs, Feet}` (or clears with `None`).
- `player.count_item("arrow")` counts matching items, `player.take_item("arrow",
  1)` takes them and returns `bool`, and `player.cool_down("ender_pearl",
  seconds(3))` / `player.is_cooling_down("ender_pearl")` manage cooldowns.
- `player.add_effect(Effect::Regeneration, 2, seconds(5))` adds an `Effect`,
  `player.clear_effects()` removes all effects, `player.set_food(19)` sets
  food up to 20, and `player.pause_hunger(true)` pauses hunger for that player.
- `player.hurt(4.0)` deals normal damage, `player.push([x, y, z])` pushes the
  player, `player.throw(Projectile::arrow(), 1.5)` throws a `Projectile` (up
  to 64 per tick), `player.set_score(5)` sets the score,
  `player.look_direction()` returns `Option<[f32; 3]>`, and `player.rotation()`
  returns pitch and yaw as `Option<[f32; 2]>`.

## Blocks, positions and worlds

- `fill([x, y, z], [x, y, z], "snow")` and `set_block([x, y, z], "snow")` work
  even in places that are not loaded yet, such as in `start`, loading the chunks
  for the edit and releasing them after. Errors such as positions outside the
  world height or too many kept columns are written once in the server log with
  the name of the plugin.
- `explode(position, power)` breaks blocks and hurts nearby players with power
  between 0 and 10 (up to 8 explosions per tick).
- `set_combat(Combat::new().fall_damage(false).instant_respawn(true).keep_items(true))`
  sets combat rules, `show_health_below_names("text")` shows health below names,
  and `show_scores_in_list("Duels won")` shows scores in the player list.
- `is_main_world()` returns `true` in the main world and `false` in other worlds.
- `Position` can be built from both `[f32; 3]` and `[i32; 3]`, so
  `player.teleport([4, 64, 4])` works directly.
- Unknown item, block, enchantment, effect, projectile or sound names do nothing
  and are written once in the server log with the name of the plugin.

## Bots

A plugin can spawn bots (players that the plugin moves). `Bot::new("Bot").spawn()`
returns `Option<Player>` (or `None` over the world limit or in events that can
answer):

```rust
let bot: Option<Player> = Bot::new("Bot")
    .name_tag("Vantorio")
    .skin(SKIN)
    .at([10.5, 64.0, 0.5])
    .facing(90.0)
    .delay(2)
    .spawn();
```

- `skin` and `slim_skin` take 64 by 64 RGBA pixels (16,384 bytes). Without a
  skin, or with another length, the bot uses the server's default skin.
- `bot.steer(Steering { forward: 1.0, sprint: true, yaw: 90.0, ..Steering::default() })`
  moves and turns the bot, `bot.swing()` makes it swing and attack,
  `bot.remove_bot()` removes it, and `player.is_bot()` tells whether a player
  is a bot.
- A plugin can only steer, swing, and remove the bots that it made, and they
  leave the world when the plugin stops, restarts, or is removed on reload.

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

## Options

To let the owner of the server change values in a file, list them with
`options!`:

```rust
options! {
    "Seconds before a match begins"
    countdown: u32 = 5,
    "What everyone reads when it starts, {player} is the name"
    go: String = "Go!",
    "If the winner gets a prize"
    prize: bool = true,
}

#[event]
fn join(player: Player) {
    player.message(options().go.replace("{player}", &player.name()));
}
```

The text before each option becomes its comment in `config/<plugin>.toml` when
the file is missing; an existing file is never changed. The allowed types are
`bool`, `u8`, `u16`, `u32`, `i32`, `f32`, and `String`.

An option missing from the file keeps its default. An unknown name, a wrong
type, or a number out of range stops the server from starting, or is refused on
`reload` without changing anything. A `reload` that changes a value restarts
only that plugin. A plugin cannot use the same options name as a module.

## Saved data

`saved` and `ranked` keep values on disk across restarts and across worlds. Each
plugin only reaches its own keys, named with 1 to 64 characters of `a-z`, `0-9`,
and `_`.

```rust
static COINS: Saved<i64> = ranked("coins");
static TITLE: Saved<String> = saved("title");

#[event]
fn death(killer: Option<Player>) {
    if let Some(killer) = killer {
        COINS.add(killer, 5).then(move |total| {
            killer.message(format!("{total} coins"));
        });
    }
}

#[command("Buys a bow")]
fn buy(player: Player) {
    COINS.take(player, 50).then(move |is_paid| {
        if is_paid {
            player.give("bow");
        }
    });
}
```

- The allowed types are `i64`, `bool`, and `String` (up to 4 KiB).
- Pass a `Player`, or `SERVER` for a value of the whole server.
- `get` reads a value (`0`, `false`, or `""` when missing), `set` writes one,
  `remove` deletes one, and `add` and `take` change a `Saved<i64>`.
- `ranked` makes a `Saved<i64>` whose highest values can be listed with
  `top(count)` (up to 100 `Place { name, value }` entries).
- `then` runs later, when the value was read or is already on disk.
  `then_with(|total, game: &mut Match| ...)` also gives what the plugin
  remembers. For `take` it runs with `false` when there is not enough. Without
  `then`, nothing is kept waiting.
- The data of a player can still be changed in `leave`.
- If a request fails (such as a bad key, a player who already left, or more than 128
  requests waiting in one world), the server writes why in the log with the name
  of the plugin and forgets the work.

## Items, blocks and packs

A plugin can turn off parts of the game, add items and blocks in `prepare` (up
to 1,024 of each), and embed a `.mcpack` resource pack with `resource_pack!`
outside any function:

```rust
resource_pack!("../ruby.mcpack");

#[event]
fn prepare() {
    turn_off(Feature::Projectiles);
    add_item(CustomItem::new("ruby:gem").name("Ruby").icon("ruby_gem").max_stack(16));
    add_block(
        CustomBlock::new("ruby:lamp")
            .name("Ruby Lamp")
            .texture("ruby_lamp")
            .seconds_to_break(0.5)
            .property("ruby:lit", [false, true])
            .when("ruby:lit", true, |look| look.light(15).texture("ruby_lamp_lit")),
    );
}
```

In `prepare`, only `turn_off`, `add_item` and `add_block` take effect; outside
`prepare` they do nothing. Any ignored order writes one line in the server log.
Packs embedded by plugins are checked at startup and required when joining.

In play, `block.flag("ruby:lit")`, `block.number("growth")` and
`block.text("pillar_axis")` read a property of a vanilla or custom block, and `set_block(block.position(), block.with("ruby:lit", true))` changes
one.

`reload` refuses changes to `prepare` or packs, and new plugins that have any,
and says that the server must be opened again for that plugin.

## Limits

A plugin cannot open files or the network. In each tick it may use 50 million
units of work, about 25 ms, and speak 10,000 times to the server and fill 262,144 blocks; it may use 64 MiB of
memory. When it goes over a limit or panics, xo writes why in the log and starts
it again, without what it remembered. After three failures it stays off until
the server restarts, and the world goes on without it.

`println!` writes to the log of the server.
