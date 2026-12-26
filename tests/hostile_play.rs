use xo_gameplay::with_features;
use xo_player::{Control, Module, Modules, PlayerId};
use xo_protocol::{
    BlockAction, GameMode, GamePacket, HeldItem, InventoryTransaction, PlayerAction, UseItem,
};
use xo_testing::{SPAWN, TestServer};

const ROUNDS: u32 = 1_500;
const ITEMS: [&str; 16] = [
    "bow",
    "crossbow",
    "trident",
    "ender_pearl",
    "splash_potion",
    "water_bucket",
    "lava_bucket",
    "bucket",
    "bed",
    "cake",
    "sand",
    "chorus_fruit",
    "golden_apple",
    "arrow",
    "stone",
    "painting",
];
const NUMBERS: [f32; 10] = [
    0.0,
    -0.0,
    1.0,
    -64.0,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::MAX,
    f32::MIN,
    3.0e7,
];
const MODES: [GameMode; 4] = [
    GameMode::Survival,
    GameMode::Creative,
    GameMode::Adventure,
    GameMode::Spectator,
];

struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32 % limit
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u32) as usize]
    }

    fn point(&mut self) -> [f32; 3] {
        let is_wild = self.below(3) == 0;
        SPAWN.map(|axis| {
            if is_wild && self.below(2) == 0 {
                self.one(&NUMBERS)
            } else {
                axis + self.below(900) as f32 / 100.0 - 4.5
            }
        })
    }

    fn block(&mut self) -> [i32; 3] {
        let is_wild = self.below(5) == 0;
        SPAWN.map(|axis| {
            if is_wild {
                self.one(&[i32::MIN, i32::MAX, -65, 320, 0])
            } else {
                axis as i32 + self.below(7) as i32 - 3
            }
        })
    }
}

struct Whim(u64);

impl Module for Whim {
    type Player = ();

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        let mut dice = Dice(self.0 ^ level.now().wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for id in level.players() {
            let stack = level.item(dice.one(&ITEMS), 1);
            let Some(mut player) = level.player(id) else {
                continue;
            };
            match dice.below(60) {
                0..5 => player.set_item(0, stack).hold(0),
                5 => player.set_game_mode(dice.one(&MODES)),
                6 => player.kill(),
                7 => player.respawn(),
                8 => player.set_game_mode(GameMode::Survival),
                9 => {
                    player.teleport(SPAWN);
                    &mut player
                }
                _ => &mut player,
            };
        }
    }
}

fn act(server: &mut TestServer, dice: &mut Dice, id: PlayerId, other: PlayerId) {
    let held = server.player(id).and_then(|session| {
        let held = session.inventory().held()?;
        Some(HeldItem {
            network_id: held.network_id,
            count: held.count,
            metadata: held.metadata,
            block_runtime_id: held.block_runtime_id,
            stack_id: 0,
        })
    });
    let use_item = held.map(|held| UseItem {
        action: dice.below(4) as i32,
        trigger: dice.below(3) as u8,
        position: dice.block(),
        face: dice.below(8) as u8,
        hotbar_slot: dice.one(&[0, 0, 0, 8, -1, 300]),
        hand: 0,
        held,
        player_position: dice.point(),
        clicked_position: dice.point(),
        block_runtime_id: 0,
        prediction: 1,
    });
    match dice.below(8) {
        0..4 => {
            let action = BlockAction {
                action: dice.one(&[0, 1, 2, 6, 18, 26, 27]),
                position: dice.block(),
                face: dice.below(9) as i32 - 1,
            };
            let (point, turn) = (dice.point(), dice.point());
            let flags = u128::from(dice.below(u32::MAX)) << dice.below(60);
            server.input(id, |input| {
                input.position = point;
                [input.pitch, input.yaw, input.head_yaw] = turn;
                input.flags = flags;
                input.use_item = use_item;
                input.block_actions = vec![action; 2];
            });
        }
        4 | 5 => {
            if let Some(use_item) = use_item {
                let transaction = InventoryTransaction::UseItem(use_item);
                server.send(id, GamePacket::InventoryTransaction(transaction));
            }
        }
        6 => {
            let hotbar_slot = dice.one(&[0, 8, -1, i32::MAX]);
            let target = dice.one(&[id, other, 0, u64::MAX]);
            let attack = InventoryTransaction::Attack {
                target,
                hotbar_slot,
            };
            let released = InventoryTransaction::ReleaseItem;
            let transaction = if dice.below(2) == 0 { attack } else { released };
            server.send(id, GamePacket::InventoryTransaction(transaction));
        }
        _ => {
            let action = dice.one(&[6, 7, 26]);
            let runtime_id = id;
            server.send(
                id,
                GamePacket::PlayerAction(PlayerAction { runtime_id, action }),
            );
        }
    }
}

#[test]
fn no_mix_of_hostile_actions_breaks_the_game() {
    for seed in 1..=2 {
        let modules = Modules::default().with(move || Whim(seed));
        let mut setup = modules.prepare().unwrap();
        let modules = with_features(modules, &mut setup, |_| true).unwrap();
        let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
        server.start();
        let ids = [server.join("Ana"), server.join("Leo")];
        server.ticks(20);
        let mut dice = Dice(seed * 77_777 + 1);
        for round in 0..ROUNDS {
            for (id, other) in [(ids[0], ids[1]), (ids[1], ids[0])] {
                act(&mut server, &mut dice, id, other);
                let session = server.player(id).unwrap();
                let numbers = session.position().into_iter().chain(session.rotation());
                assert!(numbers.chain([session.health()]).all(f32::is_finite));
                assert!(session.is_alive() || session.bed().is_none());
                server.packets(id);
            }
            server.tick();
            assert!(!server.level_mut().take_stop(), "{seed} {round}");
        }
    }
}
