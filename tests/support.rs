use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    BlockEffect, PlayOutcome, PlaySession, PlaySettings, attached_torch, is_supported,
};
use xo_protocol::{
    CreativeContent, CreativeItem, GameMode, GamePacket, HeldItem, InventoryTransaction, ItemStack,
    SlotRef, SpawnCatalog, StackAction, StackRequest, USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_BLOCK,
    UseItem,
};
use xo_world::World;

const HOTBAR: u8 = 28;
const CREATED: u8 = 60;
const DOWN: u8 = 0;
const UP: u8 = 1;
const NORTH: u8 = 2;
const EAST: u8 = 5;

fn vanilla() -> SpawnCatalog {
    static CATALOG: LazyLock<SpawnCatalog> =
        LazyLock::new(|| xo_vanilla::load().unwrap_or_default());
    CATALOG.clone()
}

fn block(name: &str) -> u32 {
    let found = vanilla().blocks.default_state(&format!("minecraft:{name}"));
    assert!(found.is_some(), "{name} is not in the palette");
    found.unwrap_or_default()
}

fn variant(name: &str, key: &str, value: NbtTag) -> u32 {
    let blocks = vanilla().blocks;
    let mut states = blocks
        .state(block(name))
        .map(|state| state.states.clone())
        .unwrap_or_default();
    assert!(states.contains_key(key), "{name} has no {key}");
    states.insert(key.to_owned(), value);
    let found = blocks.hash(&format!("minecraft:{name}"), &states);
    assert!(found.is_some(), "{name} rejects {key}");
    found.unwrap_or_default()
}

fn torch(direction: &str) -> u32 {
    variant(
        "torch",
        "torch_facing_direction",
        NbtTag::String(direction.to_owned()),
    )
}

fn stands_on(plant: u32, base: u32) -> bool {
    let vanilla = vanilla();
    is_supported(&vanilla.blocks, &vanilla.collision, plant, &|side| {
        Some(if side == DOWN { base } else { block("air") })
    })
}

#[test]
fn every_block_needs_its_own_base() {
    for (blocks, good, bad) in [
        (
            "short_grass fern bush dandelion poppy oak_sapling tall_grass sunflower azalea",
            "grass_block dirt farmland mud podzol moss_block mycelium",
            "air stone sand glass torch short_grass",
        ),
        (
            "deadbush short_dry_grass",
            "sand red_sand dirt hardened_clay white_terracotta",
            "air stone gravel white_glazed_terracotta",
        ),
        ("wither_rose", "soul_sand netherrack dirt", "air stone sand"),
        (
            "crimson_roots warped_fungus",
            "crimson_nylium soul_soil dirt",
            "air netherrack",
        ),
        (
            "wheat carrots potatoes beetroot pumpkin_stem",
            "farmland",
            "air dirt grass_block",
        ),
        ("nether_wart", "soul_sand", "air soul_soil dirt"),
        ("reeds", "reeds sand dirt grass_block", "air stone farmland"),
        ("cactus", "cactus sand red_sand", "air dirt stone"),
        (
            "brown_mushroom redstone_wire torch redstone_torch soul_torch",
            "stone glass oak_fence cobblestone_wall farmland hopper",
            "air torch oak_leaves short_grass white_carpet",
        ),
        (
            "stone_pressure_plate",
            "stone oak_fence hopper cauldron",
            "air torch",
        ),
        (
            "rail golden_rail",
            "stone hopper cauldron",
            "air oak_fence torch",
        ),
        (
            "snow_layer",
            "stone oak_leaves soul_sand",
            "air ice oak_fence",
        ),
        (
            "white_carpet moss_carpet",
            "stone torch white_carpet",
            "air",
        ),
    ] {
        for name in blocks.split(' ') {
            for base in good.split(' ') {
                assert!(stands_on(block(name), block(base)), "{name} on {base}");
            }
            for base in bad.split(' ') {
                assert!(!stands_on(block(name), block(base)), "{name} on {base}");
            }
        }
    }
    for free in ["stone", "oak_fence", "glass", "oak_leaves"] {
        assert!(stands_on(block(free), block("air")));
    }
}

