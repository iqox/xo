use std::ops::Deref;
use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    BlockEffect, PlayOutcome, PlaySession, PlaySettings, is_replaceable, merged_slab,
    oriented_block,
};
use xo_protocol::{
    BlockPalette, CreativeContent, CreativeItem, GameMode, GamePacket, HeldItem,
    InventoryTransaction, ItemStack, SlotRef, SpawnCatalog, StackAction, StackRequest, UseItem,
};
use xo_world::World;

const HOTBAR: u8 = 28;
const CREATED: u8 = 60;

struct Player {
    session: PlaySession,
    world: World,
}

impl Player {
    fn new(settings: PlaySettings, catalog: &SpawnCatalog, world: World) -> Self {
        Self {
            session: PlaySession::new(settings, catalog),
            world,
        }
    }

    fn handle(&mut self, packet: GamePacket, out: &mut Vec<GamePacket>) -> PlayOutcome {
        self.session
            .handle(&mut self.world, &|_, _| false, packet, out)
    }

    fn block(&self, position: [i32; 3]) -> u32 {
        self.world.block(position).unwrap_or_default()
    }
}

impl Deref for Player {
    type Target = PlaySession;

    fn deref(&self) -> &PlaySession {
        &self.session
    }
}

fn palette() -> Arc<BlockPalette> {
    static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
        Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
    });
    Arc::clone(&PALETTE)
}

fn block(name: &str) -> u32 {
    palette().default_state(name).unwrap_or_default()
}

fn variant(name: &str, changes: &[(&str, NbtTag)]) -> u32 {
    let palette = palette();
    let mut states = palette
        .state(block(name))
        .map(|state| state.states.clone())
        .unwrap_or_default();
    for (key, value) in changes {
        states.insert((*key).to_owned(), value.clone());
    }
    palette.hash(name, &states).unwrap_or_default()
}

fn with_int(name: &str, key: &str, value: i32) -> u32 {
    let tag = match state_of(block(name), key) {
        Some(NbtTag::Byte(_)) => NbtTag::Byte(i8::try_from(value).unwrap_or_default()),
        Some(NbtTag::Short(_)) => NbtTag::Short(i16::try_from(value).unwrap_or_default()),
        _ => NbtTag::Int(value),
    };
    variant(name, &[(key, tag)])
}

fn int_of(hash: u32, key: &str) -> Option<i32> {
    match state_of(hash, key)? {
        NbtTag::Byte(value) => Some(i32::from(value)),
        NbtTag::Short(value) => Some(i32::from(value)),
        NbtTag::Int(value) => Some(value),
        _ => None,
    }
}

fn text(value: &str) -> NbtTag {
    NbtTag::String(value.to_owned())
}

fn state_of(hash: u32, key: &str) -> Option<NbtTag> {
    palette().state(hash)?.states.get(key).cloned()
}

#[test]
fn orients_logs_along_the_clicked_axis() {
    let palette = palette();
    let log = block("minecraft:oak_log");
    for (face, axis) in [(0, "y"), (1, "y"), (2, "z"), (3, "z"), (4, "x"), (5, "x")] {
        let placed = oriented_block(&palette, log, face, [0.5; 3], 0.0);
        assert_eq!(
            state_of(placed, "pillar_axis"),
            Some(text(axis)),
            "face {face}"
        );
    }
}

#[test]
fn turns_cardinal_blocks_towards_the_player() {
    let palette = palette();
    let furnace = block("minecraft:furnace");
    for (yaw, facing) in [
        (0.0, "north"),
        (90.0, "east"),
        (180.0, "south"),
        (-90.0, "west"),
        (-180.0, "south"),
        (450.0, "east"),
    ] {
        let placed = oriented_block(&palette, furnace, 1, [0.5; 3], yaw);
        assert_eq!(
            state_of(placed, "minecraft:cardinal_direction"),
            Some(text(facing)),
            "yaw {yaw}"
        );
    }
}

#[test]
fn places_stairs_facing_away_and_upside_down_from_above() {
    let palette = palette();
    let stairs = block("minecraft:oak_stairs");
    let upright = oriented_block(&palette, stairs, 1, [0.5, 1.0, 0.5], 180.0);
    assert_eq!(int_of(upright, "weirdo_direction"), Some(3));
    assert_eq!(int_of(upright, "upside_down_bit"), Some(0));
    let flipped = oriented_block(&palette, stairs, 0, [0.5, 0.0, 0.5], 0.0);
    assert_eq!(int_of(flipped, "weirdo_direction"), Some(2));
    assert_eq!(int_of(flipped, "upside_down_bit"), Some(1));
    let side_top = oriented_block(&palette, stairs, 4, [0.0, 0.9, 0.5], -90.0);
    assert_eq!(int_of(side_top, "weirdo_direction"), Some(0));
    assert_eq!(int_of(side_top, "upside_down_bit"), Some(1));
}

