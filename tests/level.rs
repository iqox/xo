use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use xo_player::{
    LOW_POSE_HEIGHT, Level, LevelEvent, LevelSettings, PlayerId, PlayerProfile, SNEAKING_HEIGHT,
};
use xo_protocol::{
    ACTOR_FLAG_SNEAKING, ACTOR_FLAG_SWIMMING, ANIMATE_SWING_ARM, BlockPalette, CreativeContent,
    CreativeItem, EquipmentSlot, EquipmentSlots, GameMode, GamePacket, HeldItem,
    INPUT_MISSED_SWING, INPUT_SNEAKING, INPUT_START_SWIMMING, InventoryTransaction, ItemStack,
    METADATA_ALWAYS_SHOW_NAME, METADATA_FLAGS, METADATA_HEIGHT, MetadataValue, MobEquipment,
    MoveActorAbsolute, PackResponse, PlayerAuthInput, PlayerList, RemoveActor, RequestChunkRadius,
    ResourcePackClientResponse, SetLocalPlayerAsInitialised, Skin, SlotRef, SpawnCatalog,
    StackAction, StackRequest, USE_ITEM_BREAK_BLOCK, UseItem,
};
use xo_world::World;

type Events = Vec<(PlayerId, LevelEvent)>;

fn palette() -> Arc<BlockPalette> {
    static PALETTE: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
        Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
    });
    Arc::clone(&PALETTE)
}

fn block(name: &str) -> u32 {
    palette().default_state(name).unwrap_or_default()
}

fn world() -> World {
    World::flat(
        block("minecraft:air"),
        [block("minecraft:stone"), block("minecraft:grass_block")],
    )
}

fn level() -> Level {
    Level::new(
        world(),
        SpawnCatalog {
            blocks: palette(),
            ..SpawnCatalog::default()
        },
        LevelSettings {
            game_mode: GameMode::Creative,
            position: [0.5, 64.0, 0.5],
            world_name: "xo".to_owned(),
            max_chunk_radius: 8,
        },
    )
}

fn profile(id: PlayerId) -> PlayerProfile {
    let mut uuid = [0_u8; 16];
    uuid[15] = u8::try_from(id).unwrap_or(u8::MAX);
    PlayerProfile {
        name: format!("player{id}"),
        uuid,
        xuid: String::new(),
        play_fab_id: String::new(),
        skin: Arc::new(Skin::default()),
    }
}

fn pack(response: PackResponse) -> GamePacket {
    GamePacket::ResourcePackClientResponse(ResourcePackClientResponse { response })
}

fn radius() -> GamePacket {
    GamePacket::RequestChunkRadius(RequestChunkRadius {
        radius: 4,
        max_radius: 4,
    })
}

fn initialised(runtime_id: u64) -> GamePacket {
    GamePacket::SetLocalPlayerAsInitialised(SetLocalPlayerAsInitialised { runtime_id })
}

fn load(level: &mut Level, id: PlayerId) -> Events {
    let mut out = Vec::new();
    level.join(id, profile(id), &mut out);
    load_rest(level, id, &mut out);
    out
}

fn load_rest(level: &mut Level, id: PlayerId, out: &mut Events) {
    for packet in [
        pack(PackResponse::HaveAllPacks),
        pack(PackResponse::Completed),
        radius(),
    ] {
        level.handle(id, packet, out);
    }
}

fn spawn(level: &mut Level, id: PlayerId) -> Events {
    let mut out = load(level, id);
    level.handle(id, initialised(id), &mut out);
    assert!(out.contains(&(id, LevelEvent::Spawned)));
    assert!(level.player(id).is_some());
    out
}

fn break_block(position: [i32; 3]) -> GamePacket {
    GamePacket::InventoryTransaction(InventoryTransaction {
        use_item: Some(UseItem {
            action: USE_ITEM_BREAK_BLOCK,
            trigger: 1,
            position,
            face: 1,
            hotbar_slot: 0,
            hand: 0,
            held: HeldItem {
                network_id: 0,
                count: 0,
                metadata: 0,
                block_runtime_id: 0,
                stack_id: 0,
            },
            player_position: [0.5, 65.62, 0.5],
            clicked_position: [0.5, 1.0, 0.5],
            block_runtime_id: 0,
            prediction: 1,
        }),
    })
}

fn walk(position: [f32; 3]) -> GamePacket {
    GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
        flags: 0,
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        position,
        tick: 1,
        use_item: None,
        stack_request: None,
        block_actions: Vec::new(),
    }))
}

