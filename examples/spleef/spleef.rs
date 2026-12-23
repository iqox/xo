use std::collections::BTreeSet;

use xo_server::api::{
    Access, BlockBreak, Call, Caller, Command, Control, Decision, GameMode, ItemStack, Module,
    PlayerId, PlayerProfile, PlayerView, Reply, Terrain, TimerId, Zone, seconds,
};

const FLOOR: ([i32; 3], [i32; 3]) = ([32, 120, 32], [47, 120, 47]);
const START: [f32; 3] = [40.0, 121.0, 40.0];
const LOWEST: f32 = 115.0;
const COUNTDOWN: u32 = 5;

#[derive(Default)]
pub struct Spleef {
    players: BTreeSet<PlayerId>,
    countdown: Option<TimerId>,
    seconds_left: u32,
    is_playing: bool,
    is_alone: bool,
}

impl Module for Spleef {
    type Player = u32;

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            name: "spleef",
            aliases: &[],
            description: "Joins the next match of Spleef",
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
            return Err(Reply::failed("Only players can join"));
        };
        if self.is_playing || self.players.contains(&id) {
            return Err(Reply::failed("Wait for the next match"));
        }
        self.enter(level, id);
        Ok(vec![Reply::done("You joined the match")])
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let kept = level.keep_loaded(floor(), |_, level| build(level));
        if let Err(error) = kept {
            level.broadcast(error.to_string());
        }
    }

    fn may_break(
        &mut self,
        player: &mut PlayerView<'_, u32>,
        _: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        let is_floor = floor().touches(&broken.positions);
        let is_in_match = self.players.contains(&player.id);
        if is_floor && is_in_match {
            broken.drops.clear();
        }
        let is_right = is_floor == is_in_match && (self.is_playing || !is_floor);
        Decision::allow_if(is_right, "You cannot break that now")
    }

    fn may_drop(&mut self, player: &mut PlayerView<'_, u32>, _: &ItemStack) -> Decision {
        Decision::allow_if(!self.players.contains(&player.id), "")
    }

    fn moved(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: [f32; 3]) {
        let position = level.player(id).and_then(|player| {
            let session = player.session()?;
            Some(session.position())
        });
        let has_fallen = position.is_some_and(|[_, y, _]| y < LOWEST);
        if has_fallen && self.players.contains(&id) {
            self.lose(level, id);
        }
    }

    fn left(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &PlayerProfile) {
        if self.players.contains(&id) {
            self.lose(level, id);
        }
    }
}

impl Spleef {
    fn enter(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        self.players.insert(id);
        if let Some(mut player) = level.player(id) {
            player.keep_state();
            player.clear_items().set_game_mode(GameMode::Adventure);
            player.teleport(START);
        }
        if self.countdown.is_none() {
            self.seconds_left = COUNTDOWN;
            self.countdown = Some(level.every(seconds(1), Self::count));
        }
    }

    fn count(&mut self, level: &mut Control<'_, Self>) {
        if self.seconds_left > 0 {
            level.broadcast(format!("Spleef starts in {}", self.seconds_left));
            self.seconds_left -= 1;
            return;
        }
        self.stop_countdown(level);
        self.is_playing = true;
        self.is_alone = self.players.len() == 1;
        let shovel = level.item("diamond_shovel", 1);
        for id in &self.players {
            if let Some(mut player) = level.player(*id) {
                player
                    .set_game_mode(GameMode::Survival)
                    .set_item(0, shovel.clone())
                    .hold(0)
                    .tell("Break the snow under the others!");
            }
        }
    }

    fn lose(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        self.players.remove(&id);
        let name = level.profile(id).map(|profile| profile.name.clone());
        if let Some(mut player) = level.player(id) {
            player.restore_state();
        }
        if let Some(name) = name {
            level.broadcast(format!("{name} is out"));
        }
        let survivors = self.players.len();
        if self.is_playing && (survivors == 0 || (survivors == 1 && !self.is_alone)) {
            self.finish(level);
        }
        if survivors == 0 {
            self.stop_countdown(level);
        }
    }

    fn finish(&mut self, level: &mut Control<'_, Self>) {
        self.is_playing = false;
        for id in std::mem::take(&mut self.players) {
            let wins = level.data(id).map(|wins| {
                *wins += 1;
                *wins
            });
            let name = level.profile(id).map(|profile| profile.name.clone());
            if let Some(mut player) = level.player(id) {
                player.restore_state();
            }
            if let (Some(name), Some(wins)) = (name, wins) {
                level.broadcast(format!("{name} wins! Wins today: {wins}"));
            }
        }
        build(level);
    }

    fn stop_countdown(&mut self, level: &mut Control<'_, Self>) {
        if let Some(timer) = self.countdown.take() {
            level.cancel(timer);
        }
    }
}

fn floor() -> Zone {
    Zone::between(FLOOR.0, FLOOR.1)
}

fn build(level: &mut Control<'_, Spleef>) {
    let result = level.block("snow").map(|snow| level.fill(floor(), snow));
    if let Some(Err(error)) = result {
        level.broadcast(error.to_string());
    }
}
