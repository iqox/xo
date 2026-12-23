# xo-server

The complete `xo` server as a library, so a program of your own can run it. The `xo` program only calls it.

## What this crate does

- **Running the server (`run`)**:
  - Takes the `Modules` that give the server its game. Without any, players can build and chat, and nothing else happens. The server does not start if two modules use the same command name.
  - Reads `xo.toml` and `access.toml`, opens the world, and accepts players over RakNet and NetherNet until it is told to stop. It returns the exit code of the program.
  - `import <world folder>` as the arguments of the program copies a Bedrock world and returns.
  - It must be called inside a Tokio runtime with several threads. It writes its log to the terminal unless the program has already set up `tracing`.
- **Tasks**:
  - One task owns the level and is the only one that changes it. Every connection, the storage thread, and the console talk to it through bounded channels, so there are no locks.
  - A connection that does not read its packets in time is closed instead of holding back the others.
- **Stopping**:
  - `Ctrl+C`, the `stop` command, closing the window, and the signals of the system all disconnect the players, save the world, and close it before returning.
- **Everything a module needs (`api`)**:
  - `use xo_server::api::*` brings the types of the other crates that modules use.

## Writing a module

A module is a type with the state of your game. This one gives a gold block to whoever breaks a block, at most once every ten seconds:

```rust
use std::process::ExitCode;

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

#[tokio::main]
async fn main() -> ExitCode {
    xo_server::run(Modules::default().with(Reward::default)).await
}
```

- Methods that start with `may_` are questions, asked before something happens. The others tell what already happened and can act through `Control`.
- `Module::Player` is the data of each player: it is created when it is first needed and dropped when the player leaves. Use `()` if there is none.
- `Control::after` and `Control::every` run code later. Never sleep or wait inside a module: the whole level waits with it.
- `Control::player` returns `None` once the player has left, so keep the `PlayerId` and ask again instead of keeping the player.
- Call `PlayerControl::keep_state` before changing the items of a player for a match, and `restore_state` when it ends.

### Asking and showing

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

`Confirm` asks a question with two buttons, and `ChestMenu` shows items that run code when clicked. Show the sidebar and the boss bar again whenever something changes: only the difference is sent.

### Fighting

Nobody can be hurt until a module says so:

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

`PlayerControl` also hurts, heals, pushes, protects, and gives effects: `player.add_effect(Effect::Speed, 2, seconds(30))`. The [`duel`](../../examples/duel) example is a fight between two players with a kit and a countdown, played in [its tests](../../tests/duel.rs).

The [`spleef`](../../examples/spleef) example is a complete minigame with a command, a countdown, an arena, and winners. Run it with `cargo run --release --example spleef`, and see how [its tests](../../tests/spleef.rs) play whole matches with `xo-testing`.