fn updates(out: &Events, id: PlayerId) -> Vec<([i32; 3], u32)> {
    out.iter()
        .filter_map(|(target, event)| match event {
            LevelEvent::Packet(GamePacket::UpdateBlock(update)) if *target == id => {
                Some((update.position, update.block))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn shares_broken_blocks_with_players_that_see_the_chunk() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let air = block("minecraft:air");
    let mut out = Vec::new();
    level.handle(1, break_block([1, 63, 1]), &mut out);
    assert_eq!(level.world().block([1, 63, 1]), air);
    assert_eq!(updates(&out, 1), vec![([1, 63, 1], air)]);
    assert_eq!(updates(&out, 2), vec![([1, 63, 1], air)]);

    out.clear();
    level.handle(2, break_block([1, 63, 1]), &mut out);
    assert!(updates(&out, 1).is_empty() && updates(&out, 2).is_empty());
    assert_eq!(swings(&out, 1), vec![2]);
}

#[test]
fn keeps_changes_from_players_that_do_not_see_the_chunk() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    for step in 1_u8..=16 {
        let x = 0.5 + 10.0 * f32::from(step);
        level.handle(1, walk([x, 65.62, 0.5]), &mut out);
    }
    assert_eq!(
        level.player(1).map(|player| player.position()),
        Some([160.5, 64.0, 0.5])
    );
    out.clear();
    level.handle(1, break_block([160, 63, 0]), &mut out);
    assert_eq!(level.world().block([160, 63, 0]), block("minecraft:air"));
    assert_eq!(updates(&out, 1).len(), 1);
    assert!(updates(&out, 2).is_empty());
}

#[test]
fn spawns_new_players_from_the_shared_world() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    level.handle(1, break_block([1, 63, 1]), &mut out);
    let edited = level.world().column(0, 0);
    assert_ne!(edited, world().column(0, 0));

    let joined = spawn(&mut level, 2);
    assert!(joined.contains(&(2, LevelEvent::Packet(GamePacket::LevelChunk(edited)))));
    assert!(
        joined.iter().all(|(id, event)| *id == 2
            || !matches!(event, LevelEvent::Packet(GamePacket::LevelChunk(_))))
    );
}

#[test]
fn sends_changes_to_players_still_spawning_once_their_chunk_is_sent() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    level.join(2, profile(2), &mut out);
    out.clear();
    level.handle(1, break_block([1, 63, 1]), &mut out);
    assert!(updates(&out, 2).is_empty());

    load_rest(&mut level, 2, &mut out);
    out.clear();
    level.handle(1, break_block([2, 63, 1]), &mut out);
    assert_eq!(updates(&out, 2), vec![([2, 63, 1], block("minecraft:air"))]);
    assert!(level.player(2).is_none());
}

#[test]
fn forgets_players_that_leave_and_ignores_unknown_ones() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    assert_eq!(level.len(), 2);

    let mut out = Vec::new();
    level.join(1, profile(1), &mut out);
    assert!(out.is_empty());
    level.handle(9, break_block([1, 63, 1]), &mut out);
    assert!(out.is_empty());
    assert_eq!(level.world().block([1, 63, 1]), block("minecraft:stone"));

    assert!(level.leave(2, &mut out));
    assert!(!level.leave(2, &mut out));
    out.clear();
    level.handle(1, break_block([1, 63, 1]), &mut out);
    assert!(out.iter().all(|(id, _)| *id == 1));
    assert_eq!(level.len(), 1);
}

#[test]
fn kicks_players_that_break_the_spawn_order() {
    let mut level = level();
    let mut out = load(&mut level, 3);
    out.clear();
    level.handle(3, initialised(4), &mut out);
    assert!(matches!(out.as_slice(), [(3, LevelEvent::Kick(_))]));
    assert!(level.is_empty());
}

fn added(out: &Events, viewer: PlayerId) -> Vec<u64> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Packet(GamePacket::AddPlayer(player)) if *id == viewer => {
                Some(player.runtime_id)
            }
            _ => None,
        })
        .collect()
}

fn removed(out: &Events, viewer: PlayerId) -> Vec<i64> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Packet(GamePacket::RemoveActor(remove)) if *id == viewer => {
                Some(remove.unique_id)
            }
            _ => None,
        })
        .collect()
}

fn listed(out: &Events, viewer: PlayerId) -> Vec<Vec<i64>> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Packet(GamePacket::PlayerList(PlayerList::Add(entries)))
                if *id == viewer =>
            {
                Some(entries.iter().map(|entry| entry.unique_id).collect())
            }
            _ => None,
        })
        .collect()
}

