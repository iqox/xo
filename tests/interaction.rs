use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    BlockEffect, Containers, DroppedItems, PlayOutcome, PlaySession, PlaySettings,
    TICKS_BETWEEN_USES, used_block,
};
use xo_protocol::{
    CreativeContent, CreativeItem, GameMode, GamePacket, HeldItem, INPUT_START_SNEAKING,
    InventoryTransaction, ItemStack, PlayerAuthInput, SlotRef, SpawnCatalog, StackAction,
    StackRequest, TRIGGER_SIMULATION_TICK, USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_BLOCK, UseItem,
};
use xo_world::{BlockUpgrades, Column, World};

const AT: [i32; 3] = [3, 64, 3];
const ABOVE: [i32; 3] = [3, 65, 3];
const BESIDE: [i32; 3] = [4, 64, 3];
const EAST: u8 = 5;

fn vanilla() -> SpawnCatalog {
    static CATALOG: LazyLock<SpawnCatalog> =
        LazyLock::new(|| xo_vanilla::load().unwrap_or_default());
    CATALOG.clone()
}

fn variant(name: &str, changes: &[(&str, NbtTag)]) -> u32 {
    let name = format!("minecraft:{name}");
    let blocks = vanilla().blocks;
    let mut states = blocks
        .default_state(&name)
        .and_then(|block| blocks.state(block))
        .map(|state| state.states.clone())
        .unwrap_or_default();
    for (key, value) in changes {
        assert!(states.contains_key(*key), "{name} has no {key}");
        states.insert((*key).to_owned(), value.clone());
    }
    let found = blocks.hash(&name, &states);
    assert!(found.is_some(), "{name} {changes:?} is not in the palette");
    found.unwrap_or_default()
}

fn block(name: &str) -> u32 {
    variant(name, &[])
}

fn open(name: &str, is_open: i8) -> u32 {
    variant(name, &[("open_bit", NbtTag::Byte(is_open))])
}

fn door(name: &str, is_upper: i8, is_open: i8) -> u32 {
    variant(
        name,
        &[
            ("upper_block_bit", NbtTag::Byte(is_upper)),
            ("open_bit", NbtTag::Byte(is_open)),
        ],
    )
}

fn floor() -> Vec<u32> {
    let mut layers = vec![block("air"); 127];
    layers.push(block("stone"));
    layers
}

struct Player {
    session: PlaySession,
    containers: Containers,
    dropped: DroppedItems,
    world: World,
    out: Vec<GamePacket>,
}

impl Player {
    fn new(game_mode: GameMode, edits: &[([i32; 3], u32)]) -> Self {
        let mut world = World::flat(block("air"), &floor());
        world.load([0, 0], world.generate([0, 0]));
        for (position, block) in edits {
            assert_eq!(world.set(*position, *block), Ok(()));
        }
        let stone = ItemStack {
            network_id: 5,
            count: 1,
            metadata: 0,
            block_runtime_id: block("stone").cast_signed(),
            nbt: None,
        };
        let catalog = SpawnCatalog {
            creative: Arc::new(CreativeContent {
                groups: Vec::new(),
                items: vec![CreativeItem {
                    network_id: 1,
                    item: stone,
                    group_index: 0,
                }],
                shield_runtime_id: 0,
            }),
            ..vanilla()
        };
        let settings = PlaySettings {
            runtime_id: 1,
            game_mode,
            position: [0.5, 64.0, 0.5],
            chunk_radius: 4,
            max_chunk_radius: 8,
        };
        Self {
            session: PlaySession::new(settings, &catalog),
            containers: Containers::new(catalog.clone()),
            dropped: DroppedItems::new(catalog.clone()),
            world,
            out: Vec::new(),
        }
    }

    fn handle(&mut self, packet: GamePacket) -> PlayOutcome {
        self.out.clear();
        self.session.handle(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            &mut |_: [i32; 3], _: &[xo_protocol::CollisionBox]| false,
            packet,
            &mut self.out,
        )
    }

