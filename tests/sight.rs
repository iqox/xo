use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, Sender, channel};

use xo_config::WorldName;
use xo_player::{Control, Module, PlayerId};
use xo_protocol::{GameMode, GamePacket};
use xo_testing::{SPAWN, TestServer};

const PLACES: [f32; 5] = [0.5, 24.5, 70.5, 150.5, 320.5];
const WORLDS: [&str; 2] = ["main", "arena"];
const SURELY_SEEN: i32 = 2;
const SURELY_HIDDEN: i32 = 8;

type Act = Box<dyn FnOnce(&mut Control<'_, Hands>) + Send>;

struct Hands(Receiver<Act>);

impl Module for Hands {
    type Player = ();

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        for act in self.0.try_iter() {
            act(level);
        }
    }
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % sides as u64).unwrap_or(0)
    }
}

struct Game {
    server: TestServer,
    hands: Vec<Sender<Act>>,
    screens: BTreeMap<PlayerId, BTreeSet<u64>>,
    seed: u64,
    hides: bool,
}

impl Game {
    fn new(seed: u64) -> Self {
        let Ok(mut server) = TestServer::new(GameMode::Survival) else {
            unreachable!("the game data is valid");
        };
        let (main, acts) = channel();
        assert!(server.level_mut().install(Hands(acts)).is_ok());
        let (arena, acts) = channel();
        let added = server.add_world_with("arena", GameMode::Creative, |level| {
            level.install(Hands(acts))
        });
        assert!(added.is_ok());
        server.start();
        Self {
            server,
            hands: vec![main, arena],
            screens: BTreeMap::new(),
            seed,
            hides: seed.is_multiple_of(2),
        }
    }

    fn act(&mut self, id: PlayerId, act: impl FnOnce(&mut Control<'_, Hands>) + Send + 'static) {
        let world = self.server.whereabouts(id);
        let place = WORLDS.iter().position(|name| Some(*name) == world);
        if let Some(hands) = place.and_then(|place| self.hands.get(place)) {
            assert!(hands.send(Box::new(act)).is_ok());
        }
    }

    fn join(&mut self, number: usize) {
        let id = self.server.join(&format!("Player{number}"));
        self.screens.insert(id, BTreeSet::new());
    }

    fn play(&mut self, dice: &mut Dice) {
        let ids: Vec<PlayerId> = self.screens.keys().copied().collect();
        let (id, other) = (ids[dice.roll(ids.len())], ids[dice.roll(ids.len())]);
        let place = [PLACES[dice.roll(5)], SPAWN[1], PLACES[dice.roll(5)]];
        let world = WORLDS[dice.roll(2)];
        let mode = [GameMode::Survival, GameMode::Creative, GameMode::Spectator][dice.roll(3)];
        match dice.roll(12) {
            0..=4 => self.act(id, move |level| {
                if let Some(mut player) = level.player(id) {
                    player.teleport(place);
                }
            }),
            5 => self.act(id, move |level| {
                if let Some(mut player) = level.player(id) {
                    player.send_to(world);
                }
            }),
            6 => self.act(id, move |level| {
                if let Some(mut player) = level.player(id) {
                    player.set_game_mode(mode);
                }
            }),
            7 => self.act(id, move |level| {
                if let Some(mut player) = level.player(id) {
                    player.kill();
                }
            }),
            8 => self.server.respawn(id),
            9 => {
                self.server.hold(id, "diamond_sword", 1);
                self.server.drop_held(id);
            }
            10 if self.hides => self.act(id, move |level| {
                if let Some(mut player) = level.player(id) {
                    player.hide_player(other);
                }
            }),
            _ => {
                self.server.leave(id);
                self.screens.remove(&id);
                self.join(dice.roll(90));
            }
        }
    }

    fn watch(&mut self) {
        for (id, screen) in &mut self.screens {
            for packet in self.server.packets(*id) {
                let (is_new, actor) = match packet {
                    GamePacket::AddPlayer(added) => (true, added.runtime_id),
                    GamePacket::AddItemActor(added) => (true, added.runtime_id),
                    GamePacket::AddActor(added) => (true, added.runtime_id),
                    GamePacket::RemoveActor(gone) => (false, gone.unique_id.cast_unsigned()),
                    _ => continue,
                };
                let is_right = if is_new {
                    screen.insert(actor)
                } else {
                    screen.remove(&actor)
                };
                assert!(is_right, "seed {}: {id} {actor} new: {is_new}", self.seed);
            }
        }
    }

    fn check(&mut self) {
        for (id, screen) in &self.screens {
            let world = self.server.whereabouts(*id).map(WorldName::parse);
            let Some(Ok(world)) = world else {
                unreachable!("seed {}: {id} is nowhere", self.seed);
            };
            let level = if world.is_main() {
                Some(self.server.level())
            } else {
                self.server.world(world.as_str())
            };
            let Some((level, me)) = level.and_then(|level| Some((level, level.player(*id)?)))
            else {
                unreachable!("seed {}: {id} is not in its world", self.seed);
            };
            let away = |position: [f32; 3]| {
                [0, 2].map(|axis| {
                    let chunk = |place: f32| (place / 16.0).floor() as i32;
                    (chunk(position[axis]) - chunk(me.position()[axis])).abs()
                })
            };
            let mut known = BTreeSet::new();
            let judge = |actor: u64, position: [f32; 3], is_seen: bool| {
                let [x, z] = away(position);
                let shown = screen.contains(&actor);
                let seed = self.seed;
                assert!(
                    !is_seen || shown || x.max(z) > SURELY_SEEN,
                    "seed {seed}: {id} misses {actor} at {x} {z}"
                );
                assert!(
                    !shown || x.max(z) < SURELY_HIDDEN,
                    "seed {seed}: {id} still sees {actor} at {x} {z}"
                );
            };
            for other in self.screens.keys().filter(|other| *other != id) {
                let Some(player) = level.player(*other) else {
                    continue;
                };
                let sees = level.sees(*id, *other);
                assert_eq!(sees, screen.contains(other), "seed {}", self.seed);
                if player.game_mode() == GameMode::Spectator {
                    assert!(!sees, "seed {}", self.seed);
                }
                let is_plain = !self.hides
                    && player.game_mode() != GameMode::Spectator
                    && player.health() > 0.0;
                judge(*other, player.position(), is_plain);
                known.insert(*other);
            }
            for (item, dropped) in level.dropped_items().iter() {
                judge(item, dropped.position(), true);
                known.insert(item);
            }
            let ghosts: Vec<&u64> = screen.difference(&known).collect();
            assert!(
                ghosts.is_empty(),
                "seed {}: {id} sees {ghosts:?}",
                self.seed
            );
        }
    }
}

#[test]
fn screens_never_keep_ghosts_nor_miss_what_is_near() {
    for seed in 1..=6 {
        let mut dice = Dice(seed * 0x9e37_79b9);
        let mut game = Game::new(seed);
        for number in 0..6 {
            game.join(100 + number);
        }
        for _ in 0..12 {
            for _ in 0..12 {
                game.play(&mut dice);
                let pause = u32::try_from(dice.roll(4)).unwrap_or(0);
                game.server.ticks(pause);
                game.watch();
            }
            game.server.ticks(60);
            game.watch();
            game.check();
        }
    }
}