#[test]
fn the_shape_of_the_base_decides() {
    let half = |name: &str| NbtTag::String(name.to_owned());
    let slab = |name| variant("oak_slab", "minecraft:vertical_half", half(name));
    assert!(stands_on(block("torch"), slab("top")));
    assert!(!stands_on(block("torch"), slab("bottom")));
    let snow = |height| variant("snow_layer", "height", NbtTag::Int(height));
    assert!(stands_on(block("torch"), snow(7)));
    assert!(!stands_on(block("torch"), snow(3)));
    let upper = variant("tall_grass", "upper_block_bit", NbtTag::Byte(1));
    assert!(stands_on(upper, block("tall_grass")));
    assert!(!stands_on(upper, block("grass_block")));
}

#[test]
fn torches_turn_to_the_side_that_holds_them() {
    let vanilla = vanilla();
    let place = |face: u8, solid: &[(u8, &str)]| {
        attached_torch(
            &vanilla.blocks,
            &vanilla.collision,
            block("torch"),
            face,
            &|side| {
                let found = solid.iter().find(|(place, _)| *place == side);
                Some(block(found.map_or("air", |(_, name)| name)))
            },
        )
    };
    let west = EAST - 1;
    assert_eq!(place(UP, &[(DOWN, "stone")]), Some(torch("top")));
    assert_eq!(place(EAST, &[(west, "stone")]), Some(torch("west")));
    assert_eq!(place(NORTH, &[(NORTH + 1, "glass")]), Some(torch("south")));
    assert_eq!(
        place(EAST, &[(west, "torch"), (DOWN, "stone")]),
        Some(torch("top"))
    );
    assert_eq!(place(EAST, &[(west, "oak_fence")]), None);
    assert_eq!(place(UP, &[(DOWN, "torch")]), None);
    assert_eq!(place(DOWN, &[(UP, "stone")]), None);
}

struct Player {
    session: PlaySession,
    world: World,
    out: Vec<GamePacket>,
}

impl Player {
    fn new(held: &str, x: f32, edits: &[([i32; 3], u32)]) -> Self {
        let mut world = World::flat(block("air"), [block("dirt"), block("grass_block")]);
        for x in -2..=2 {
            for z in -2..=2 {
                world.load([x, z], world.generate([x, z]));
            }
        }
        for (position, block) in edits {
            assert_eq!(world.set(*position, *block), Ok(()));
        }
        let catalog = SpawnCatalog {
            creative: Arc::new(CreativeContent {
                groups: Vec::new(),
                items: vec![CreativeItem {
                    network_id: 1,
                    item: ItemStack {
                        network_id: 5,
                        count: 1,
                        metadata: 0,
                        block_runtime_id: block(held).cast_signed(),
                        nbt: None,
                    },
                    group_index: 0,
                }],
                shield_runtime_id: 0,
            }),
            ..vanilla()
        };
        let settings = PlaySettings {
            runtime_id: 1,
            game_mode: GameMode::Creative,
            position: [x, 64.0, 0.5],
            chunk_radius: 4,
            max_chunk_radius: 8,
        };
        let mut player = Self {
            session: PlaySession::new(settings, &catalog),
            world,
            out: Vec::new(),
        };
        let slot = |container, slot, stack_id| SlotRef {
            container,
            dynamic_id: None,
            slot,
            stack_id,
        };
        player.handle(GamePacket::ItemStackRequest(vec![StackRequest {
            id: -1,
            actions: vec![
                StackAction::CraftCreative {
                    creative_id: 1,
                    crafts: 1,
                },
                StackAction::Take {
                    count: 1,
                    source: slot(CREATED, 50, -1),
                    destination: slot(HOTBAR, 0, 0),
                },
            ],
        }]));
        assert!(player.session.inventory().held().is_some());
        player
    }

    fn handle(&mut self, packet: GamePacket) -> PlayOutcome {
        self.out.clear();
        self.session
            .handle(&mut self.world, &|_, _| false, packet, &mut self.out)
    }