fn moves(out: &Events, viewer: PlayerId) -> Vec<MoveActorAbsolute> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Packet(GamePacket::MoveActorAbsolute(movement)) if *id == viewer => {
                Some(*movement)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn players_list_and_show_each_other_on_spawn() {
    let mut level = level();
    let first = spawn(&mut level, 1);
    assert_eq!(listed(&first, 1), vec![vec![1]]);
    let second = spawn(&mut level, 2);
    assert_eq!(listed(&second, 2), vec![vec![1, 2]]);
    assert_eq!(listed(&second, 1), vec![vec![2]]);
    assert_eq!(added(&second, 1), vec![2]);
    assert_eq!(added(&second, 2), vec![1]);
    assert!(level.sees(1, 2) && level.sees(2, 1));
}

#[test]
fn sends_movement_only_to_players_that_see_the_mover() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    level.handle(2, walk([5.5, 65.62, 0.5]), &mut out);
    let seen = moves(&out, 1);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].runtime_id, 2);
    assert_eq!(seen[0].position, [5.5, 65.62, 0.5]);
    assert!(moves(&out, 2).is_empty());

    out.clear();
    level.handle(2, walk([5.5, 65.62, 0.5]), &mut out);
    assert!(moves(&out, 1).is_empty());
}

#[test]
fn hides_players_that_leave_the_view_and_shows_them_again() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    for step in 1_u8..=16 {
        level.handle(
            1,
            walk([0.5 + 10.0 * f32::from(step), 65.62, 0.5]),
            &mut out,
        );
    }
    assert_eq!(removed(&out, 2), vec![1]);
    assert_eq!(removed(&out, 1), vec![2]);
    assert!(!level.sees(1, 2) && !level.sees(2, 1));

    out.clear();
    level.handle(2, walk([0.5, 65.62, 0.5]), &mut out);
    assert!(moves(&out, 1).is_empty());

    for step in (0_u8..16).rev() {
        level.handle(
            1,
            walk([0.5 + 10.0 * f32::from(step), 65.62, 0.5]),
            &mut out,
        );
    }
    level.handle(1, walk([0.5, 65.62, 0.5]), &mut out);
    assert_eq!(added(&out, 1), vec![2]);
    assert_eq!(added(&out, 2), vec![1]);
}

#[test]
fn removes_players_that_leave_from_the_list_and_the_world() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    assert!(level.leave(2, &mut out));
    let mut uuid = [0_u8; 16];
    uuid[15] = 2;
    assert_eq!(
        out,
        vec![
            (
                1,
                LevelEvent::Packet(GamePacket::RemoveActor(RemoveActor { unique_id: 2 }))
            ),
            (
                1,
                LevelEvent::Packet(GamePacket::PlayerList(PlayerList::Remove(vec![uuid])))
            ),
        ]
    );
    assert!(!level.sees(1, 2));
}

fn flagged(flags: u128) -> GamePacket {
    GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
        flags,
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        position: [0.5, 65.62, 0.5],
        tick: 1,
        use_item: None,
        stack_request: None,
        block_actions: Vec::new(),
    }))
}

fn swings(out: &Events, viewer: PlayerId) -> Vec<u64> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Packet(GamePacket::Animate(animate))
                if *id == viewer && animate.action == ANIMATE_SWING_ARM =>
            {
                Some(animate.runtime_id)
            }
            _ => None,
        })
        .collect()
}

fn heights(out: &Events, viewer: PlayerId) -> Vec<(u64, f32)> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Packet(GamePacket::SetActorData(data)) if *id == viewer => {
                match data.metadata.0.get(&METADATA_HEIGHT) {
                    Some(MetadataValue::Float(height)) => Some((data.runtime_id, *height)),
                    _ => None,
                }
            }
            _ => None,
        })
        .collect()
}

fn held(out: &Events, viewer: PlayerId) -> Vec<(u64, u8)> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Packet(GamePacket::HeldItemUpdate(update)) if *id == viewer => {
                Some((update.runtime_id, update.hotbar_slot))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn shows_arm_swings_to_players_that_see_the_swinger() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    level.handle(2, flagged(1 << INPUT_MISSED_SWING), &mut out);
    assert_eq!(swings(&out, 1), vec![2]);
    assert!(swings(&out, 2).is_empty());

    out.clear();
    level.handle(2, flagged(0), &mut out);
    assert!(swings(&out, 1).is_empty());
}