#[test]
fn chooses_the_slab_half_from_the_click() {
    let palette = palette();
    let slab = block("minecraft:oak_slab");
    let half = |face: u8, y: f32| {
        state_of(
            oriented_block(&palette, slab, face, [0.5, y, 0.5], 0.0),
            "minecraft:vertical_half",
        )
    };
    assert_eq!(half(1, 1.0), Some(text("bottom")));
    assert_eq!(half(0, 0.0), Some(text("top")));
    assert_eq!(half(2, 0.7), Some(text("top")));
    assert_eq!(half(2, 0.3), Some(text("bottom")));
    let double = block("minecraft:oak_double_slab");
    assert_eq!(oriented_block(&palette, double, 0, [0.5; 3], 0.0), double);
}

#[test]
fn attaches_face_blocks_and_leaves_plain_blocks_alone() {
    let palette = palette();
    let cluster = oriented_block(
        &palette,
        block("minecraft:amethyst_cluster"),
        1,
        [0.5; 3],
        0.0,
    );
    assert_eq!(state_of(cluster, "minecraft:block_face"), Some(text("up")));
    let stone = block("minecraft:stone");
    assert_eq!(oriented_block(&palette, stone, 4, [0.5; 3], 33.0), stone);
    assert_eq!(
        oriented_block(&palette, 0xdead_beef, 4, [0.5; 3], 33.0),
        0xdead_beef
    );
}

#[test]
fn merges_opposite_halves_of_the_same_slab() {
    let palette = palette();
    let top = variant(
        "minecraft:oak_slab",
        &[("minecraft:vertical_half", text("top"))],
    );
    let bottom = block("minecraft:oak_slab");
    let Some(double) = merged_slab(&palette, bottom, top) else {
        unreachable!("opposite oak slabs merge");
    };
    assert_eq!(
        palette.state(double).map(|state| state.name.as_str()),
        Some("minecraft:oak_double_slab")
    );
    assert_eq!(merged_slab(&palette, bottom, bottom), None);
    assert_eq!(
        merged_slab(&palette, bottom, block("minecraft:spruce_slab")),
        None
    );
    assert_eq!(merged_slab(&palette, block("minecraft:stone"), top), None);

    let copper = "minecraft:waxed_exposed_cut_copper_slab";
    let copper_top = variant(copper, &[("minecraft:vertical_half", text("top"))]);
    let merged = merged_slab(&palette, block(copper), copper_top);
    assert_eq!(
        merged
            .and_then(|hash| palette.state(hash))
            .map(|state| state.name.as_str()),
        Some("minecraft:waxed_exposed_double_cut_copper_slab")
    );
}

#[test]
fn knows_which_blocks_can_be_replaced() {
    let palette = palette();
    for name in [
        "minecraft:air",
        "minecraft:short_grass",
        "minecraft:tall_grass",
        "minecraft:vine",
        "minecraft:light_block_7",
        "minecraft:snow_layer",
    ] {
        assert!(is_replaceable(&palette, block(name)), "{name}");
    }
    let deep_snow = with_int("minecraft:snow_layer", "height", 3);
    assert_ne!(deep_snow, 0);
    assert!(!is_replaceable(&palette, deep_snow));
    assert!(!is_replaceable(&palette, block("minecraft:stone")));
    assert!(!is_replaceable(&palette, 0xdead_beef));
}

fn catalog(held: u32) -> SpawnCatalog {
    SpawnCatalog {
        creative: Arc::new(CreativeContent {
            groups: Vec::new(),
            items: vec![CreativeItem {
                network_id: 1,
                item: ItemStack {
                    network_id: 5,
                    count: 1,
                    metadata: 0,
                    block_runtime_id: i32::from_ne_bytes(held.to_ne_bytes()),
                    nbt: None,
                },
                group_index: 0,
            }],
            shield_runtime_id: 0,
        }),
        blocks: palette(),
        ..SpawnCatalog::default()
    }
}

