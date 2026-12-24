#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use xo_server::api::{
    Access, Call, Caller, Combat, Command, Control, Damage, Death, Decision, GameMode, ItemStack,
    Module, PlayerControl, PlayerId, PlayerProfile, PlayerView, Reply, Sound, TimerId, Title, Zone,
    seconds,
};

const FLOOR: ([i32; 3], [i32; 3]) = ([80, 120, 80], [103, 120, 103]);
const WALLS: ([i32; 3], [i32; 3]) = ([80, 121, 80], [103, 124, 103]);
const INSIDE: ([i32; 3], [i32; 3]) = ([81, 121, 81], [102, 124, 102]);
const CORNERS: [[f32; 3]; 2] = [[84.0, 121.0, 84.0], [100.0, 121.0, 100.0]];
const ARMOUR: [&str; 4] = [
    "iron_helmet",
    "iron_chestplate",
    "iron_leggings",
    "iron_boots",
];
const COUNTDOWN: u32 = 3;

#[derive(Default)]
pub struct Duel {
    is_open: bool,
    waiting: Option<PlayerId>,
    fighters: Option<[PlayerId; 2]>,
    countdown: Option<TimerId>,
    seconds_left: u32,
}

#[must_use]
pub fn module() -> Duel {
    Duel::default()
}

impl Module for Duel {
    type Player = i32;

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            name: "duel",
            aliases: &[],
            description: "Waits for a rival, or leaves the queue",
            access: Access::Player,
            overloads: vec![vec![]],
        }]
    }

    fn run(
        &mut self,
        level: &mut Control<'_, Self>,
        caller: Caller,
        _: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        let Caller::Player(id) = caller else {
            return Err(Reply::failed("Only players can fight"));
        };
        if !self.is_open {
            return Err(Reply::failed("Duels are played in the main world"));
        }
        if self.fighters.is_some() {
            return Err(Reply::failed("Wait for the end of this duel"));
        }
        match self.waiting.take() {
            None => {
                self.waiting = Some(id);
                Ok(vec![Reply::done("Waiting for a rival")])
            }
            Some(rival) if rival == id => Ok(vec![Reply::done("You left the queue")]),
            Some(rival) => {
                self.begin(level, [rival, id]);
                Ok(Vec::new())
            }
        }
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.is_open = level.name().is_main();
        if !self.is_open {
            return;
        }
        let rules = Combat::default().fall_damage(false).instant_respawn(true);
        level.set_combat(rules.keep_items(true));
        level.show_health_below_names("§c❤");
        level.show_scores_in_list("Duels won");
        let kept = level.keep_loaded(Zone::between(FLOOR.0, WALLS.1), |_, level| build(level));
        if let Err(error) = kept {
            level.broadcast(error.to_string());
        }
    }

    fn may_hurt(
        &mut self,
        victim: &mut PlayerView<'_, i32>,
        attacker: Option<&mut PlayerView<'_, i32>>,
        _: &mut Damage,
    ) -> Decision {
        let is_right = attacker.is_none_or(|attacker| {
            self.countdown.is_none() && self.is_fighter(victim.id) && self.is_fighter(attacker.id)
        });
        Decision::allow_if(is_right || !self.is_open, "")
    }

    fn may_drop(&mut self, player: &mut PlayerView<'_, i32>, _: &ItemStack) -> Decision {
        Decision::allow_if(!self.is_fighter(player.id), "")
    }

    fn died(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &Death) {
        self.finish(level, id);
    }

    fn left(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &PlayerProfile) {
        self.waiting.take_if(|waiting| *waiting == id);
        self.finish(level, id);
    }
}

impl Duel {
    fn is_fighter(&self, id: PlayerId) -> bool {
        self.fighters.is_some_and(|fighters| fighters.contains(&id))
    }

    fn begin(&mut self, level: &mut Control<'_, Self>, fighters: [PlayerId; 2]) {
        let sword = level.item("stone_sword", 1);
        let armour = ARMOUR.map(|piece| level.item(piece, 1));
        for (id, corner) in fighters.into_iter().zip(CORNERS) {
            if let Some(mut player) = level.player(id) {
                player.keep_state();
                player
                    .clear_items()
                    .clear_effects()
                    .set_game_mode(GameMode::Adventure)
                    .heal(f32::MAX)
                    .set_item(0, sword.clone())
                    .hold(0);
                for (piece, item) in armour.iter().enumerate() {
                    player.set_armour(piece, item.clone());
                }
                player.teleport(corner);
            }
        }
        self.fighters = Some(fighters);
        self.seconds_left = COUNTDOWN;
        self.countdown = Some(level.every(seconds(1), Self::count));
    }

    fn count(&mut self, level: &mut Control<'_, Self>) {
        if self.seconds_left > 0 {
            let title = Title::new(self.seconds_left.to_string()).times(0, 20, 5);
            self.seconds_left -= 1;
            self.show(level, &title, "random.click");
        } else {
            self.stop_countdown(level);
            self.show(level, &Title::new("Fight!"), "random.levelup");
        }
    }

    fn show(&self, level: &mut Control<'_, Self>, title: &Title, sound: &str) {
        for id in self.fighters.into_iter().flatten() {
            if let Some(mut player) = level.player(id) {
                player.show_title(title).play_sound(&Sound::new(sound));
            }
        }
    }

    fn finish(&mut self, level: &mut Control<'_, Self>, loser: PlayerId) {
        let Some(fighters) = self.fighters.take_if(|fighters| fighters.contains(&loser)) else {
            return;
        };
        self.stop_countdown(level);
        for id in fighters {
            level.player(id).as_mut().map(PlayerControl::restore_state);
        }
        for winner in fighters.into_iter().filter(|id| *id != loser) {
            let wins = level.data(winner).map(|wins| {
                *wins += 1;
                *wins
            });
            let name = level.profile(winner).map(|profile| profile.name.clone());
            if let (Some(name), Some(wins)) = (name, wins) {
                level.set_score(winner, wins);
                level.broadcast(format!("{name} wins the duel"));
            }
        }
    }

    fn stop_countdown(&mut self, level: &mut Control<'_, Self>) {
        if let Some(timer) = self.countdown.take() {
            level.cancel(timer);
        }
    }
}

fn build(level: &mut Control<'_, Duel>) {
    for ((from, to), block) in [(FLOOR, "smooth_stone"), (WALLS, "glass"), (INSIDE, "air")] {
        let zone = Zone::between(from, to);
        let result = level.block(block).map(|block| level.fill(zone, block));
        if let Some(Err(error)) = result {
            level.broadcast(error.to_string());
        }
    }
}