#[test]
fn shows_pose_changes_with_matching_heights() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    level.handle(2, flagged(1 << INPUT_SNEAKING), &mut out);
    assert_eq!(heights(&out, 1), vec![(2, SNEAKING_HEIGHT)]);
    assert!(heights(&out, 2).is_empty());

    out.clear();
    level.handle(2, flagged(1 << INPUT_SNEAKING), &mut out);
    assert!(heights(&out, 1).is_empty());

    out.clear();
    level.handle(2, flagged(1 << INPUT_START_SWIMMING), &mut out);
    assert_eq!(heights(&out, 1), vec![(2, LOW_POSE_HEIGHT)]);
    let Some((_, LevelEvent::Packet(GamePacket::SetActorData(data)))) = out.first() else {
        unreachable!("expected actor data, got {out:?}");
    };
    assert_eq!(
        data.metadata.0.get(&METADATA_ALWAYS_SHOW_NAME),
        Some(&MetadataValue::Byte(1))
    );
    assert!(matches!(
        data.metadata.0.get(&METADATA_FLAGS),
        Some(MetadataValue::Long(flags)) if flags & (1 << ACTOR_FLAG_SWIMMING) != 0
            && flags & (1 << ACTOR_FLAG_SNEAKING) == 0
    ));
}

#[test]
fn shows_held_item_changes_to_players_that_see_the_holder() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    level.handle(
        2,
        GamePacket::MobEquipment(MobEquipment {
            runtime_id: 2,
            item: HeldItem {
                network_id: 0,
                count: 0,
                metadata: 0,
                block_runtime_id: 0,
                stack_id: 0,
            },
            inventory_slot: 4,
            hotbar_slot: 4,
            window: 0,
        }),
        &mut out,
    );
    assert_eq!(held(&out, 1), vec![(2, 4)]);
    assert!(held(&out, 2).is_empty());
}

const HELMET: i32 = 101;
const SHIELD: i32 = 102;

fn equipment_level() -> Level {
    let item = |network_id: u32, id: i32| CreativeItem {
        network_id,
        item: ItemStack {
            network_id: id,
            count: 1,
            metadata: 0,
            block_runtime_id: 0,
            nbt: None,
        },
        group_index: 0,
    };
    Level::new(
        world(),
        SpawnCatalog {
            blocks: palette(),
            creative: Arc::new(CreativeContent {
                groups: Vec::new(),
                items: vec![item(1, HELMET), item(2, SHIELD)],
                shield_runtime_id: SHIELD,
            }),
            equipment: Arc::new(EquipmentSlots::new(BTreeMap::from([
                (HELMET, EquipmentSlot::Head),
                (SHIELD, EquipmentSlot::Offhand),
            ]))),
            ..SpawnCatalog::default()
        },
        LevelSettings {
            game_mode: GameMode::Creative,
            position: [0.5, 64.0, 0.5],
            world_name: "xo".to_owned(),
            max_chunk_radius: 8,
        },
    )
}

fn equip(id: i32, creative_id: u32, container: u8, slot: u8) -> GamePacket {
    let place = |container, slot, stack_id| SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id,
    };
    GamePacket::ItemStackRequest(vec![StackRequest {
        id,
        actions: vec![
            StackAction::CraftCreative {
                creative_id,
                crafts: 1,
            },
            StackAction::Take {
                count: 1,
                source: place(60, 50, id),
                destination: place(container, slot, 0),
            },
        ],
    }])
}

fn equipment(out: &Events, viewer: PlayerId) -> Vec<(&'static str, u64, i32)> {
    out.iter()
        .filter(|(id, _)| *id == viewer)
        .filter_map(|(_, event)| match event {
            LevelEvent::Packet(GamePacket::AddPlayer(add)) => Some(("add", add.runtime_id, 0)),
            LevelEvent::Packet(GamePacket::MobArmourEquipment(worn)) => {
                assert_eq!(worn.armour[0].stack_id, 0);
                Some(("armour", worn.runtime_id, worn.armour[0].stack.network_id))
            }
            LevelEvent::Packet(GamePacket::HeldItemUpdate(held)) if held.window == 119 => {
                assert_eq!(held.item.stack_id, 0);
                Some(("offhand", held.runtime_id, held.item.stack.network_id))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn shows_equipment_to_players_that_see_the_wearer_and_to_later_ones() {
    let mut level = equipment_level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    level.handle(2, equip(-1, 1, 6, 0), &mut out);
    level.handle(2, equip(-3, 2, 34, 1), &mut out);
    assert_eq!(
        equipment(&out, 1),
        vec![("armour", 2, HELMET), ("offhand", 2, SHIELD)]
    );
    assert!(equipment(&out, 2).is_empty());

    let mut late = spawn(&mut level, 3);
    level.handle(3, flagged(0), &mut late);
    let mut seen = equipment(&late, 3);
    seen.retain(|(_, id, _)| *id == 2);
    assert_eq!(
        seen,
        vec![("add", 2, 0), ("armour", 2, HELMET), ("offhand", 2, SHIELD)]
    );
    assert!(
        equipment(&late, 3)
            .iter()
            .all(|(kind, id, _)| *id == 2 || *kind == "add")
    );
}