fn session(held: u32, edits: &[([i32; 3], u32)]) -> Player {
    let mut world = World::flat(
        block("minecraft:air"),
        [block("minecraft:stone"), block("minecraft:stone")],
    );
    for x in -2..=2 {
        for z in -2..=2 {
            world.load([x, z], world.generate([x, z]));
        }
    }
    for (position, block) in edits {
        assert_eq!(world.set(*position, *block), Ok(()));
    }
    let mut session = Player::new(
        PlaySettings {
            runtime_id: 1,
            game_mode: GameMode::Creative,
            position: [0.5, 64.0, 0.5],
            chunk_radius: 4,
            max_chunk_radius: 8,
        },
        &catalog(held),
        world,
    );
    let pick = StackRequest {
        id: -1,
        actions: vec![
            StackAction::CraftCreative {
                creative_id: 1,
                crafts: 1,
            },
            StackAction::Take {
                count: 1,
                source: SlotRef {
                    container: CREATED,
                    dynamic_id: None,
                    slot: 50,
                    stack_id: -1,
                },
                destination: SlotRef {
                    container: HOTBAR,
                    dynamic_id: None,
                    slot: 0,
                    stack_id: 0,
                },
            },
        ],
    };
    session.handle(GamePacket::ItemStackRequest(vec![pick]), &mut Vec::new());
    session
}

fn click(position: [i32; 3], face: u8, clicked_y: f32, held: u32) -> GamePacket {
    GamePacket::InventoryTransaction(InventoryTransaction {
        use_item: Some(UseItem {
            action: 0,
            trigger: 1,
            position,
            face,
            hotbar_slot: 0,
            hand: 0,
            held: HeldItem {
                network_id: 5,
                count: 1,
                metadata: 0,
                block_runtime_id: i32::from_ne_bytes(held.to_ne_bytes()),
                stack_id: 2,
            },
            player_position: [0.5, 65.62, 0.5],
            clicked_position: [0.5, clicked_y, 0.5],
            block_runtime_id: 0,
            prediction: 1,
        }),
    })
}

#[test]
fn places_into_replaceable_blocks_instead_of_beside_them() {
    let stone = block("minecraft:stone");
    let grass = block("minecraft:short_grass");
    let mut session = session(stone, &[([2, 64, 2], grass)]);
    session.handle(click([2, 64, 2], 1, 0.2, stone), &mut Vec::new());
    assert_eq!(session.block([2, 64, 2]), stone);
    assert_eq!(session.block([2, 65, 2]), block("minecraft:air"));

    session.handle(click([3, 63, 2], 1, 1.0, stone), &mut Vec::new());
    assert_eq!(session.block([3, 64, 2]), stone);
}

fn name_at(session: &Player, position: [i32; 3]) -> Option<String> {
    palette()
        .state(session.block(position))
        .map(|state| state.name.clone())
}

#[test]
fn completes_slabs_into_double_slabs() {
    let stone = block("minecraft:stone");
    let slab = block("minecraft:oak_slab");
    let mut session = session(
        slab,
        &[([2, 64, 2], slab), ([3, 64, 1], stone), ([3, 64, 2], slab)],
    );
    let outcome = session.handle(click([2, 64, 2], 1, 0.5, slab), &mut Vec::new());
    assert_eq!(
        name_at(&session, [2, 64, 2]).as_deref(),
        Some("minecraft:oak_double_slab")
    );
    assert_eq!(
        outcome.effects,
        [BlockEffect::Placed {
            position: [2, 64, 2],
            block: session.block([2, 64, 2]),
        }]
    );

    session.handle(click([3, 64, 1], 3, 0.8, slab), &mut Vec::new());
    assert_eq!(
        name_at(&session, [3, 64, 2]).as_deref(),
        Some("minecraft:oak_double_slab")
    );

    session.handle(click([5, 63, 5], 1, 1.0, slab), &mut Vec::new());
    assert_eq!(session.block([5, 64, 5]), slab);
    session.handle(click([5, 64, 5], 0, 0.0, slab), &mut Vec::new());
    assert_eq!(session.block([5, 64, 5]), slab);
}

#[test]
fn does_not_complete_a_slab_under_the_player_standing_on_it() {
    let slab = block("minecraft:oak_slab");
    let mut session = session(slab, &[([0, 63, 0], slab)]);
    session.handle(click([0, 63, 0], 1, 0.5, slab), &mut Vec::new());
    assert_eq!(
        name_at(&session, [0, 63, 0]).as_deref(),
        Some("minecraft:oak_double_slab")
    );

    let mut session = self::session(slab, &[([0, 64, 0], slab)]);
    session.handle(click([0, 64, 0], 1, 0.5, slab), &mut Vec::new());
    assert_eq!(session.block([0, 64, 0]), slab);
}
