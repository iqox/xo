#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::Deserialize;
use xo_server::api::{
    Access, BlockBreak, Call, Caller, Command, Control, Damage, Decision, GameMode, ItemStack,
    Menu, Module, PlayerId, PlayerProfile, PlayerView, Reply, Setup, SetupError, Sidebar, Sound,
    Terrain, TimerId, Title, Zone, seconds,
};

const FLOOR: ([i32; 3], [i32; 3]) = ([32, 120, 32], [47, 120, 47]);
const START: [f32; 3] = [40.0, 121.0, 40.0];
const LOWEST: f32 = 115.0;
const DEFAULT_OPTIONS: &str = include_str!("../options.toml");

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    countdown: u32,
    texts: Texts,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Texts {
    not_here: String,
    wait: String,
    go: String,
    goal: String,
    out: String,
    wins: String,
}

#[derive(Default)]
pub struct Spleef {
    options: Arc<Options>,
    is_open: bool,
    players: BTreeSet<PlayerId>,
    countdown: Option<TimerId>,
    seconds_left: u32,
    is_playing: bool,
    is_alone: bool,
}

#[must_use]
pub fn module() -> Spleef {
    Spleef::default()
}

impl Module for Spleef {
    type Player = u32;

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.options::<Options>("spleef", DEFAULT_OPTIONS)
    }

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
        if !self.is_open {
            return Err(Reply::failed(self.options.texts.not_here.as_str()));
        }
        if self.is_playing || self.players.contains(&id) {
            return Err(Reply::failed(self.options.texts.wait.as_str()));
        }
        let menu = Menu::new("Spleef")
            .text(format!("Players waiting: {}", self.players.len()))
            .button_with_image("Play", "textures/items/diamond_shovel", Self::enter)
            .button("Not now", |_, _, _| {});
        level.show_menu(id, menu);
        Ok(Vec::new())
    }

    fn reloaded(&mut self, level: &mut Control<'_, Self>) {
        self.read_options(level);
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.read_options(level);
        self.is_open = level.name().is_main();
        if !self.is_open {
            return;
        }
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
        Decision::allow_if(is_right || !self.is_open, "You cannot break that now")
    }

    fn may_hurt(
        &mut self,
        victim: &mut PlayerView<'_, u32>,
        _: Option<&mut PlayerView<'_, u32>>,
        _: &mut Damage,
    ) -> Decision {
        Decision::allow_if(!self.players.contains(&victim.id), "")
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
    fn read_options(&mut self, level: &Control<'_, Self>) {
        if let Some(options) = level.options() {
            self.options = options;
        }
    }

    fn enter(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if self.is_playing || !self.players.insert(id) {
            level.tell(id, self.options.texts.wait.as_str());
            return;
        }
        if let Some(mut player) = level.player(id) {
            player.keep_state();
            player.clear_items().set_game_mode(GameMode::Adventure);
            player.teleport(START);
        }
        if self.countdown.is_none() {
            self.seconds_left = self.options.countdown;
            self.countdown = Some(level.every(seconds(1), Self::count));
        }
        self.show_survivors(level);
    }

    fn show_survivors(&self, level: &mut Control<'_, Self>) {
        let sidebar = Sidebar::new("§lSpleef").line(format!("Players: {}", self.players.len()));
        for id in &self.players {
            if let Some(mut player) = level.player(*id) {
                player.show_sidebar(&sidebar);
            }
        }
    }

    fn count(&mut self, level: &mut Control<'_, Self>) {
        if self.seconds_left > 0 {
            let title = Title::new(self.seconds_left.to_string()).times(0, 20, 5);
            for id in &self.players {
                if let Some(mut player) = level.player(*id) {
                    player
                        .show_title(&title)
                        .play_sound(&Sound::new("random.click"));
                }
            }
            self.seconds_left -= 1;
            return;
        }
        self.stop_countdown(level);
        self.is_playing = true;
        self.is_alone = self.players.len() == 1;
        let shovel = level.item("diamond_shovel", 1);
        let shovel = shovel.map(|shovel| shovel.named("§bSnow breaker").unbreakable());
        let texts = &self.options.texts;
        let title = Title::new(&texts.go).subtitle(&texts.goal);
        for id in &self.players {
            if let Some(mut player) = level.player(*id) {
                player
                    .set_game_mode(GameMode::Survival)
                    .set_item(0, shovel.clone())
                    .hold(0)
                    .show_title(&title)
                    .play_sound(&Sound::new("random.levelup"));
            }
        }
    }

    fn lose(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        self.players.remove(&id);
        let name = level.profile(id).map(|profile| profile.name.clone());
        if let Some(mut player) = level.player(id) {
            player.hide_sidebar().restore_state();
        }
        self.show_survivors(level);
        if let Some(name) = name {
            level.broadcast(self.options.texts.out.replace("{player}", &name));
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
                player.hide_sidebar().restore_state();
            }
            if let (Some(name), Some(wins)) = (name, wins) {
                let text = self.options.texts.wins.replace("{player}", &name);
                level.broadcast(text.replace("{wins}", &wins.to_string()));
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