    fn hold_stone(&mut self) {
        let slot = |container, slot, stack_id| SlotRef {
            container,
            dynamic_id: None,
            slot,
            stack_id,
        };
        self.handle(GamePacket::ItemStackRequest(vec![StackRequest {
            id: -1,
            actions: vec![
                StackAction::CraftCreative {
                    creative_id: 1,
                    crafts: 1,
                },
                StackAction::Take {
                    count: 1,
                    source: slot(60, 50, -1),
                    destination: slot(28, 0, 0),
                },
            ],
        }]));
        assert!(self.session.inventory().held().is_some());
    }

    fn sneak(&mut self) {
        self.handle(GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
            flags: 1 << INPUT_START_SNEAKING,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            position: [0.5, 65.62, 0.5],
            tick: 1,
            use_item: None,
            stack_request: None,
            block_actions: Vec::new(),
        })));
        assert!(self.session.pose().sneaking);
    }

    fn flooded(first: u32) -> Self {
        let blocks = vanilla().blocks;
        let layer = |block| {
            let mut column = Column::empty(crate::block("air"));
            column.set(AT, block);
            column.to_disk([0, 0], &blocks).unwrap_or_default()
        };
        let records: Vec<(Vec<u8>, Vec<u8>)> = layer(first)
            .into_iter()
            .zip(layer(crate::block("water")))
            .filter_map(|(first, second)| {
                let mut value = first.value?.to_vec();
                if first.key.get(8) == Some(&0x2f) {
                    value[1] = 2;
                    value.extend(&second.value?[3..]);
                }
                Some((first.key, value))
            })
            .collect();
        let stored = records
            .iter()
            .map(|(key, value)| (key.as_slice(), value.as_slice()));
        let column = Column::from_disk(
            [0, 0],
            crate::block("air"),
            &blocks,
            &BlockUpgrades::default(),
            stored,
        );
        let Ok(Some(column)) = column else {
            unreachable!("{column:?}")
        };
        let mut player = Self::new(GameMode::Creative, &[]);
        player.world = World::flat(crate::block("air"), &[]);
        player.world.load([0, 0], column);
        player
    }

    fn told(&self) -> Vec<(u32, u32)> {
        self.out
            .iter()
            .filter_map(|packet| match packet {
                GamePacket::UpdateBlock(update) if update.position == AT => {
                    Some((update.layer, update.block))
                }
                _ => None,
            })
            .collect()
    }

    fn click_with(&mut self, position: [i32; 3], trigger: u8) -> PlayOutcome {
        self.act(USE_ITEM_CLICK_BLOCK, position, trigger)
    }

    fn act(&mut self, action: i32, position: [i32; 3], trigger: u8) -> PlayOutcome {
        let network_id = self
            .session
            .inventory()
            .held()
            .map_or(0, |held| held.network_id);
        self.handle(GamePacket::InventoryTransaction(
            InventoryTransaction::UseItem(UseItem {
                action,
                trigger,
                position,
                face: EAST,
                hotbar_slot: 0,
                hand: 0,
                held: HeldItem {
                    network_id,
                    count: 1,
                    metadata: 0,
                    block_runtime_id: 0,
                    stack_id: 2,
                },
                player_position: [0.5, 65.62, 0.5],
                clicked_position: [1.0, 0.5, 0.5],
                block_runtime_id: 0,
                prediction: 1,
            }),
        ))
    }

    fn click(&mut self, position: [i32; 3]) -> PlayOutcome {
        for _ in 0..TICKS_BETWEEN_USES {
            self.session.tick(&self.world, &mut Vec::new());
        }
        self.click_with(position, 1)
    }

    fn block(&self, position: [i32; 3]) -> u32 {
        self.world.block(position).unwrap_or_default()
    }

    fn was_told(&self, position: [i32; 3]) -> bool {
        let block = self.block(position);
        self.out.iter().any(|packet| {
            matches!(packet, GamePacket::UpdateBlock(update)
                if update.position == position && update.block == block)
        })
    }
}

