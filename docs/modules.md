# Writing a Module

Start with [your first module](first-module.md) if you have not made one yet. This page is long: read the first five parts, and come back for the others when you need them.

- Basics: [installing](#installing-it), [what a module hears](#what-a-module-hears), [commands](#commands), [protected places](#protected-places), [asking and showing](#asking-and-showing)
- Players: [fighting](#fighting), [the camera](#the-camera), [saving data](#saving-data), [options](#texts-and-options)
- Several worlds: [worlds](#several-worlds), [copies](#a-copy-of-a-world-for-each-match), [notes](#notes-between-worlds-and-modules), [halls](#one-place-for-the-whole-server)
- Blocks and items: [blocks that react](#blocks-that-react), [stations and recipes](#stations-and-recipes), [your own items](#items-of-your-own), [your own blocks](#blocks-of-your-own), [land](#land-of-your-own), [buildings](#copying-and-pasting-buildings)
- Things to look at: [floating things and characters](#floating-things-and-characters), [fireworks and particles](#fireworks-and-particles), [maps](#maps), [replays](#replays), [resource packs](#resource-packs)
- [Parts of the server](#parts-of-the-server) that you can change or replace, and [testing a module](#testing-a-module)

To see every function with its types, type `cargo doc --no-deps -p xo-player -p xo-command -p xo-server --open` in the folder of `xo`. Look for `Control`, which is the world, `PlayerControl`, which changes a player, and `PlaySession`, which tells how a player is.

A module is a type with the state of your game. This one gives a gold block to whoever breaks a block, at most once every ten seconds:

```rust
use xo_server::api::*;

#[derive(Default)]
struct Reward;

impl Module for Reward {
    type Player = Cooldown;

    fn broke(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &BlockBreak) {
        let now = level.now();
        let is_ready = level
            .data(id)
            .is_some_and(|cooldown| cooldown.try_use(now, seconds(10)));
        let gold = level.item("gold_block", 1).filter(|_| is_ready);
        if let (Some(gold), Some(mut player)) = (gold, level.player(id)) {
            player.tell("Well done!").give(gold);
        }
    }
}

pub fn module() -> impl Module {
    Reward::default()
}
```

- Methods that start with `may_` are questions, asked before something happens. The others tell what already happened and can act through `Control`.
- `Module::Player` is the data of each player: it is created when it is first needed and dropped when the player leaves or goes to another world. Use `()` if there is none.
- `Control::after` and `Control::every` run code later. Never sleep or wait inside a module: its whole world waits with it.
- `Control::player` returns `None` once the player has left, so keep the `PlayerId` and ask again instead of keeping the player.
- Call `PlayerControl::keep_state` before changing the items of a player for a match, and `restore_state` when it ends.

## Installing it

A module is a library with a function called `module`. Its folder goes in `modules`, so the path to `xo` is always the same:

```toml
[package]
name = "reward"
version = "0.1.0"
edition = "2024"

[dependencies]
xo-server = { path = "../../crates/server" }
```

Write the name of the folder in `modules.toml` and start the server with `cargo run --release` in the folder of `xo`:

```toml
modules = ["reward"]
```

## What a module hears

All the methods of `Module` have an answer of their own, so write only those you need. Questions come before something happens. Except for `may_craft`, `may_send`, and `may_join`, they receive a `PlayerView` with the `profile`, the `session`, `is_operator`, and the `data` of the player:

| Question | Asked before a player |
| --- | --- |
| `may_join` | Enters the world. It only has the profile |
| `may_say`, `may_run` | Writes in the chat, or uses a command. `may_say` can change the text |
| `may_break`, `may_place`, `may_click`, `may_use` | Breaks, places, clicks any block, or clicks one that opens or does something. `may_break` can change the `drops` |
| `may_drop`, `may_pick_up`, `may_move_items` | Drops, picks up, or moves items |
| `may_consume`, `may_craft` | Eats or drinks, or [crafts](#stations-and-recipes) |
| `may_hurt`, `may_die` | Is hurt or dies. Both can change the numbers |
| `may_edit` | It is not about a player: another module or part of the server changes blocks |
| `may_receive`, `may_send` | A packet arrives from a player, or goes to one |

Answer with `Decision::Allow` or `Decision::refuse("why")`. The player reads the reason, and an empty one says nothing. If any module refuses, it does not happen.

| What happened | Methods |
| --- | --- |
| The world | `started`, `reloaded`, `ticked` (20 times a second), `stopping`, `settled`, `due`, `edited` |
| Coming and going | `joined`, `left`, `respawned`, `changed_mode` |
| Moving | `moved`, `jumped`, `landed` (with the blocks fallen, more than half of one), `sneaked`, `sprinted`, `flew`, `swung`, `emoted` |
| Talking | `said`, `wrote_sign`, `heard` |
| Blocks | `broke`, `placed`, `used`, `applied`, `opened`, `closed`, `clicked` |
| Items | `held`, `dropped`, `picked_up`, `consumed`, `released`, `crafted`, `collected`, `laid` |
| Others | `hurt`, `died`, `clicked_player`, `touched`, `projectile_hit`, `camera_returned`, `copy_failed` |

`moved` runs up to 20 times a second for each player. To know who is inside a place, `level.every(seconds(1), ...)` with `Zone::contains_point` costs much less:

```rust
fn count(&mut self, level: &mut Control<'_, Self>) {
    for id in level.players() {
        let position = level.player(id).and_then(|player| Some(player.session()?.position()));
        if position.is_some_and(|position| self.hill.contains_point(position)) {
            level.set_score(id, level.score(id) + 1);
        }
    }
}
```

## Commands

`commands` lists the commands and `run` answers all of them: `call.command` is the name of the one that was used. Each list in `overloads` is one way to write it, and the server checks the types and completes the words while the player writes:

```rust
fn commands(&self) -> Vec<Command> {
    vec![
        Command::new("pay", "Gives coins to a player")
            .operator()
            .with([
                Parameter::required("player", ParameterKind::Player),
                Parameter::optional("coins", ParameterKind::Integer(1..=1000)),
            ]),
    ]
}

fn run(&mut self, level: &mut Control<'_, Self>, caller: Caller, call: &Call) -> Result<Vec<Reply>, Reply> {
    let (target, coins) = match call.arguments.as_slice() {
        [Argument::Player(target)] => (target, 1),
        [Argument::Player(target), Argument::Integer(coins)] => (target, *coins),
        _ => return Err(Reply::failed("Write a player")),
    };
    for id in level.targets(caller, target)? {
        self.pay(level, id, coins);
    }
    Ok(vec![Reply::done("Paid")])
}
```

- `Access::Player` is for everyone, and `Access::Operator` for the operators and the terminal.
- `caller` is `Caller::Player(id)` or `Caller::Console`. `level.targets` finds the players of a `Player` parameter, also `@s` and `@a`, and its error is ready to be returned.
- An optional parameter that was not written is missing from `arguments`, and only the last ones can be optional.
- The kinds are `Integer`, `Decimal`, `Player`, `Position`, `Item`, `Choice` for a fixed list of words, `Word`, and `Text` for the rest of the line. Each one gives the `Argument` with the same name.
- Names have small letters, digits, and `-`. If two modules, or a module and the server, use the same name, the server does not start and says which one.

## Protected places

`Zones` is a module ready to use. This is a whole protected spawn:

```rust
use xo_server::api::*;

pub fn module() -> impl Module {
    let spawn = Zone::between([-16, MIN_Y, -16], [16, MAX_Y, 16]);
    let rules = ZoneRules {
        using: true,
        refusal: "§cThe spawn is protected".to_owned(),
        ..ZoneRules::protected()
    };
    Zones::default().with(spawn, rules)
}
```

- `ZoneRules::protected()` refuses everything, and `ZoneRules::default()` allows everything. The rules are `breaking`, `placing`, `using`, `dropping`, `picking_up`, and `fighting`, and `refusal` is what the player reads.
- `Breaking::OnlyPlaced` lets players break only what they placed, as in a game of bed wars.
- Operators can do everything. Where two zones cross, the last one counts.
- `fighting` is about other players. Falls and fire still hurt.
- Zones also refuse the changes of water, plants, explosions, and other modules, because they answer `may_edit`.
- It works in every world, at the same coordinates. A folder of `modules` gives one module, so protected zones for your game go in a second folder, or in your own `may_break` and `may_place`, as [`spleef`](../examples/spleef) does.

## Several worlds

A module is installed once and works in all the worlds. Each world runs on its own thread, so `module` is called once for each of them, also for those opened later: what a module keeps in its fields belongs to that world, and is never shared with the others.

`level.name()` tells a module where it is. Do not build an arena in `started` without asking, or every world will have one: check the name as the examples do, or build it when the first player asks for it.

`send_to` moves a player to another world:

```rust
fn play(level: &mut Control<'_, Lobby>, id: PlayerId) {
    if let Some(mut player) = level.player(id) {
        player.send_to("arena");
    }
}
```

`send_to` returns `false` if the world is not open. The world itself is made with `/world create arena` or written in `xo.toml`.

## A copy of a world for each match

`open_copy` makes a temporary copy of a world and returns its name at once. Players can be sent to it on the next line; they wait where they are until it is ready:

```rust
fn start_match(level: &mut Control<'_, Lobby>, fighters: &[PlayerId]) {
    match level.open_copy("arena") {
        Ok(copy) => {
            for id in fighters {
                if let Some(mut player) = level.player(*id) {
                    player.send_to(&copy);
                }
            }
        }
        Err(error) => level.broadcast(error.to_string()),
    }
}

fn copy_failed(&mut self, level: &mut Control<'_, Self>, copy: &str, reason: &str) {
    level.broadcast(format!("{copy} was not opened: {reason}"));
}
```

- The copy starts with the blocks that the world has at that moment and has its own modules, new ones. Nothing that happens in the copy reaches the world or the disk. A world that is saved but closed is opened first, and stays open.
- Players enter with a copy of what they carry. Items, position, health, effects, and game mode are set aside when they enter and come back when they leave in any way, so give the prizes in the world where they return, not in the copy.
- `level.close_world(&copy)` ends a copy from any world, also from inside with its own `level.name()`, and its players go to the main world. It returns `false` for worlds that are not copies.
- A copy without players for one minute closes by itself. Closing or changing the world does not touch the copies that are already open.
- `level.name().is_copy()` tells a module whether it runs in a copy or in the world itself.
- Copies are for arenas, not for huge worlds: the saved blocks of the world are kept in memory while a copy is open, and a world with more than 64 MiB of them cannot be copied. The copies of a world that has not changed share them.
- Up to 128 copies can be open, or as many as `max_copies` says in `xo.toml`. `open_copy` returns an error at the limit, and `copy_failed` tells the module that asked when a copy could not be opened later.

In `xo-testing`, add the world with `TestServer::add_template` so that it can be copied; the copy opens on the next tick. To copy `main`, call it with `main`, the game mode of the server, and the modules of the main world, instead of installing them yourself.

## What the worlds share

Each world has its own thread, so one slow world never holds the others. What belongs to all of them has a place according to how it is used:

| What | Where |
| --- | --- |
| Texts, prices, and options, which modules only read | [A file of options](#texts-and-options) |
| Coins, wins, and ranks, which stay after a restart | [The saved data](#saving-data) |
| Queues, parties, and other lists that change all the time | [A hall](#one-place-for-the-whole-server) |
| Something that happened in one world and another must know | [A note](#notes-between-worlds-and-modules) |

## Texts and options

A module can have a file that the owner of the server edits, `config/<name>.toml`. Write the file with its first values next to `Cargo.toml`, describe it with a type, and add `serde = { version = "1", features = ["derive"] }` to the dependencies:

```toml
countdown = 5
welcome = "Hello, {player}!"
```

```rust
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    countdown: u32,
    welcome: String,
}

#[derive(Default)]
struct Lobby {
    options: Arc<Options>,
}

impl Lobby {
    fn read_options(&mut self, level: &Control<'_, Self>) {
        if let Some(options) = level.options() {
            self.options = options;
        }
    }
}

impl Module for Lobby {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options::<Options>("lobby", include_str!("../options.toml"))
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.read_options(level);
    }

    fn reloaded(&mut self, level: &mut Control<'_, Self>) {
        self.read_options(level);
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if let Some(name) = level.profile(id).map(|profile| profile.name.clone()) {
            level.tell(id, self.options.welcome.replace("{player}", &name));
        }
    }
}
```

- The server creates the file the first time, reads it once, and gives the same copy to all the worlds and halls. Reading it never waits.
- `reload` reads the files again and calls `reloaded` in every world and hall. If any file has a mistake, nothing changes and the server says which file and why. Each world takes the new copy as soon as it can, so for a moment two worlds can have different ones.
- An option missing from the file takes the value of the module, so the files of the owners still work when an update adds options. A table in brackets counts as one option: if the file has it, all of it comes from the file.
- With `deny_unknown_fields`, a misspelled name is a mistake instead of being ignored.
- The name has lowercase letters, digits, `-`, and `_`, and the file up to 64 KiB. A module can have several files, each with its own type.
- In `xo-testing`, the options have the values of the module; `TestServer::write_options` and `reload_options` change them.

## Notes between worlds and modules

Worlds share nothing, but their modules can write to each other. A note is any type of yours, and `heard` reads it on the other side:

```rust
enum LobbyNote {
    WantsToPlay(PlayerId),
    Won(String),
}

fn run(&mut self, level: &mut Control<'_, Self>, caller: Caller, _: &Call) -> Result<Vec<Reply>, Reply> {
    if let Caller::Player(id) = caller {
        level.notify("main", LobbyNote::WantsToPlay(id));
    }
    Ok(vec![Reply::done("Looking for a match")])
}

fn heard(&mut self, level: &mut Control<'_, Self>, note: &Note) {
    match note.read() {
        Some(LobbyNote::WantsToPlay(id)) => self.queue(level, *id),
        Some(LobbyNote::Won(name)) => level.broadcast(format!("{name} won in {}", note.from)),
        None => {}
    }
}
```

- `notify` writes to one world and returns `false` if there is no such world. `notify_all` writes to all the open ones, also to yours.
- All the modules of that world hear the note, and `read` returns `None` for the types that are not yours. To write to a module of somebody else, add its folder as a dependency and use its public types.
- Nobody waits for an answer: a note to another world takes a few hundredths of a second, and an answer is another note, sent to `note.from`.
- What you write before sending a player is heard before the player arrives. Write to a copy right after `open_copy` to tell it the kit or the teams of its match.

The main world is always open and knows everybody, so it is the place for what belongs to the whole server, such as a queue: the others write to it, and only its module keeps the list. There, `level.len()` counts the players of the whole server, `level.whereabouts(id)` tells where a player is, and `level.tell` and `level.send_player` also reach players who are in other worlds.

## One place for the whole server

A module is made once for each world. When something belongs to all of them, such as parties or a queue that players join from several lobbies, put it in a hall: it is made once, lives on its own thread, and only reads the messages that the worlds send it. This is a whole queue:

```rust
#[derive(Default)]
struct Queue(Vec<PlayerId>);

impl Hall for Queue {
    type Message = PlayerId;

    fn heard(&mut self, hall: &mut HallControl<'_, Self>, _: &WorldName, id: PlayerId) {
        if !self.0.contains(&id) {
            self.0.push(id);
        }
        if self.0.len() >= 2 {
            let arena = hall.open_copy("arena");
            for id in self.0.drain(..2) {
                hall.send_player(id, &arena);
            }
        }
    }

    fn moved(&mut self, _: &mut HallControl<'_, Self>, id: PlayerId, world: Option<&WorldName>) {
        if world.is_none() {
            self.0.retain(|waiting| *waiting != id);
        }
    }
}

impl Module for Lobby {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.hall(Queue::default)
    }

    fn run(&mut self, level: &mut Control<'_, Self>, caller: Caller, _: &Call) -> Result<Vec<Reply>, Reply> {
        let Caller::Player(id) = caller else {
            return Err(Reply::failed("Only players can play"));
        };
        match level.tell_hall::<Queue>(id) {
            Ok(()) => Ok(vec![Reply::done("Looking for a match")]),
            Err(_) => Err(Reply::failed("Try again in a moment")),
        }
    }
}
```

- A hall can `open_copy`, `close_world`, `send_player`, `tell` a player, `notify` the worlds, which hear it in `heard` with `note.from` equal to `main`, wait with `after` and `every`, and `read`, `change`, and `top` the saved data.
- `moved` tells each time a player enters a world, and `None` when they leave the server. `not_sent` tells that a player you sent did not arrive, for example because the world refused them, and `copy_failed` that a copy was not opened. Players are sent one by one: count who arrived before starting.
- Messages from one world arrive in order. Up to 4096 can wait; then `tell_hall` returns `HallError::Full` with your message. The game never waits for a hall, so a hall can take its time.
- If a hall panics, it loses what it knew: a new one gets `started` with `Start::AfterFailure`, and then `moved` for everybody who is connected. At most three times in a minute; the fourth one saves and stops the server.
- `stopping` runs when the server closes and the worlds are already closed. What it changes in the data is saved, but it has only five seconds.

A queue inside one module does not need a hall: keep it in the main world, as the notes above do. In `xo-testing`, `TestServer::prepare` opens the halls of your modules, and they work at the end of each tick.

## Blocks that react

`settled` tells which blocks have changed, whoever changed them: players, commands, explosions, or modules. Each position comes once, on the tick after the change. `schedule` asks for a later look at one position, and `due` is that look:

```rust
fn settled(&mut self, level: &mut Control<'_, Self>, changed: &[[i32; 3]]) {
    for position in changed {
        if level.terrain().name_at(*position) == Some("minecraft:frosted_ice") {
            level.schedule(*position, 40);
        }
    }
}

fn due(&mut self, level: &mut Control<'_, Self>, position: [i32; 3]) {
    if level.terrain().name_at(position) == Some("minecraft:frosted_ice")
        && let Some(water) = level.block("water")
    {
        let _ = level.set_block(position, water);
    }
}
```

- Look at the block again in `due`: it can be another one by then. Only the module that asked is told.
- A position waits once for each module. Asking again counts only if the new time is earlier.
- A position whose column is not loaded waits until it is. What waits is not saved when the server stops, and a copy of a world starts with nothing waiting.
- `set_blocks` changes up to 65,536 blocks anywhere, all of them or none, and says how many were different. Use `fill` for a box.
- What was scheduled is not lost when the server closes: when the chunk loads again, `settled` tells those positions, and the module schedules what it still needs.
- Modules hear of at most 4,096 settled and 2,048 due blocks in a tick, and the others wait for the next ones. A world keeps up to 65,536 of each: `schedule` returns `false` when it is full, and changes beyond that are not told. A warning in the log says when the modules cannot follow for five seconds.

### Falling blocks and plants

Sand falls and crops grow by themselves. For other blocks, `drop_block` takes a block out of the world and lets it fall, seen by everyone. It lands as a block where there is room and as an item where there is not:

```rust
fn due(&mut self, level: &mut Control<'_, Self>, position: [i32; 3]) {
    let [x, y, z] = position;
    if level.terrain().name_at(position) == Some("minecraft:sand")
        && level.terrain().is_replaceable([x, y - 1, z])
    {
        level.drop_block(position);
    }
}
```

- It returns `None` for air, liquids, blocks with data such as chests, places that are not loaded, and when 1,024 blocks are already falling in the world.
- What stood on the block comes loose. `drop_block_hardening` also names the block it becomes if it touches water on its way.
- Blocks still in the air land at once when the world is saved, so none is lost.

`random_blocks` picks a few random places in each loaded part of the world and returns those that hold a wanted block, 4,096 at most. Make the set once, in `started`, with `blocks_named`. `block_property` and `with_block_property` read and change a number of a block, such as the `growth` of wheat, `with_name` gives the block of another name turned the same way, such as a stripped log, and `roll` gives a random number from 0 to 1.

The parts `gravity` (sand, gravel, and concrete powder) and `plants` (tilling, paths, stripping, bone meal, farmland, leaves, crops, trees, melons, pumpkins, berries, nether wart, sugar cane, and cactus) of the server are made with this.

Leaves wither when a block beside them goes and no wood is near. Those that players place stay; for those a module places, take `with_block_property(leaves, "persistent_bit", 1)`.

### Beds

The server places and breaks both halves of a bed, and the part `beds` decides who sleeps and when the night passes. `used` tells that a player clicked a bed they may use, so a module can have rules of its own:

```rust
fn used(&mut self, level: &mut Control<'_, Self>, id: PlayerId, position: [i32; 3]) {
    let is_free = level.bed(position).is_some_and(|bed| bed.sleeper.is_none());
    if let Some(mut player) = level.player(id).filter(|_| is_free) {
        player.live_at_bed(position);
        player.sleep(position);
    }
}
```

- `bed` gives the `head` and the `foot` of a whole bed, who sleeps in it, and `is_blocked` when something is on top.
- `sleep` returns `false` if the bed is taken or broken, or if the player is dead, frozen, a spectator, or already in bed. It checks neither the distance nor the hour. `wake` puts the player beside the bed.
- Players also wake when they are hurt, moved, or their bed breaks. `session().bed()` tells whether someone sleeps.
- `live_at_bed` makes the player appear beside that bed after dying, also after a restart. If the bed is gone or has no room around it, they appear at the spawn of the world and are told.
- The night passes after five seconds with everyone in bed, except spectators. The hour stays the same where `set_daylight_cycle(false)` has stopped it, and only the weather clears.

### Item frames

With the part `frames` on, a click puts one held item in an item frame or turns it, and a hit takes it out before the frame itself breaks. `may_use` is asked for the click and `may_break` for the hit, where `drops` holds the item, so the zones of a protected map cover both. `used` tells of each click that changed a frame, and `framed_item` reads what it shows:

```rust
fn used(&mut self, level: &mut Control<'_, Self>, id: PlayerId, position: [i32; 3]) {
    if let Some(item) = level.framed_item(position) {
        let name = level.item_name(&item).unwrap_or_default().to_owned();
        level.tell(id, format!("This frame shows {name}"));
    }
}
```

A module that turns the part off can call `open_frames` in `started` to have the same frames back.

### Paintings

The part `paintings` picks one of the largest paintings that fit the wall, as the game does. A module can hang the one it wants:

```rust
fn said(&mut self, level: &mut Control<'_, Self>, _: PlayerId, line: &ChatLine) {
    let mut motives = MOTIVES.into_iter();
    if let Some(motive) = motives.find(|motive| motive.name == line.message) {
        level.hang([10, 66, 4], 3, motive);
    }
}
```

- The position is a place in front of the wall, and the face is where the painting looks: 2 north, 3 south, 4 west, and 5 east. `painting_at` tells the places it would cover, or `None` if it does not fit.
- `hang` returns `None` in a place that is not loaded (see `keep_loaded`), without a whole wall behind, with something in the way, or with 64 paintings in the chunk. Otherwise it returns the number that `touched` gives when a player clicks or hits the painting. The number changes after a restart.
- `take_down` removes one. A painting also falls, as an item, when its wall breaks or a block is placed in it. They are saved with the world.
- `applied` tells that a player used an item on a block that does nothing by itself.

## Stations and recipes

The recipes of the game are already in the server. The recipes of a module are given once, in `prepare`, and every client learns them when it joins. With the part `crafting` on, that is all: it checks and spends what they ask for. `may_craft` is for rules of your own, and it is asked first:

```rust
fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
    setup.recipes(vec![Recipe::Shapeless {
        name: "flint_from_gravel".to_owned(),
        ingredients: vec![Ingredient::Item {
            name: "minecraft:gravel".to_owned(),
            data: None,
        }],
        results: vec![Product::new("minecraft:flint", 1)],
        priority: 0,
    }]);
    Ok(())
}

fn started(&mut self, level: &mut Control<'_, Self>) {
    self.recipes = Arc::clone(level.recipes());
    level.open_stations(&[Station::Inventory]);
}

fn may_craft(
    &mut self,
    _player: &mut PlayerView<'_, Self::Player>,
    _station: Station,
    craft: &Craft,
    inputs: &[ItemStack],
) -> Option<Crafted> {
    let Craft::Recipe { id, times } = *craft else {
        return None;
    };
    let recipe = self.recipes.get(id)?;
    let gravel = inputs.iter().position(|input| input.count > 0)?;
    let results = recipe.results.iter().map(|result| ItemStack {
        count: result.count * u16::from(times),
        ..result.clone()
    });
    Some(Crafted {
        consumed: vec![(gravel, times)],
        results: results.collect(),
        levels: 0,
    })
}
```

- `Craft::Recipe` is what lies in the grid: `inputs` has its 4 or 9 places, also the empty ones. `Craft::Auto` comes from the recipe book: `inputs` has only the stacks the client wants to spend, also from the inventory, with the count it wants to spend.
- The module decides if the items match the recipe. This short example does not look at the item: a real module must. `level.recipes()` gives the recipes with the numbers of their items.
- `consumed` says how many items of each input are spent. xo compares it with what the client says and with what is really there, and takes the items at that moment. If anything is different, or the client does not take every result, nothing changes.
- The first module that answers `Some` decides. With `None` from all of them, the craft is refused.
- A recipe with an unknown item, no result, or a shape that does not fit stops the start of the server with an error.
- `Station::CraftingTable` opens the crafting table with its grid of 3 by 3. `opened` and `closed` tell of it as of a chest, and `may_use` can refuse it.
- What is left in the grid goes back to the inventory when the player closes it, changes mode, or leaves. If it does not fit it falls to the ground, and it is saved with the player if it cannot fall.

The part `crafting` of the server is made with this: the 2,654 shaped and shapeless recipes of the game, by hand and at the table, in any place of the grid, mirrored, and from the recipe book. It leaves out fireworks and what keeps the data of an item, such as dyed shulker boxes, banner patterns, copies of maps and books, and repairs.

### Enchanting tables and anvils

`Station::EnchantingTable` and `Station::Anvil` open those blocks with two slots: the item, and the lapis lazuli or the material. They need no recipes. The module says what is offered and what comes out:

```rust
fn started(&mut self, level: &mut Control<'_, Self>) {
    level.open_stations(&[Station::EnchantingTable]);
}

fn laid(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _station: Station) {
    if let Some(mut player) = level.player(id) {
        player.offer_enchantments(&[EnchantOffer {
            levels: 5,
            enchantments: vec![(Enchantment::Unbreaking, 1)],
            name: "a small gift".to_owned(),
        }]);
    }
}

fn may_craft(
    &mut self,
    _player: &mut PlayerView<'_, Self::Player>,
    _station: Station,
    craft: &Craft,
    inputs: &[ItemStack],
) -> Option<Crafted> {
    let (Craft::Enchant { offer: 0 }, [item, _]) = (craft, inputs) else {
        return None;
    };
    (item.count == 1).then(|| Crafted {
        consumed: vec![(0, 1)],
        results: vec![item.clone().enchanted(Enchantment::Unbreaking, 1)],
        levels: 5,
    })
}
```

- `laid` runs when a player opens a table or an anvil, and each time what lies in its slots changes. Look at `session().inventory().grid()` for what is there now.
- `offer_enchantments` shows up to 3 offers. `Craft::Enchant` has the place of the chosen one in that list, and it comes only for an offer that was sent for the item that is still in the slot. `levels` in the offer is only what the client shows: check it in `may_craft`.
- `Craft::Combine` comes from an anvil. Its `name` is what the player wrote, or `None` if the name stays. It can hold anything: check its length and its characters.
- `levels` in `Crafted` are the levels it costs. Without enough of them the craft is refused. The items and the levels change together, when the client takes the result, or not at all.
- `crafted` tells of every craft that was done, at any station, with its results. It is the moment to wear out an anvil.
- `enchantment_fits`, `enchantment_rivals`, and `highest_enchantment_level` know the rules of the game. `level.items()` gives the name and the number of every item, and `level.durability` how much a tool or a piece of armour lasts.

The parts `enchanting` and `anvils` of the server are made with this. The names and the levels of the enchantments follow the game, but the offers are not the same ones that the official game would give. An anvil in a zone where `may_edit` refuses changes does not wear out.

### Furnaces

`Station::Furnace`, `Station::BlastFurnace`, and `Station::Smoker` open those blocks with their three slots. xo keeps the items, counts the ticks, and shows the flames; the module decides what is smelted, and only when something happens:

```rust
fn due(&mut self, level: &mut Control<'_, Self>, position: [i32; 3]) {
    let Some(mut furnace) = level.furnace(position) else {
        return;
    };
    if furnace.burn_left == 0 && furnace.fuel.take().is_some() {
        furnace.burn_left = 200;
        furnace.burn_total = 200;
        level.set_furnace(position, furnace);
    }
}
```

- `due` runs one tick after a player or a module changes what is inside, and when the chunk of the furnace is loaded. For the next step the module calls `level.schedule`: a furnace costs nothing in between. Use `settled` for a furnace that was just placed.
- `furnace.burn_left` falls and, while `is_cooking`, `cooked` grows by themselves. `set_furnace` changes the items and the ticks together, or nothing, and returns `false` if the block is another one or a stack is too large. Call it also when nothing changed: it writes only what is different, and it puts out the flames of a furnace that is cold. The ticks go up to 32,767.
- Players cannot put items in the result.
- A furnace works with its window closed while its chunk is in use. With nobody near, it waits, and goes on where it was when somebody returns. What it holds and its progress are saved with the world.

- `collected` tells who took how many items from the result, whether they went to the inventory or to the floor. It is the moment to give experience: nothing can be put back in the result, so each item counts once.

The part `furnaces` of the server is made with this: the 234 recipes, the fuels, and the experience of the game. The experience of a furnace that is broken with something in its result is lost.

The part `liquids` of the server has flowing water and lava, infinite water sources, waterlogging in the second layer with `set_second_layer`, obsidian, cobblestone, and stone, washing away fragile blocks with `block_drops`, protected-zone checks with `may_edit`, and buckets.

## Asking and showing

Each button carries the code it runs, and each answer has the type of its question:

```rust
fn invite(level: &mut Control<'_, Arena>, id: PlayerId) {
    let menu = Menu::<Arena>::new("Arena")
        .text("What do you want to do?")
        .button("Play", |arena, level, id| arena.enter(level, id))
        .button("New match", |_, level, id| {
            let mut form = Questions::<Arena>::new("New match");
            let name = form.input("Name", "My match");
            let size = form.slider("Players", 2..=16);
            level.show_questions(id, form, move |arena, level, _, answers| {
                arena.create(level, answers.get(&name), answers.get(&size));
            });
        })
        .on_close(|_, level, id| level.tell(id, "Maybe later"));
    level.show_menu(id, menu);
}

fn show_score(player: &mut PlayerControl<'_>, alive: usize) {
    player
        .show_sidebar(&Sidebar::new("Arena").line(format!("Alive: {alive}")))
        .show_boss_bar(&BossBar::new("Storm").progress(0.5).colour(BarColour::Red))
        .play_sound(&Sound::new("random.orb").pitch(1.5));
}
```

`Confirm` asks a question with two buttons, and `ChestMenu` shows items that run code when clicked:

```rust
fn open_shop(level: &mut Control<'_, Arena>, id: PlayerId) {
    let sword = level.item("iron_sword", 1).map(|sword| sword.named("§b5 gold"));
    let menu = ChestMenu::<Arena>::new("Shop", Rows::Three).item(13, sword, |_, level, id| {
        let sword = level.item("iron_sword", 1);
        let (Some(sword), Some(mut player)) = (sword, level.player(id)) else {
            return;
        };
        if player.count_item("gold_ingot") < 5 {
            player.tell("You need 5 gold ingots");
        } else if player.give(sword) == 0 {
            player.tell("Your inventory is full");
        } else {
            player.take_item("gold_ingot", 5);
        }
    });
    level.show_chest(id, menu);
}
```

`give` returns how many items fitted, and the others are lost. Look at it when the items cost something, and leave the rest on the floor with `level.drop_item`.

`show_title`, `show_action_bar`, `show_tip`, `show_popup`, `show_toast`, and `play_sound` of `PlayerControl` show a message for a moment. `each_player` runs the same code for everybody in the world. Show the sidebar and the boss bar again whenever something changes: only the difference is sent.

A module can also fill the chests of the map, write on its signs, and clean the floor:

```rust
fn prepare(level: &mut Control<'_, Arena>, chest: [i32; 3], sign: [i32; 3], arena: Zone) {
    let helmet = level.item("leather_helmet", 1);
    level.set_chest_item(chest, 0, helmet.map(|helmet| helmet.dyed([200, 30, 30])));
    level.write_sign(sign, "Red team\n0 / 4");
    level.clear_dropped_items(arena);
}
```

`set_chest_item` and `chest_items` work with chests, barrels, and shulker boxes, also while somebody has them open. A double chest has 54 slots. An item that xo does not know, from an imported map, looks like an empty slot to `chest_items`, and `set_chest_item` leaves it there and says `false`. `write_sign` and `sign_text` use the front of the sign. All of them need the place to be loaded, see `keep_loaded`, and say with `false` or `None` when they could not do it.

`clicked_player` tells who was clicked with the right button, which is also how a puppet can work as a shopkeeper:

```rust
fn clicked_player(&mut self, level: &mut Control<'_, Self>, id: PlayerId, other: PlayerId) {
    if other == self.shopkeeper
        && let Some(mut player) = level.player(id)
        && player.take_item("gold_ingot", 5)
    {
        self.sell(level, id);
    }
}
```

`take_item` takes the whole price or nothing.

`cool_down("ender_pearl", 300)` stops an item from being eaten, drunk, or drawn for some ticks, and `is_cooling_down` lets the module check the rest of its uses. The game only draws the shade over items that have a cooldown of their own, such as the ender pearl.

A golden apple, a potion, or milk can always be taken, but bread and the like only below 20 of food, as in the game. `set_food(19)` makes a player hungry enough. `set_burning(true)` covers a player in flames that hurt only if your module hurts, and `show_experience(3, 0.5)` writes a 3 over a bar that is half full, handy for a countdown. The cooldowns, and what these two show, start again in another world and are not saved.

A game with real hunger and levels uses `set_hunger` and `set_experience`:

```rust
fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
    if let Some(mut player) = level.player(id)
        && let Some(experience) = player.session().map(PlaySession::experience)
    {
        player.set_hunger(Hunger { food: 12, saturation: 3.0, exhaustion: 0.0 });
        player.set_experience(experience.plus(50));
    }
}
```

- What they set is saved with the player, goes along to other worlds, and comes back with `restore_state`. `session().hunger()` and `session().experience()` read it. A new player has 20 of food and 5 of saturation.
- With the parts `hunger` and `experience` turned off, the numbers never change by themselves. `pause_hunger(true)` stops hunger, healing, and starving for one player, for example during a match. The food goes up to 20, the saturation up to the food, the exhaustion up to 40, and the levels up to 24,791. What is outside is brought to the nearest limit.
- `Experience::plus` adds points with the levels of the game: 7 points for the first one, and each one costs more.
- With 6 of food or less nobody can sprint, except in creative and spectator mode. The game does this by itself, and xo does not believe a client that says otherwise.
- xo counts the ticks of every meal, so nobody eats faster than the game allows. `consumed` comes after the item is spent.

Two parts of the server are made with this. `hunger` is the hunger of the game: what each food and each slice of cake gives, getting tired by sprinting, swimming, jumping, digging, and fighting, healing with a full bar, and starving. xo tells the clients that the difficulty is easy, so starving stops at 10 of health; `hunger::module().starving_down_to(1.0)` is the normal difficulty and `0.0` the hard one. `experience` gives points for ores and for defeating a player, and takes the levels away from who dies. The points arrive at once, without orbs on the floor.

The part `meals` gives the effects: golden apples, potions, suspicious stew, honey, milk, the chorus fruit that takes you elsewhere, and the foods that make you ill. A weaker effect never replaces a stronger one of the same kind. To change what one gives, or to give effects to another food, listen to `consumed`:

```rust
fn consumed(&mut self, level: &mut Control<'_, Self>, id: PlayerId, stack: &ItemStack) {
    if level.item_name(stack) == Some("minecraft:cookie")
        && let Some(mut player) = level.player(id)
    {
        player.add_effect(Effect::Speed, 2, seconds(10));
    }
}
```

What the others see of a player can change too:

```rust
if let Some(mut player) = level.player(id) {
    player.set_name_tag("§c[Red] Ana").set_text_below_name("3 kills");
    player.set_list_name("§cAna");
    player.hide_player(other);
}
```

The screen of a player can change as well:

```rust
if let Some(mut player) = level.player(id) {
    player.hide_hud(&[HudElement::Health, HudElement::Food]).point_compass(target);
    player.add_effect(Effect::Haste, 2, seconds(30));
}
```

`show_hud` brings everything back. The compass points to where players appear until `point_compass` changes it. The hidden parts, the compass, and the names given to a player start again in another world. The emotes of a player are shown to the others, and `emoted` tells which one it was.

`freeze` holds a player in place during a countdown, while it can still look around and fight, and `unfreeze` lets it go. `teleport_facing` also chooses where it looks.

`clear_name_tag`, `clear_list_name`, and `show_player` undo it. The name in the chat stays the same. Changing the name in the player list sends the skin again to everybody, so do it when a team is chosen and not on every tick. A hidden player is only hidden from that one player, cannot be hit by them, and is seen again after either of the two leaves the world. Use either `set_text_below_name` or `show_health_below_names`, because both use the same place.

## Saving data

Coins, wins, and ranks live in `data.redb`, apart from the worlds, so every world sees the same ones. A key has a name of the form `module:name` and a type: `Number`, `Words` for up to 4 KiB of text, and `Record<T>` for up to 64 KiB of anything `serde` can write. A value belongs to a player, to a world, or to the whole server.

```rust
const COINS: Number = Number::ranked("reward:coins");

fn died(&mut self, level: &mut Control<'_, Self>, _: PlayerId, death: &Death) {
    let Some(killer) = death.killer else { return };
    let Some(owner) = level.account(killer) else { return };
    level.change(Change::new().add(&owner, &COINS, 5), move |_, level, coins| {
        match coins.as_deref() {
            Ok([total]) => level.tell(killer, format!("{total} coins")),
            _ => level.tell(killer, "Your coins were not saved"),
        }
    });
}
```

- The world never waits for the disk. The answer arrives a moment later, usually in the next tick, and `Ok` means that it is already on the disk. Do not give the prize before.
- A `Change` has up to 64 steps, and either all of them happen or none does: `add`, `take`, `set`, `replace`, and `remove`. This is a purchase that nobody can make without enough coins: `Change::new().take(&owner, &COINS, 50).set(&owner, &KIT, "archer".to_owned())`. It fails with `DataError::NotEnough`. The answer has the new number of each `add` and `take`, in order.
- Send what changes, not the total: two worlds that `add` at once lose nothing. For the rest, `level.read` gives the value and its `revision`, and `replace` with that revision fails with `Changed` if somebody else wrote in between. Revision 0 means that there is nothing yet.
- `level.top(&COINS, 10, ...)` lists the highest numbers with their names. It only knows the numbers changed with a key made with `Number::ranked`.
- A world can have 256 requests without an answer. The next ones get `Busy` in the next tick.
- `Owner::World` is refused in the copy of a world, because the copy disappears. Use `Owner::World` with the name of its template, or `Owner::Server`.
- Any module can read the keys of another if it knows their names. Without `xbox_auth`, a player can use the data of another one by taking their name.
- Items live in the world file, which is saved every 30 seconds, so a power cut just after a purchase can lose the item but not the change of the coins.

`prepare` runs once, before any world opens, and an error there stops the start. A module can use it to keep the data in its own database, with a type that implements `Ledger`:

```rust
fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
    setup.keep_data_in(|| Ok(Box::new(MyDatabase::connect()?)))
}
```

It has its own thread, so it may wait for the network. `Change::apply` says what to write for a change, and the `id` of each one is never repeated. The backups do not copy such a database.

## The camera

A scene moves the camera of one player away from its eyes and gives it back at the end:

```rust
fn show_arena(level: &mut Control<'_, Arena>, id: PlayerId, rival: PlayerId) {
    let centre = [0.5, 64.0, 0.5];
    let corners = [[30.5, 90.0, 30.5], [30.5, 80.0, -30.5], [-30.5, 75.0, -30.5]];
    let scene = Scene::new()
        .fade(Fade::black().times(10, 10, 20))
        .wait(10)
        .travel(corners.map(|place| CameraView::at(place).looking_at(centre)), seconds(8))
        .glide(CameraView::at([0.5, 70.0, 12.5]).looking_at(centre), 40, Easing::InOutSine)
        .wait(20)
        .follow(rival, [0.0, 2.0, -4.0])
        .wait(seconds(3));
    if let Some(mut player) = level.player(id) {
        player.play_scene(scene);
    }
}

fn camera_returned(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
    level.tell(id, "Fight!");
}
```

- `cut` jumps to a view, `glide` goes there with an easing, and `travel` flies through 2 to 64 views, starting at the first. `follow` keeps a player in view from a fixed distance, and `watch` looks through its eyes. `perspective` uses the cameras that the game already has. Only `glide`, `travel`, and `wait` take time.
- `fade`, `zoom`, and `shake` go on while the next steps run. The first number of a fade is how long the screen takes to become dark, so wait that long before a cut to hide it.
- The player cannot walk or turn during a scene, unless it is `unlocked`. It can still be hurt: use `protect`.
- `stay` leaves the last view on until `release_camera` or another scene. A security camera is `Scene::new().cut(view).stay()`.
- The camera comes back when the scene ends, when the followed player leaves or dies, and when the player itself dies. `camera_returned` tells about all these. It also comes back, without telling, with `release_camera` and when the player changes worlds.
- `play_scene` returns `false` for a dead player and for a scene without steps, with more than 256, or with a step of more than ten minutes.
- The game only draws the chunks around the player, not around the camera. Teleport the player near a scene that is far away. A player in spectator mode is carried along with whom it follows or watches.

`fade`, `zoom`, and `shake_camera` also work without a scene. `lock_input(&[InputLock::Jumping])` takes keys away from a player until `unlock_input`, `release_camera`, death, or another world. A changed game can ignore these locks: use `freeze` when it matters that nobody moves.

## Floating things and characters

`level.show_text([0.5, 66.0, 0.5], "Welcome!\nHit the bell to play")` leaves a text floating in the world and gives its number. `change_text` and `remove_text` take that number.

`show_display` does the same with an item, a block, or a character that stands still:

```rust
fn started(&mut self, level: &mut Control<'_, Self>) {
    if let Some(cup) = level.item("golden_apple", 1) {
        let cup = Display::item(cup).labelled("§6First prize").at([0.5, 66.0, 0.5]);
        self.cup = level.show_display(cup);
    }
    if let Some(gold) = level.block("gold_block") {
        level.show_display(Display::block(gold).scaled(0.5).at([2.5, 66.0, 0.5]));
    }
    let keeper = Display::character(self.skin.clone())
        .labelled("Shop")
        .watching(8.0)
        .at([5.5, 64.0, 0.5]);
    self.keeper = level.show_display(keeper);
}

fn touched(&mut self, level: &mut Control<'_, Self>, id: PlayerId, display: u64, _: Touch) {
    if self.keeper == Some(display) {
        self.open_shop(level, id);
    }
}
```

`move_display` takes it somewhere else, `change_display(id, |display| display.labelled("Sold"))` changes anything of it, and `remove_display` takes it away. With `only_for(id)` one player sees it and the others do not, until that player leaves the world. Whoever arrives later sees what is there at that moment.

Items turn on their own, and nobody can pick them up. `scaled` is for blocks and characters. A character cannot be hurt, pushed, or found in the player list, and it does not count as a player. `facing` chooses where it looks, `watching(8.0)` makes it look at the nearest player within 8 blocks, and `holding` puts an item in its hand. `touched` says whether it was a `Touch::Click` or a `Touch::Hit`. Use a puppet instead when it has to walk or fight.

A puppet is a player controlled by code. It is in the player list, can be hit, and holds items, and `Level::is_puppet(id)` tells it apart from a person:

```rust
fn add_rival(&mut self, level: &mut Control<'_, Self>, skin: Arc<Skin>) {
    let rival = Puppet::new("Rival", skin).at([0.5, 65.0, 0.5]);
    if let Ok(id) = level.add_puppet(rival) {
        level.steer(id, Steering { forward: 1.0, sprint: true, ..Steering::default() });
        level.after(seconds(5), move |_, level| {
            level.remove_puppet(id);
        });
    }
}
```

`steer` holds the keys until the next call, and `click` hits what is in front. `Skin::from_pixels(64, 64, pixels, false)` makes a skin of RGBA bytes, and `level.profile(id)` has the one of a player.

A level holds up to 1,024 of these, texts included, and `show_display` gives `None` when there is no room or something in it is not valid. They are not saved: show them again in `started`.

## Fireworks and particles

`launch_firework` sends a rocket up and bursts it at the end of its flight without hurting anyone:

```rust
fn celebrate(level: &mut Control<'_, Arena>, place: [f32; 3]) {
    let burst = Burst::new(BurstShape::Star, &[Dye::Red, Dye::Yellow])
        .fading_to(&[Dye::White])
        .twinkling()
        .with_trail();
    let rocket = Firework::default().flying_for(30).burst(burst);
    level.launch_firework(rocket, place);
}
```

A firework carries up to `MAX_FIREWORK_BURSTS` explosions, each with up to `MAX_BURST_COLOURS` colours and fades, and flies for 1 to `MAX_FIREWORK_FLIGHT` ticks. What does not fit is left out. The rocket bursts earlier when it touches a block, passes through players, and never calls `projectile_hit`; `remove_projectile` takes it away without a burst.

`level.show_particle("minecraft:heart_particle", place)` shows a particle of the game to everyone nearby, and `player.show_particle` shows it to one player. `show_effect` on `Control` or `PlayerControl` takes a `Particle` when it needs variables (`Particle::named(...).number(...).vector(...).colour(...)`), a tinted dust/flame/potion/splash effect, `Particle::broken_block`, or the green sparks of `Particle::growth`.

## Resource packs

A module can bring its own resource pack. `prepare` runs once, before any world opens:

```rust
fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
    setup.pack(include_bytes!("../ruby.mcpack"))?;
    setup.require_packs();
    Ok(())
}
```

- `require_packs` keeps out the players who do not accept the packs of the server. Without it they can play without them.
- The packs of modules go before those in the folder `packs`. Raise the `version` in `manifest.json` when you change a pack.

## Items of your own

Add them in `prepare`, together with the pack that has their pictures:

```rust
fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
    setup.pack(include_bytes!("../ruby.mcpack"))?;
    setup.item(CustomItem::new("ruby:gem").name("Ruby").icon("ruby_gem").max_stack(16))
}
```

- `icon` is a name from `textures/item_texture.json` of the pack. Without it, xo uses what follows the `:` in the name of the item.
- The item is in the creative menu and in `/give`, and `level.item("ruby:gem", 3)` makes some.
- If you remove the module, xo keeps the items that players and chests have, but does not show them. They return with the module.
- Up to 1024 items. The names of the game, `minecraft:`, cannot be used.
- `TestServer::with_modules(GameMode::Creative, &modules)` in `xo-testing` starts a server that has them.

## Blocks of your own

```rust
fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
    setup.pack(include_bytes!("../ruby.mcpack"))?;
    setup.require_packs();
    setup.block(
        CustomBlock::new("ruby:lamp")
            .name("Ruby Lamp")
            .texture("ruby_lamp")
            .seconds_to_break(0.5)
            .property("ruby:lit", [false, true])
            .when("ruby:lit", true, |look| look.light(15).texture("ruby_lamp_lit")),
    )
}
```

- `texture` is a name from `textures/terrain_texture.json` of the pack. Without the pack, players see a block with a missing picture, so a module with blocks should call `require_packs`.
- A block is a full cube, takes the same time to break with every tool, and drops itself. It is in the creative menu and in `/give`.
- `property` has up to 16 values, all `true` and `false` or all numbers, and the first one is what players place. `when` changes the light or the picture for one of them. `with_block_property` gives the block with another value: 0 and 1 for `false` and `true`.
- Up to 1024 blocks, 256 combinations of values in each, and 16,384 in all.
- **If you remove the module**, its blocks stay saved in the world. Players see them as unknown blocks, and they return with the module. The same happens to a block whose property you rename or take away, so do not change properties that a world already uses.

The [`ruby`](../examples/ruby) example has an item, a block, and a lamp that players switch with a click.

## Land of your own

A generator makes the columns of 16 by 16 blocks that nobody has changed. Give it a name in `prepare`:

```rust
use xo_server::api::*;

struct Islands {
    air: u32,
    grass: u32,
}

impl Generator for Islands {
    fn column(&self, seed: u64, [x, z]: [i32; 2]) -> Column {
        let mut column = Column::empty(self.air);
        let mixed = seed ^ u64::from((x ^ z).unsigned_abs());
        if mixed.is_multiple_of(3) {
            for place in 0..256 {
                column.set([place / 16, 64, place % 16], self.grass);
            }
        }
        column.paint_biomes(|_| 1);
        column
    }
}

struct Sky;

impl Module for Sky {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.generator("islands", |blocks| {
            Ok(Islands {
                air: blocks.air(),
                grass: blocks.block("grass_block")?,
            })
        })
    }
}

pub fn module() -> impl Module {
    Sky
}
```

A world uses it when [`xo.toml`](settings.md) says `generator = "islands"`. The same generator works for every world that names it, each with its own `seed`.

- `column` receives the position of the column, not of a block: the block `[17, 64, 3]` is in the column `[1, 0]`, at `[1, 64, 3]`. Heights go from `MIN_Y` to `MAX_Y`.
- The answer must depend only on the seed and the position. Columns are made in any order, on several threads, and made again after they are unloaded. For something that crosses a border, such as a tree, each column works out the whole tree and keeps its own part.
- `sin`, `powf`, and similar functions may give other results on another system. Adding, multiplying, dividing, and `floor` do not.
- `paint_biomes` gives one biome number to each place, at every height, and `set_biome` changes one block. The number decides the colour of the grass and the weather that players see.
- `spawn` says where new players appear. Without it, they appear on the highest block at `[0, 0]`.
- Raise the number that `version` returns when the land changes. The server then warns the owners of [worlds that have the old one](worlds.md#the-land-of-a-world).
- Names have up to 32 lowercase letters, digits, `-`, and `_`. A repeated name, `flat`, or a block that does not exist stops the start.
- If `column` panics, that column is missing for the players, but the world goes on. The error is in the log.

The generator `terrain` of the server has mountains, seas, forests, deserts, and snow, with trees that cross columns.

## Parts of the server

Combat, projectiles, hunger, meals, experience, crafting, furnaces, enchanting, anvils, liquids, gravity, plants, beds, item frames, and paintings come with xo, made with the same API as your module. The owner turns them off in [`xo.toml`](settings.md). A module that has its own turns one off in `prepare`:

```rust
fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
    setup.turn_off(Feature::Projectiles);
    Ok(())
}
```

Some have numbers to choose. A module whose `module` function gives one of them takes the place of the one of the server:

```rust
use xo_server::api::gameplay::projectiles::Projectiles;

pub fn module() -> Projectiles {
    Projectiles::new().pearl_cooldown(300)
}
```

Combat starts before the modules, so what your `started` changes is what stays. The other parts hear each thing after the modules.

## Fighting

Falls, the void, and other players hurt from the start. A module changes the numbers of a world, or turns all of it off with `level.set_combat(None)`:

```rust
fn started(&mut self, level: &mut Control<'_, Self>) {
    level.set_combat(Combat::default().push(0.4, 0.4).delay(10));
    level.show_health_below_names("❤");
}

fn may_hurt(
    &mut self,
    victim: &mut PlayerView<'_, Team>,
    attacker: Option<&mut PlayerView<'_, Team>>,
    damage: &mut Damage,
) -> Decision {
    if damage.is_critical {
        damage.amount += 1.0;
    }
    let is_friend = attacker.is_some_and(|attacker| attacker.data == victim.data);
    Decision::allow_if(!is_friend, "That is your friend")
}

fn died(&mut self, level: &mut Control<'_, Self>, id: PlayerId, death: &Death) {
    if let Some(killer) = death.killer {
        level.set_score(killer, level.score(killer) + 1);
    }
    level.tell(id, "Better luck next time");
}
```

`PlayerControl` also hurts, heals, pushes, protects, and gives effects: `player.add_effect(Effect::Speed, 2, seconds(30))`. Poison takes health down to 1 and wither can kill; they arrive as `Cause::Other("poison")` and `Cause::Other("wither")`. Fire does nothing to a player with `Effect::FireResistance`, and `session().effect(...)` tells what is left of an effect. The [`duel`](../examples/duel) example is a fight between two players with a kit and a countdown, played in [its tests](../tests/duel.rs).

`damage.cause` says what hurts: `Attack`, `Projectile`, `Explosion`, `Fire`, `Fall`, `Void`, or `Other`, and `damage.weapon` is the item it was done with, if there is one. `died` gets the same two in `death`. An item tells its enchantments, so a module can give a meaning to those that do nothing by themselves:

```rust
fn hurt(&mut self, level: &mut Control<'_, Self>, id: PlayerId, damage: &Damage) {
    let weapon = damage.weapon.as_ref();
    let slows = weapon.is_some_and(|item| item.enchantment_level(Enchantment::Smite) > 0);
    if let Some(mut player) = level.player(id).filter(|_| slows) {
        player.add_effect(Effect::Slowness, 1, seconds(4));
    }
}
```

`player.ignite(seconds(8))` sets a player on fire: it hurts once a second, Fire Protection shortens it, and water, death, or `extinguish()` end it. `set_burning(true)` only shows the flames. `set_air(100)` changes the air left, out of `FULL_AIR`. The part `hazards` is the one that makes lava, fire, cactus, magma, campfires, water over the head, and solid blocks hurt, with the causes `Fire`, `Other("cactus")`, `Other("drowning")`, and `Other("suffocation")`.

`Combat::default().falls(4.0, 0.5)` lets everyone fall 4 blocks unhurt and takes half a point for each block beyond, rounded up. The game uses 3.0 and 1.0. A module that wants to change one rule and keep the others starts from `level.combat()`.

`level.name_of(id)` and `level.position(id)` answer the two most common questions about a player. `player.give(item)` tells how many fitted; `give_or_drop(item)` leaves at the feet of the player what did not fit, so nothing is lost. `player.damage_held(1)` wears the tool in the hand as if it had been used: it respects Unbreaking and Creative, and the tool can break.

`player.hurt(4.0, Cause::Fire)` takes exactly 4 points, whatever the player wears, and `hurt_with` also says with which item. To let the armour, its enchantments, and the Resistance effect count, ask first with `session.resist(4.0, Cause::Fire)` and hurt with the answer. Each protection works against its own cause. Of the causes with a name of their own, only `Cause::Other("cactus")`, `Cause::Other("drowning")`, and `Cause::Other("suffocation")` are softened, as in the game: armour stops a cactus, and Protection and Resistance help against all three.

`level.set_weather(Weather::Rain)` makes it rain in this world, `Thunder` brings a storm, and `Clear` stops both. `level.show_lightning(position)` drops a bolt that hurts nobody and makes no noise: add `Sound::new("ambient.weather.thunder")` if you want it.

`player.aims_at(50.0)` tells what is in front of the eyes of a player within 50 blocks: another player or a block, where, and how far. It is enough for a wand or a gun.

Modules can also throw things. `player.throw(Projectile::snowball(), 1.5)` throws from the eyes of a player, and `level.launch` starts anywhere. There are `egg`, `ender_pearl`, and `arrow` too, `Projectile::new` takes any other entity, and `with_gravity` and `with_drag` change how it flies. The projectile only flies: the module decides what a hit does.

```rust
fn projectile_hit(&mut self, level: &mut Control<'_, Self>, impact: &Impact) {
    if let (Struck::Player(id), Some(thrower)) = (impact.struck, impact.thrower)
        && let Some(mut player) = level.player(id)
    {
        let [x, _, z] = impact.velocity;
        player.hurt(1.0, Cause::Projectile(Some(thrower))).push([x * 0.3, 0.4, z * 0.3]);
    }
}
```

`released` tells for how many ticks a bow, a crossbow, or a trident was drawn, and 20 ticks is a full draw. This is a whole bow:

```rust
fn released(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &ItemStack, ticks: u8) {
    let drawn = f32::from(ticks) / 20.0;
    let force = ((drawn * drawn + drawn * 2.0) / 3.0).min(1.0);
    if let Some(mut player) = level.player(id)
        && force > 0.1
        && player.take_item("arrow", 1)
    {
        player.throw(Projectile::arrow(), force * 3.0);
    }
}
```

`level.explode` shows an explosion, breaks the blocks the module accepts, and says which players it reached. TNT has a power of 4. Blocks resist as in the game, and what stood on them falls too, but nothing is dropped and nobody is hurt until the module does it. `spilled` has what the broken chests held.

```rust
let blast = level.explode(impact.position, 2.0, |_, name| name.ends_with("_wool"));
for hit in blast.into_iter().flat_map(|blast| blast.reached) {
    if let Some(mut player) = level.player(hit.id) {
        player.hurt(hit.damage, Cause::Explosion(impact.thrower)).push(hit.push);
    }
}
```

The [`arsenal`](../examples/arsenal) example puts all this together: snowballs that push, pearls, fireballs, a bow, and golden apples.

`Projectile::with_item` carries an item to return in `impact.item`, `stays` keeps an arrow stuck in a block until those ticks pass or the block changes, and `with_variant` sets the colour of a potion or tipped arrow. The part `projectiles` of the server uses these for bows, crossbows, tridents, ender pearls, and splash potions.

The [`spleef`](../examples/spleef) example is a complete minigame with a command, a countdown, an arena, and winners. See how [its tests](../tests/spleef.rs) play whole matches with `xo-testing`.

## Maps

A module can draw pictures of up to 128 by 128 RGBA pixels and hand out maps that show them:

```rust
fn started(&mut self, level: &mut Control<'_, Self>) {
    let mut picture = MapPicture::filled([20, 40, 120, 255]);
    picture.set_pixel(10, 10, [255, 220, 0, 255]);
    level.draw_map("logo", picture);
}

fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
    if let Some(map) = level.map_item("logo")
        && let Some(mut player) = level.player(id)
    {
        player.give(map);
    }
}
```

- `MapPicture::from_rgba(width, height, &bytes)` builds a picture from raw RGBA bytes when both sides are between `1` and `128` (`MAP_SIDE`). `pixel` and `set_pixel` read and change individual pixels.
- Calling `draw_map` again with the same name updates the picture and sends only the changed rectangle to players who hold that map. `erase_map` forgets a picture.
- Any player holding the map in hand or offhand receives it automatically, and a player carrying the map in their inventory receives it when their game asks for it.
- A world keeps up to `256` (`MAX_MAP_PICTURES`) pictures and forgets them when the world closes; each player's sent state is forgotten when they leave.

## Copying and pasting buildings

`level.capture(zone)` copies a loaded zone into a `Structure`, keeping blocks, waterlogging, chest contents, and sign text. A `Structure` can be turned in steps of 90 degrees with `turned`, flipped with `mirrored(Mirror::EastWest)` or `Mirror::NorthSouth`, and saved or loaded as `.mcstructure` bytes with `write` and `Structure::read`:

```rust
fn build(level: &mut Control<'_, Arena>, zone: Zone, corner: [i32; 3]) {
    if let Ok(building) = level.capture(zone) {
        let turned = building.turned(1).mirrored(Mirror::EastWest);
        let _ = level.paste(turned, corner, |_, level, result| {
            if result.is_err() {
                level.broadcast("Could not finish pasting");
            }
        });
    }
}
```

- `capture` and `paste` need every column in the zone to be loaded and within `MAX_FILLED_BLOCKS` blocks and the world height; `paste` also requires every column to be editable and within `MAX_KEPT_COLUMNS` kept columns. If any check fails, nothing in the world changes and an error is returned at once.
- Large buildings are pasted across ticks (up to 8,192 blocks per tick), keeping the zone loaded until the callback runs. If the world closes before that, the building stays half placed.
- Entities are not copied, and places without a block in a `.mcstructure` file leave what was there.
- `Structure::read` rejects files larger than `MAX_STRUCTURE_BYTES`, palettes larger than `MAX_STRUCTURE_PALETTE`, or sizes above `MAX_FILLED_BLOCKS` before reserving memory.

## Replays

A module can record what happens inside a `Zone`, keep it as bytes, and play it again later:

```rust
fn record_match(level: &mut Control<'_, Arena>, zone: Zone) {
    let Ok(recording) = level.start_recording(zone, seconds(60), 512 * 1024) else {
        return;
    };
    level.after(seconds(10), move |_, level| {
        let replay = level.stop_recording(recording);
        let bytes = replay.and_then(|replay| replay.to_bytes().ok());
        let replay = bytes.and_then(|bytes| Replay::from_bytes(&bytes).ok());
        if let Some(replay) = replay {
            let _ = level.play_replay(replay);
        }
    });
}
```

- A recording keeps who is in the zone, how they move, what they hold and wear, their swings and their wounds, and the blocks that change. It does not keep spectators, dropped items, projectiles, chat, or what is inside chests.
- It stops by itself at the ticks or the bytes you gave. `is_recording` tells you, and `stop_recording` still gives you what was recorded.
- A skin that does not fit in the size you gave is recorded as a plain grey one. Give `MAX_REPLAY_BYTES` (4 MiB) to keep big skins.
- `play_replay` shows the players as characters that nobody can hit. Use `set_replay_speed` (0 pauses it, 16 is the fastest), `jump_replay`, and `stop_replay`; `replay_tick` tells where it is, and `None` means that it ended.
- **A replay changes the real blocks of the zone.** They come back when it ends, when you stop it, or when the world closes, but not if the server is killed in the middle. Play it in a copy of the world when that matters, and keep players from building there meanwhile.
- `from_bytes` checks everything, so the bytes can come from a file. Blocks and items are kept by number: play a replay with the same version of the game that recorded it.

## Testing a module

`xo-testing` has a server without network, with simulated players, whose time runs only when you ask. Add it to the `Cargo.toml` of the module:

```toml
[dev-dependencies]
xo-testing = { path = "../../crates/testing" }
```

Write the test in `tests/hello.rs`, in the folder of the module. This one tests [your first module](first-module.md):

```rust
use xo_server::api::*;
use xo_testing::TestServer;

#[test]
fn it_says_hello() {
    let modules = Modules::default().with(hello::module);
    let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
    server.start();
    let ana = server.join("Ana");
    assert_eq!(server.run(ana, "/hello"), ["Hello!"]);
}
```

Run it in the folder of `xo`:

```sh
cargo test --manifest-path modules/hello/Cargo.toml --target-dir target
```

`ticks` lets time pass, `console` types in the terminal, `press_button` answers a menu, `messages` gives what the player has read, and `break_block`, `walk_to`, and `attack` do what their names say. The [tests of the examples](../tests/spleef.rs) play whole matches.
