use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    BlockEffect, Containers, DroppedItems, Placing, PlayOutcome, PlaySession, PlaySettings,
    attached_block, hinged_door, is_supported, oriented_block, upper_half,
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

fn placing(face: u8, pitch: f32) -> Placing {
    Placing {
        face,
        clicked: [0.5; 3],
        feet: [10.5, 64.0, 10.5],
        pitch,
        yaw: 0.0,
        sneaking: false,
        target: [0, 64, 0],
    }
}

fn stands_on(plant: u32, base: u32) -> bool {
    let vanilla = vanilla();
    is_supported(&vanilla.blocks, &vanilla.collision, plant, &|side| {
        Some(match side {
            DOWN => base,
            UP => upper_half(&vanilla.blocks, plant).unwrap_or(block("air")),
            _ => block("air"),
        })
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
        (
            "wooden_door iron_door",
            "stone glass farmland",
            "air oak_fence torch oak_leaves",
        ),
        ("nether_wart", "soul_sand", "air soul_soil dirt"),
        ("reeds", "reeds sand dirt grass_block", "air stone farmland"),
        ("cactus", "cactus sand red_sand", "air dirt stone"),
        (
            "bamboo bamboo_sapling",
            "bamboo dirt sand gravel",
            "air stone",
        ),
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
            "candle red_candle flower_pot",
            "stone oak_fence",
            "air torch",
        ),
        ("cake candle_cake red_candle_cake", "stone torch", "air"),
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
        attached_block(
            &vanilla.blocks,
            &vanilla.collision,
            block("torch"),
            &placing(face, 0.0),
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
    containers: Containers,
    dropped: DroppedItems,
    world: World,
    out: Vec<GamePacket>,
}

impl Player {
    fn new(held: &str, x: f32, edits: &[([i32; 3], u32)]) -> Self {
        let mut layers = vec![block("air"); 127];
        layers.push(block("dirt"));
        let mut world = World::flat(block("air"), &layers);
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
            containers: Containers::new(catalog.clone()),
            dropped: DroppedItems::new(catalog.clone()),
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
        self.session.handle(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            &mut |_: [i32; 3], _: &[xo_protocol::CollisionBox]| false,
            packet,
            &mut self.out,
        )
    }

    fn use_item(&mut self, action: i32, position: [i32; 3], face: u8) -> PlayOutcome {
        self.handle(GamePacket::InventoryTransaction(
            InventoryTransaction::UseItem(UseItem {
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
        ))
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

fn attached(name: &str, at: &Placing, around: &[(u8, &str)]) -> Option<u32> {
    let vanilla = vanilla();
    let neighbour = |side| {
        let found = around.iter().find(|(place, _)| *place == side);
        Some(block(found.map_or("air", |(_, name)| name)))
    };
    let turned = oriented_block(&vanilla.blocks, block(name), at);
    attached_block(&vanilla.blocks, &vanilla.collision, turned, at, &neighbour)
}

#[test]
fn blocks_on_a_face_need_that_face() {
    for name in ["stone_button", "lever"] {
        for face in 0..6_u8 {
            let at = placing(face, 0.0);
            let base = face ^ 1;
            assert!(attached(name, &at, &[(base, "stone")]).is_some(), "{name}");
            for wrong in ["air", "oak_leaves", "oak_fence"] {
                assert!(attached(name, &at, &[(base, wrong)]).is_none(), "{name}");
            }
            assert!(attached(name, &at, &[(face, "stone")]).is_none(), "{name}");
        }
    }
}

#[test]
fn ladders_lanterns_and_bells_choose_their_side() {
    let ladder = |face: i32| Some(variant("ladder", "facing_direction", NbtTag::Int(face)));
    let at = |face| placing(face, 0.0);
    assert_eq!(attached("ladder", &at(EAST), &[(4, "stone")]), ladder(5));
    assert_eq!(attached("ladder", &at(UP), &[(3, "stone")]), ladder(2));
    assert_eq!(attached("ladder", &at(UP), &[(DOWN, "stone")]), None);

    let lantern = |hangs| Some(variant("lantern", "hanging", NbtTag::Byte(hangs)));
    let between = [(UP, "stone"), (DOWN, "stone")];
    assert_eq!(attached("lantern", &at(DOWN), &between), lantern(1));
    assert_eq!(attached("lantern", &at(UP), &between), lantern(0));
    assert_eq!(
        attached("lantern", &placing(2, -20.0), &between),
        lantern(1)
    );
    assert_eq!(attached("lantern", &placing(2, 20.0), &between), lantern(0));
    for chain in ["iron_chain", "oak_fence"] {
        assert_eq!(attached("lantern", &at(UP), &[(UP, chain)]), lantern(1));
    }
    assert_eq!(attached("lantern", &at(DOWN), &[(UP, "fence_gate")]), None);

    let attachment = |around: &[(u8, &str)]| {
        let bell = attached("bell", &at(NORTH), around)?;
        let states = &vanilla().blocks.state(bell)?.states.clone();
        states.get("attachment").cloned()
    };
    let named = |name: &str| Some(NbtTag::String(name.to_owned()));
    assert_eq!(attachment(&[(3, "stone")]), named("side"));
    assert_eq!(attachment(&[(3, "stone"), (2, "stone")]), named("multiple"));
    assert_eq!(attachment(&[(2, "stone")]), None);
}

#[test]
fn a_rod_on_the_tip_of_another_faces_it() {
    let rod = |facing: i32| variant("end_rod", "facing_direction", NbtTag::Int(facing));
    let vanilla = vanilla();
    let place = |behind: u32| {
        attached_block(
            &vanilla.blocks,
            &vanilla.collision,
            rod(1),
            &placing(UP, 0.0),
            &|side| Some(if side == DOWN { behind } else { block("air") }),
        )
    };
    assert_eq!(place(rod(1)), Some(rod(0)));
    assert_eq!(place(rod(0)), Some(rod(1)));
    assert_eq!(place(block("stone")), Some(rod(1)));
}

#[test]
fn a_cactus_breaks_beside_a_solid_block() {
    let cactus = block("cactus");
    let sand = block("sand");
    let mut player = Player::new("stone", 0.5, &[([3, 63, 3], sand), ([3, 64, 3], cactus)]);
    player.place([4, 63, 3], UP);
    assert_eq!(player.block([4, 64, 3]), block("stone"));
    assert_eq!(player.block([3, 64, 3]), block("air"));
}

#[test]
fn a_button_falls_with_its_wall_and_tall_bamboo_with_its_soil() {
    let button = variant("stone_button", "facing_direction", NbtTag::Int(5));
    let bamboo = block("bamboo");
    let mut player = Player::new(
        "stone",
        0.5,
        &[
            ([3, 64, 3], block("stone")),
            ([4, 64, 3], button),
            ([2, 64, 1], bamboo),
            ([2, 65, 1], bamboo),
        ],
    );
    player.dig([4, 63, 3]);
    assert_eq!(player.block([4, 64, 3]), button);
    player.dig([3, 64, 3]);
    assert_eq!(player.block([4, 64, 3]), block("air"));
    player.dig([2, 63, 1]);
    assert_eq!(player.block([2, 65, 1]), block("air"));
}

fn upper(name: &str) -> u32 {
    let found = upper_half(&vanilla().blocks, block(name));
    assert!(found.is_some(), "{name} has no upper half");
    found.unwrap_or_default()
}

fn byte(block: u32, key: &str) -> Option<NbtTag> {
    vanilla().blocks.state(block)?.states.get(key).cloned()
}

#[test]
fn only_two_high_blocks_have_an_upper_half() {
    for name in ["wooden_door", "sunflower", "tall_grass", "large_fern"] {
        assert_eq!(byte(upper(name), "upper_block_bit"), Some(NbtTag::Byte(1)));
    }
    for name in ["stone", "trapdoor", "pitcher_crop", "short_grass"] {
        assert_eq!(upper_half(&vanilla().blocks, block(name)), None, "{name}");
    }
}

#[test]
fn a_door_is_hung_beside_the_wall_or_away_from_the_other_door() {
    let vanilla = vanilla();
    let hinge = |yaw: f32, clicked: [f32; 3], around: &[([i32; 3], &str)]| {
        let door = hinged_door(
            &vanilla.blocks,
            &vanilla.collision,
            block("wooden_door"),
            &Placing {
                clicked,
                yaw,
                sneaking: false,
                ..placing(UP, 0.0)
            },
            &|position| {
                let found = around.iter().find(|(place, _)| *place == position);
                Some(block(found.map_or("air", |(_, name)| name)))
            },
        );
        door.and_then(|door| byte(door, "door_hinge_bit"))
    };
    let left = Some(NbtTag::Byte(0));
    let right = Some(NbtTag::Byte(1));
    let middle = [0.5, 1.0, 0.5];
    assert_eq!(hinge(180.0, middle, &[([1, 64, 0], "stone")]), right);
    assert_eq!(hinge(180.0, middle, &[([1, 65, 0], "stone")]), right);
    assert_eq!(hinge(180.0, middle, &[([-1, 64, 0], "stone")]), left);
    assert_eq!(hinge(180.0, middle, &[([-1, 64, 0], "iron_door")]), right);
    assert_eq!(hinge(0.0, middle, &[([1, 64, 0], "iron_door")]), right);
    for (yaw, clicked, expected) in [
        (180.0, [0.9, 1.0, 0.5], &right),
        (180.0, [0.1, 1.0, 0.5], &left),
        (0.0, [0.1, 1.0, 0.5], &right),
        (90.0, [0.5, 1.0, 0.1], &right),
        (-90.0, [0.5, 1.0, 0.9], &right),
        (-90.0, [0.5, 1.0, 0.1], &left),
    ] {
        assert_eq!(&hinge(yaw, clicked, &[]), expected, "{yaw} {clicked:?}");
    }
}

#[test]
fn doors_and_tall_plants_are_placed_and_broken_whole() {
    for name in ["wooden_door", "sunflower"] {
        for half in [64, 65] {
            let mut player = Player::new(name, 0.5, &[]);
            let outcome = player.place([3, 63, 3], UP);
            assert_eq!(outcome.changed, [[3, 64, 3], [3, 65, 3]]);
            assert_eq!(outcome.effects.len(), 1);
            let [lower, upper] = [64, 65].map(|y| player.block([3, y, 3]));
            assert!(player.was_told([3, 64, 3], lower));
            assert!(player.was_told([3, 65, 3], upper));
            assert_eq!(upper_half(&vanilla().blocks, lower), Some(upper));

            let outcome = player.dig([3, half, 3]);
            assert_eq!(outcome.changed.len(), 2);
            for y in [64, 65] {
                assert_eq!(player.block([3, y, 3]), block("air"));
                assert!(player.was_told([3, y, 3], block("air")));
            }
        }
        let mut player = Player::new(name, 0.5, &[]);
        player.place([3, 63, 3], UP);
        assert_eq!(player.dig([3, 63, 3]).changed.len(), 3);
    }
}

#[test]
fn a_door_that_does_not_fit_leaves_nothing() {
    let stone = block("stone");
    let mut player = Player::new("wooden_door", 0.5, &[([3, 65, 3], stone)]);
    assert!(player.place([3, 63, 3], UP).changed.is_empty());
    assert_eq!(player.block([3, 64, 3]), block("air"));
    assert!(player.was_told([3, 64, 3], block("air")));
    assert!(player.was_told([3, 65, 3], stone));

    let mut player = Player::new("wooden_door", 0.5, &[([3, 64, 3], stone)]);
    assert!(player.place([3, 64, 3], EAST).changed.is_empty());
}

#[test]
fn a_plant_over_half_of_another_removes_its_other_half() {
    let mut player = Player::new(
        "stone",
        0.5,
        &[
            ([3, 64, 3], block("tall_grass")),
            ([3, 65, 3], upper("tall_grass")),
        ],
    );
    player.place([3, 64, 3], UP);
    assert_eq!(player.block([3, 64, 3]), block("stone"));
    assert_eq!(player.block([3, 65, 3]), block("air"));
}

#[test]
fn fences_join_when_placed_and_part_when_broken() {
    let mut player = Player::new("oak_fence", 0.5, &[]);
    let alone = connected(&[]);
    player.place([3, 63, 3], UP);
    let placed = player.place([4, 63, 3], UP);
    assert_eq!(player.block([3, 64, 3]), connected(&["east"]));
    assert_eq!(player.block([4, 64, 3]), connected(&["west"]));
    assert!(player.was_told([3, 64, 3], connected(&["east"])));
    assert_eq!(placed.changed, [[4, 64, 3], [3, 64, 3]]);
    assert_eq!(placed.effects.len(), 1);

    let broken = player.dig([4, 64, 3]);
    assert_eq!(player.block([3, 64, 3]), alone);
    assert_eq!(broken.effects.len(), 1);
}

fn connected(sides: &[&str]) -> u32 {
    let blocks = vanilla().blocks;
    let mut states = blocks
        .state(block("oak_fence"))
        .map(|state| state.states.clone())
        .unwrap_or_default();
    for side in ["north", "south", "west", "east"] {
        states.insert(
            format!("minecraft:connection_{side}"),
            NbtTag::Byte(i8::from(sides.contains(&side))),
        );
    }
    blocks
        .hash("minecraft:oak_fence", &states)
        .unwrap_or_default()
}

#[test]
fn a_post_runs_down_a_whole_column_of_walls_and_back() {
    let straight = |height: &str, post| {
        let blocks = vanilla().blocks;
        let mut states = blocks
            .state(block("cobblestone_wall"))
            .map(|state| state.states.clone())
            .unwrap_or_default();
        for (side, height) in [
            ("north", height),
            ("south", height),
            ("west", "none"),
            ("east", "none"),
        ] {
            states.insert(
                format!("wall_connection_type_{side}"),
                NbtTag::String(height.to_owned()),
            );
        }
        states.insert("wall_post_bit".to_owned(), NbtTag::Byte(post));
        let found = blocks.hash("minecraft:cobblestone_wall", &states);
        assert!(found.is_some());
        found.unwrap_or_default()
    };
    let column = -60..64;
    let mut edits = Vec::new();
    for y in column.clone() {
        let height = if y == 63 { "short" } else { "tall" };
        edits.push(([3, y, 3], straight(height, 0)));
        edits.push(([3, y, 2], block("stone")));
        edits.push(([3, y, 4], block("stone")));
        edits.push(([2, y, 3], block("air")));
        edits.push(([4, y, 3], block("air")));
    }
    let mut player = Player::new("torch", 0.5, &edits);
    let placed = player.place([3, 63, 3], UP);
    assert_eq!(player.block([3, 64, 3]), torch("top"));
    assert_eq!(placed.changed.len(), column.len() + 1);
    for y in column.clone() {
        let height = if y == 63 { "short" } else { "tall" };
        assert_eq!(player.block([3, y, 3]), straight(height, 1), "{y}");
    }
    let broken = player.dig([3, 64, 3]);
    assert_eq!(broken.changed.len(), column.len() + 1);
    assert_eq!(player.block([3, -60, 3]), straight("tall", 0));
}