#[test]
fn each_family_moves_with_its_own_sound() {
    for (name, opening, closing) in [
        ("wooden_door", "door.open", "door.close"),
        ("waxed_copper_door", "door.open", "door.close"),
        ("trapdoor", "trapdoor.open", "trapdoor.close"),
        ("copper_trapdoor", "trapdoor.open", "trapdoor.close"),
        ("fence_gate", "fence_gate.open", "fence_gate.close"),
        ("lever", "power.on", "power.off"),
    ] {
        let blocks = vanilla().blocks;
        let [shut, opened] = [0, 1].map(|is_open| open(name, is_open));
        for (from, to, sound) in [(shut, opened, opening), (opened, shut, closing)] {
            let used = used_block(&blocks, from, 180.0);
            assert_eq!(used.map(|used| used.sound), Some(sound), "{name}");
            let data = if name == "lever" {
                -1
            } else {
                to.cast_signed()
            };
            if name != "fence_gate" {
                assert_eq!(used.map(|used| used.block), Some(to), "{name}");
                assert_eq!(used.map(|used| used.data), Some(data), "{name}");
            }
        }
    }
    for name in ["stone", "iron_door", "iron_trapdoor", "oak_fence", "air"] {
        assert_eq!(used_block(&vanilla().blocks, block(name), 0.0), None);
    }
    assert_eq!(used_block(&vanilla().blocks, 0xdead_beef, 0.0), None);
}

#[test]
fn a_gate_opens_away_from_the_player() {
    let gate = |facing: &str, is_open| {
        variant(
            "fence_gate",
            &[
                (
                    "minecraft:cardinal_direction",
                    NbtTag::String(facing.to_owned()),
                ),
                ("open_bit", NbtTag::Byte(is_open)),
            ],
        )
    };
    let used = |gate, yaw| used_block(&vanilla().blocks, gate, yaw).map(|used| used.block);
    assert_eq!(used(gate("south", 0), 0.0), Some(gate("south", 1)));
    assert_eq!(used(gate("north", 0), 0.0), Some(gate("south", 1)));
    assert_eq!(used(gate("east", 0), 0.0), Some(gate("east", 1)));
    assert_eq!(used(gate("north", 1), 0.0), Some(gate("north", 0)));
}

#[test]
fn both_halves_of_a_door_move_together() {
    for clicked in [AT, ABOVE] {
        let mut player = Player::new(
            GameMode::Creative,
            &[
                (AT, door("wooden_door", 0, 0)),
                (ABOVE, door("wooden_door", 1, 0)),
            ],
        );
        for is_open in [1, 0] {
            let outcome = player.click(clicked);
            assert_eq!(player.block(AT), door("wooden_door", 0, is_open));
            assert_eq!(player.block(ABOVE), door("wooden_door", 1, is_open));
            assert_eq!(outcome.changed.len(), 2);
            assert!(player.was_told(AT) && player.was_told(ABOVE));
            let sound = if is_open == 1 {
                "door.open"
            } else {
                "door.close"
            };
            assert!(matches!(
                outcome.effects[..],
                [BlockEffect::Used { position, sound: played, .. }]
                    if position == clicked && played == sound
            ));
        }
    }
}

#[test]
fn a_door_on_top_of_another_stays_as_it_was() {
    let top = [3, 66, 3];
    let mut player = Player::new(
        GameMode::Creative,
        &[
            (AT, door("wooden_door", 0, 0)),
            (ABOVE, door("wooden_door", 1, 0)),
            (top, door("wooden_door", 0, 0)),
            ([3, 67, 3], door("wooden_door", 1, 0)),
        ],
    );
    let opened = player.click(ABOVE);
    assert_eq!(opened.changed[..2], [ABOVE, AT]);
    assert_ne!(player.block(top), door("wooden_door", 0, 1));
}

#[test]
fn sneaking_places_the_held_block_and_an_empty_hand_still_opens() {
    let edits = [(AT, open("trapdoor", 0))];
    let mut player = Player::new(GameMode::Creative, &edits);
    player.hold_stone();
    player.click(AT);
    assert_eq!(player.block(AT), open("trapdoor", 1));
    assert_eq!(player.block(BESIDE), block("air"));
    player.sneak();
    player.click(AT);
    assert_eq!(player.block(AT), open("trapdoor", 1));
    assert_eq!(player.block(BESIDE), block("stone"));

    let mut player = Player::new(GameMode::Creative, &edits);
    player.sneak();
    player.click(AT);
    assert_eq!(player.block(AT), open("trapdoor", 1));
}

#[test]
fn every_mode_opens_except_spectator() {
    for (mode, is_open) in [
        (GameMode::Survival, 1),
        (GameMode::Adventure, 1),
        (GameMode::Spectator, 0),
    ] {
        let mut player = Player::new(mode, &[(AT, open("trapdoor", 0))]);
        player.click(AT);
        assert_eq!(player.block(AT), open("trapdoor", is_open), "{mode:?}");
    }
}