    fn use_item(&mut self, action: i32, position: [i32; 3], face: u8) -> PlayOutcome {
        self.handle(GamePacket::InventoryTransaction(InventoryTransaction {
            use_item: Some(UseItem {
                action,
                trigger: 1,
                position,
                face,
                hotbar_slot: 0,
                hand: 0,
                held: HeldItem {
                    network_id: 5,
                    count: 1,
                    metadata: 0,
                    block_runtime_id: 0,
                    stack_id: 2,
                },
                player_position: [0.5, 65.62, 0.5],
                clicked_position: [0.5, 1.0, 0.5],
                block_runtime_id: 0,
                prediction: 1,
            }),
        }))
    }

    fn place(&mut self, clicked: [i32; 3], face: u8) -> PlayOutcome {
        self.use_item(USE_ITEM_CLICK_BLOCK, clicked, face)
    }

    fn dig(&mut self, position: [i32; 3]) -> PlayOutcome {
        self.use_item(USE_ITEM_BREAK_BLOCK, position, UP)
    }

    fn block(&self, position: [i32; 3]) -> u32 {
        self.world.block(position).unwrap_or_default()
    }

    fn was_told(&self, position: [i32; 3], block: u32) -> bool {
        self.out.iter().any(|packet| {
            matches!(packet, GamePacket::UpdateBlock(update)
                if update.position == position && update.block == block)
        })
    }
}

#[test]
fn torches_cannot_be_stacked() {
    let mut player = Player::new("torch", 0.5, &[]);
    let placed = player.place([3, 63, 3], UP);
    assert_eq!(player.block([3, 64, 3]), torch("top"));
    assert_eq!(placed.effects.len(), 1);

    let refused = player.place([3, 64, 3], UP);
    assert_eq!(player.block([3, 65, 3]), block("air"));
    assert!(refused.changed.is_empty() && refused.effects.is_empty());
    assert!(player.was_told([3, 65, 3], block("air")));
}

#[test]
fn breaking_the_base_breaks_what_stood_on_it() {
    let grass = block("short_grass");
    let mut player = Player::new(
        "stone",
        0.5,
        &[
            ([3, 64, 3], torch("top")),
            ([4, 63, 4], block("stone")),
            ([5, 64, 5], grass),
        ],
    );
    for (base, above) in [([3, 63, 3], torch("top")), ([5, 63, 5], grass)] {
        let outcome = player.dig(base);
        let top = [base[0], 64, base[2]];
        assert_eq!(player.block(top), block("air"));
        assert!(player.was_told(top, block("air")));
        assert_eq!(outcome.changed, [base, top]);
        assert_eq!(
            outcome.effects.last(),
            Some(&BlockEffect::Broken {
                position: top,
                block: above,
            })
        );
    }
}

#[test]
fn a_chain_falls_whole_and_spares_the_rest() {
    let cane = block("reeds");
    let mut edits: Vec<_> = (64..70).map(|y| ([3, y, 3], cane)).collect();
    edits.extend([
        ([4, 66, 3], block("stone")),
        ([4, 67, 3], torch("top")),
        ([2, 64, 3], block("stone")),
        ([2, 64, 4], torch("north")),
        ([1, 64, 3], torch("east")),
    ]);
    let mut player = Player::new("stone", 0.5, &edits);
    let outcome = player.dig([3, 65, 3]);
    assert_eq!(outcome.changed.len(), 5);
    assert_eq!(player.block([3, 64, 3]), cane);
    for y in 65..70 {
        assert_eq!(player.block([3, y, 3]), block("air"));
    }
    assert_eq!(player.block([4, 67, 3]), torch("top"));

    let outcome = player.dig([2, 64, 3]);
    assert_eq!(outcome.changed.len(), 3);
    assert_eq!(player.block([2, 64, 4]), block("air"));
    assert_eq!(player.block([1, 64, 3]), block("air"));
}

#[test]
fn keeps_blocks_whose_support_is_not_loaded() {
    let wall_torch = torch("east");
    let mut player = Player::new("stone", 42.5, &[([47, 64, 3], wall_torch)]);
    assert!(!player.world.is_loaded([3, 0]));
    let outcome = player.dig([47, 63, 3]);
    assert_eq!(outcome.changed, [[47, 63, 3]]);
    assert_eq!(player.block([47, 64, 3]), wall_torch);
}