#[test]
fn repeated_and_distant_clicks_move_nothing() {
    let far = [14, 64, 14];
    let shut = open("trapdoor", 0);
    let mut player = Player::new(GameMode::Creative, &[(AT, shut), (far, shut)]);
    player.hold_stone();
    let refused = player.click_with(AT, TRIGGER_SIMULATION_TICK);
    assert!(refused.changed.is_empty() && refused.effects.is_empty());
    assert_eq!(player.block(BESIDE), block("air"));
    assert!(player.was_told(AT));
    assert!(player.click(far).changed.is_empty());
    assert!(player.was_told(far));

    assert_eq!(player.click_with(AT, 1).changed, [AT]);
    assert!(player.click_with(AT, 1).changed.is_empty());
    assert_eq!(player.block(AT), open("trapdoor", 1));
    for _ in 0..TICKS_BETWEEN_USES {
        assert!(player.click_with(AT, 1).changed.is_empty());
        player.session.tick(&player.world, &mut Vec::new());
    }
    assert_eq!(player.click_with(AT, 1).changed, [AT]);
}

#[test]
fn what_stood_on_a_trapdoor_falls_when_it_opens() {
    let trapdoor = variant("trapdoor", &[("upside_down_bit", NbtTag::Byte(1))]);
    let torch = variant(
        "torch",
        &[("torch_facing_direction", NbtTag::String("top".to_owned()))],
    );
    let mut player = Player::new(GameMode::Creative, &[(AT, trapdoor), (ABOVE, torch)]);
    let outcome = player.click(AT);
    assert_eq!(outcome.changed, [AT, ABOVE]);
    assert_eq!(player.block(ABOVE), block("air"));
}

#[test]
fn iron_does_not_open_by_hand_and_takes_a_block_beside_it() {
    let shut = open("iron_trapdoor", 0);
    let mut player = Player::new(GameMode::Creative, &[(AT, shut)]);
    player.hold_stone();
    player.click(AT);
    assert_eq!(player.block(AT), shut);
    assert_eq!(player.block(BESIDE), block("stone"));
}

#[test]
fn a_waterlogged_block_keeps_its_water_until_another_takes_its_place() {
    let [shut, opened] = [open("trapdoor", 0), open("trapdoor", 1)];
    let mut player = Player::flooded(shut);
    player.click(AT);
    assert_eq!(player.told(), [(0, opened), (1, block("water"))]);
    let outcome = player.act(USE_ITEM_BREAK_BLOCK, AT, 1);
    assert_eq!(outcome.changed, [AT]);
    assert_eq!(player.told(), [(0, block("water")), (1, block("air"))]);

    let mut player = Player::flooded(block("seagrass"));
    player.hold_stone();
    player.click(AT);
    assert_eq!(player.block(AT), block("stone"));
    assert_eq!(player.told().last(), Some(&(1, block("air"))));
}

#[test]
fn a_waterlogged_barrel_gives_back_what_it_held() {
    let mut player = Player::flooded(block("barrel"));
    let compound = |fields: Vec<(&str, NbtTag)>| {
        let fields = fields.into_iter();
        NbtTag::Compound(fields.map(|(name, tag)| (name.to_owned(), tag)).collect())
    };
    let diamonds = compound(vec![
        ("Slot", NbtTag::Byte(0)),
        ("Name", NbtTag::String("minecraft:diamond".to_owned())),
        ("Count", NbtTag::Byte(3)),
        ("Damage", NbtTag::Short(0)),
    ]);
    let data = compound(vec![
        ("id", NbtTag::String("Barrel".to_owned())),
        ("Items", NbtTag::List(vec![diamonds])),
    ]);
    assert_eq!(player.world.set_block_data(AT, data), Ok(()));
    player.act(USE_ITEM_BREAK_BLOCK, AT, 1);
    assert_eq!(player.block(AT), block("water"));
    let counts: Vec<u16> = player
        .dropped
        .iter()
        .map(|(_, item)| item.stack().count)
        .collect();
    assert_eq!(counts, [3]);
}
