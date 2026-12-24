use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, LazyLock};

use bytes::{Bytes, BytesMut};
use xo_nbt::NbtTag;
use xo_player::{
    AccountKey, LOW_POSE_HEIGHT, Level, LevelEvent, LevelSettings, LoadedPlayer,
    MAX_BLOCK_EFFECTS_PER_TICK, MAX_BLOCK_UPDATES_PER_CHUNK, MAX_LOADING_PLAYERS, PlayerId,
    PlayerProfile, PlayerRecord, SAVE_INTERVAL_TICKS, SNEAKING_HEIGHT, STONE_BUTTON_TICKS,
    SavedPlayer, TIME_INTERVAL_TICKS, UNLOAD_INTERVAL_TICKS, UnsavedPlayer, WOODEN_BUTTON_TICKS,
    keep_last_movements,
};
use xo_protocol::{
    ACTOR_FLAG_SNEAKING, ACTOR_FLAG_SWIMMING, ANIMATE_SWING_ARM, BLOCK_ACTION_PREDICT_DESTROY,
    BlockAction, BlockPalette, CreativeContent, CreativeItem, DEFAULT_MAX_PACKET_BYTES,
    DISCONNECT_BAD_PACKET, DISCONNECT_LOGGED_IN_ELSEWHERE, DISCONNECT_SERVER_FULL,
    DISCONNECT_SHUTDOWN, Disconnect, EquipmentSlot, EquipmentSlots, GameMode, GamePacket, HeldItem,
    INPUT_MISSED_SWING, INPUT_START_CRAWLING, INPUT_START_SNEAKING, INPUT_START_SWIMMING,
    INPUT_STOP_SNEAKING, InventoryTransaction, ItemStack, LevelChunk, MAX_SKIN_SIDE,
    METADATA_ALWAYS_SHOW_NAME, METADATA_FLAGS, METADATA_HEIGHT, MetadataValue, MobEquipment,
    MoveActorAbsolute, PackResponse, PlayerAuthInput, PlayerList, RemoveActor, RequestChunkRadius,
    ResourcePackClientResponse, SOUND_PLACE, SetLocalPlayerAsInitialised, Skin, SkinImage, SlotRef,
    SpawnCatalog, StackAction, StackRequest, Text, USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_BLOCK,
    UseItem, WORLD_EVENT_DESTROY_BLOCK, WorldEvent, WorldSound,
};
use xo_world::{BlockUpgrades, Column, SavedColumn, UnsavedColumn, World};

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
    let air = block("minecraft:air");
    let mut layers = vec![air; 127];
    layers.push(block("minecraft:stone"));
    World::flat(air, &layers)
}

struct Server(Level);

impl Server {
    fn new(world: World, catalog: SpawnCatalog, settings: LevelSettings) -> Self {
        Self(Level::new(world, catalog, settings))
    }

    fn serve(&mut self, out: &mut Events) {
        loop {
            for (id, _) in self.0.take_player_requests() {
                self.0.load_player(id, LoadedPlayer::New, out);
            }
            let requests = self.0.take_column_requests();
            if requests.is_empty() {
                return;
            }
            for position in requests {
                let column = self.0.world().generate(position);
                self.0.load(position, column, out);
            }
        }
    }

    fn join(&mut self, id: PlayerId, profile: PlayerProfile, out: &mut Events) {
        self.0.join(id, profile, out);
        self.serve(out);
    }

    fn handle(&mut self, id: PlayerId, packet: GamePacket, out: &mut Events) {
        self.0.handle(id, packet, out);
        self.serve(out);
    }

    fn tick(&mut self, out: &mut Events) {
        self.0.tick(out);
        self.serve(out);
    }

    fn take_unsaved_columns(&mut self) -> Vec<UnsavedColumn> {
        self.0
            .take_unsaved()
            .map(|unsaved| unsaved.columns)
            .unwrap_or_default()
    }

    fn finish_save(&mut self, columns: &[SavedColumn]) {
        self.0.finish_save(columns, &[]);
    }

    fn block(&self, position: [i32; 3]) -> u32 {
        self.0.world().block(position).unwrap_or_default()
    }

    fn column(&self, position: [i32; 2]) -> LevelChunk {
        packet_of(self.0.world(), position)
    }
}

impl Deref for Server {
    type Target = Level;

    fn deref(&self) -> &Level {
        &self.0
    }
}

impl DerefMut for Server {
    fn deref_mut(&mut self) -> &mut Level {
        &mut self.0
    }
}

fn packet_of(world: &World, position: [i32; 2]) -> LevelChunk {
    world.packet(position).unwrap_or(LevelChunk {
        x: 0,
        z: 0,
        sub_chunk_count: u32::MAX,
        payload: Bytes::new(),
    })
}

fn fresh_column(position: [i32; 2]) -> LevelChunk {
    let mut world = world();
    world.load(position, world.generate(position));
    packet_of(&world, position)
}

fn settings() -> LevelSettings {
    LevelSettings {
        game_mode: GameMode::Creative,
        position: [0.5, 64.0, 0.5],
        world_name: "xo".to_owned(),
        time: 1_000,
        daylight_cycle: true,
        max_chunk_radius: 8,
        max_players: 64,
    }
}

fn level() -> Server {
    Server::new(
        world(),
        SpawnCatalog {
            blocks: palette(),
            ..SpawnCatalog::default()
        },
        settings(),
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

fn act(level: &mut Server, id: PlayerId, packet: GamePacket, out: &mut Events) {
    level.handle(id, packet, out);
    level.tick(out);
}

fn packets(out: &Events) -> impl Iterator<Item = (PlayerId, &GamePacket)> {
    out.iter().flat_map(|(id, event)| {
        let packets = match event {
            LevelEvent::Packets(packets) => packets.as_slice(),
            LevelEvent::Spawned | LevelEvent::Kick(_) => &[],
        };
        packets.iter().map(|packet| (*id, packet))
    })
}

fn load(level: &mut Server, id: PlayerId) -> Events {
    let mut out = Vec::new();
    level.join(id, profile(id), &mut out);
    load_rest(level, id, &mut out);
    out
}

fn load_rest(level: &mut Server, id: PlayerId, out: &mut Events) {
    for packet in [
        pack(PackResponse::HaveAllPacks),
        pack(PackResponse::Completed),
        radius(),
    ] {
        level.handle(id, packet, out);
    }
}

fn spawn(level: &mut Server, id: PlayerId) -> Events {
    let mut out = load(level, id);
    act(level, id, initialised(id), &mut out);
    assert!(out.contains(&(id, LevelEvent::Spawned)));
    assert!(level.player(id).is_some());
    out
}

fn break_block(position: [i32; 3]) -> GamePacket {
    GamePacket::InventoryTransaction(InventoryTransaction::UseItem(UseItem {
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
    }))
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

const STONE_ITEM: i32 = 1;

fn building_level() -> Server {
    Server::new(
        world(),
        SpawnCatalog {
            blocks: palette(),
            creative: Arc::new(CreativeContent {
                groups: Vec::new(),
                items: vec![CreativeItem {
                    network_id: 1,
                    item: ItemStack {
                        network_id: STONE_ITEM,
                        count: 1,
                        metadata: 0,
                        block_runtime_id: block("minecraft:stone").cast_signed(),
                        nbt: None,
                    },
                    group_index: 0,
                }],
                shield_runtime_id: 0,
            }),
            ..SpawnCatalog::default()
        },
        settings(),
    )
}

fn filled_level() -> Server {
    let mut world = world();
    world.load([0, 0], world.generate([0, 0]));
    for x in 0..16 {
        for z in 0..16 {
            for y in 64..80 {
                assert!(world.set([x, y, z], block("minecraft:stone")).is_ok());
            }
        }
    }
    Server::new(
        world,
        SpawnCatalog {
            blocks: palette(),
            ..SpawnCatalog::default()
        },
        settings(),
    )
}

fn place_beside(clicked: [i32; 3]) -> GamePacket {
    let GamePacket::InventoryTransaction(mut transaction) = break_block(clicked) else {
        unreachable!("break_block builds a transaction");
    };
    if let InventoryTransaction::UseItem(use_item) = &mut transaction {
        use_item.action = USE_ITEM_CLICK_BLOCK;
        use_item.held.network_id = STONE_ITEM;
        use_item.face = 5;
    }
    GamePacket::InventoryTransaction(transaction)
}

fn updates(out: &Events, id: PlayerId) -> Vec<([i32; 3], u32)> {
    packets(out)
        .filter_map(|(target, packet)| match packet {
            GamePacket::UpdateBlock(update) if target == id => {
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
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    assert_eq!(level.block([1, 63, 1]), air);
    assert_eq!(updates(&out, 1), vec![([1, 63, 1], air)]);
    assert_eq!(updates(&out, 2), vec![([1, 63, 1], air)]);

    out.clear();
    act(&mut level, 2, break_block([1, 63, 1]), &mut out);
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
        act(&mut level, 1, walk([x, 65.62, 0.5]), &mut out);
    }
    assert_eq!(
        level.player(1).map(|player| player.position()),
        Some([160.5, 64.0, 0.5])
    );
    out.clear();
    act(&mut level, 1, break_block([160, 63, 0]), &mut out);
    assert_eq!(level.block([160, 63, 0]), block("minecraft:air"));
    assert_eq!(updates(&out, 1).len(), 1);
    assert!(updates(&out, 2).is_empty());
}

#[test]
fn spawns_new_players_from_the_shared_world() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    let edited = level.column([0, 0]);
    assert_ne!(edited, fresh_column([0, 0]));

    let joined = spawn(&mut level, 2);
    assert!(packets(&joined).any(|sent| sent == (2, &GamePacket::LevelChunk(edited.clone()))));
    assert!(
        packets(&joined)
            .all(|(id, packet)| id == 2 || !matches!(packet, GamePacket::LevelChunk(_)))
    );
}

#[test]
fn sends_changes_to_players_still_spawning_once_their_chunk_is_sent() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    level.join(2, profile(2), &mut out);
    out.clear();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    assert!(updates(&out, 2).is_empty());

    load_rest(&mut level, 2, &mut out);
    out.clear();
    act(&mut level, 1, break_block([2, 63, 1]), &mut out);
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
    act(&mut level, 9, break_block([1, 63, 1]), &mut out);
    assert!(out.is_empty());
    assert_eq!(level.block([1, 63, 1]), block("minecraft:stone"));

    assert!(level.leave(2, &mut out));
    assert!(!level.leave(2, &mut out));
    out.clear();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    assert!(out.iter().all(|(id, _)| *id == 1));
    assert_eq!(level.len(), 1);
}

fn kicks(out: &Events) -> Vec<(PlayerId, i32)> {
    out.iter()
        .filter_map(|(id, event)| match event {
            LevelEvent::Kick(reason) => Some((*id, reason.reason)),
            _ => None,
        })
        .collect()
}

fn small_level(max_players: usize) -> Server {
    Server::new(
        world(),
        SpawnCatalog {
            blocks: palette(),
            ..SpawnCatalog::default()
        },
        LevelSettings {
            max_players,
            ..settings()
        },
    )
}

#[test]
fn kicks_players_that_break_the_spawn_order() {
    let mut level = level();
    let mut out = load(&mut level, 3);
    out.clear();
    act(&mut level, 3, initialised(4), &mut out);
    assert_eq!(kicks(&out), vec![(3, DISCONNECT_BAD_PACKET)]);
    assert_eq!(out.len(), 1);
    assert!(level.is_empty());
}

fn added(out: &Events, viewer: PlayerId) -> Vec<u64> {
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::AddPlayer(player) if id == viewer => Some(player.runtime_id),
            _ => None,
        })
        .collect()
}

fn removed(out: &Events, viewer: PlayerId) -> Vec<i64> {
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::RemoveActor(remove) if id == viewer => Some(remove.unique_id),
            _ => None,
        })
        .collect()
}

fn listed(out: &Events, viewer: PlayerId) -> Vec<Vec<i64>> {
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::PlayerList(PlayerList::Add(entries)) if id == viewer => {
                Some(entries.iter().map(|entry| entry.unique_id).collect())
            }
            _ => None,
        })
        .collect()
}

fn moves(out: &Events, viewer: PlayerId) -> Vec<MoveActorAbsolute> {
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::MoveActorAbsolute(movement) if id == viewer => Some(*movement),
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
    assert_eq!(listed(&second, 2), vec![vec![1], vec![2]]);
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
    act(&mut level, 2, walk([5.5, 65.62, 0.5]), &mut out);
    let seen = moves(&out, 1);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].runtime_id, 2);
    assert_eq!(seen[0].position, [5.5, 65.62, 0.5]);
    assert!(moves(&out, 2).is_empty());

    out.clear();
    act(&mut level, 2, walk([5.5, 65.62, 0.5]), &mut out);
    assert!(moves(&out, 1).is_empty());
}

#[test]
fn hides_players_that_leave_the_view_and_shows_them_again() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    for step in 1_u8..=16 {
        act(
            &mut level,
            1,
            walk([0.5 + 10.0 * f32::from(step), 65.62, 0.5]),
            &mut out,
        );
    }
    assert_eq!(removed(&out, 2), vec![1]);
    assert_eq!(removed(&out, 1), vec![2]);
    assert!(!level.sees(1, 2) && !level.sees(2, 1));

    out.clear();
    act(&mut level, 2, walk([0.5, 65.62, 0.5]), &mut out);
    assert!(moves(&out, 1).is_empty());

    for step in (0_u8..16).rev() {
        act(
            &mut level,
            1,
            walk([0.5 + 10.0 * f32::from(step), 65.62, 0.5]),
            &mut out,
        );
    }
    act(&mut level, 1, walk([0.5, 65.62, 0.5]), &mut out);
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
    let left = Text::Translation {
        key: "§e%multiplayer.player.left",
        parameters: vec!["player2".to_owned()],
    };
    assert_eq!(
        out,
        vec![
            (
                1,
                LevelEvent::Packets(vec![
                    GamePacket::RemoveActor(RemoveActor { unique_id: 2 }),
                    GamePacket::PlayerList(PlayerList::Remove(vec![uuid])),
                ])
            ),
            (1, LevelEvent::Packets(vec![GamePacket::Text(left)])),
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
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::Animate(animate) if id == viewer && animate.action == ANIMATE_SWING_ARM => {
                Some(animate.runtime_id)
            }
            _ => None,
        })
        .collect()
}

fn heights(out: &Events, viewer: PlayerId) -> Vec<(u64, f32)> {
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::SetActorData(data) if id == viewer => {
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
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::HeldItemUpdate(update) if id == viewer => {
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
    act(&mut level, 2, flagged(1 << INPUT_MISSED_SWING), &mut out);
    assert_eq!(swings(&out, 1), vec![2]);
    assert!(swings(&out, 2).is_empty());

    out.clear();
    act(&mut level, 2, flagged(0), &mut out);
    assert!(swings(&out, 1).is_empty());
}

#[test]
fn shows_pose_changes_with_matching_heights() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    act(&mut level, 2, flagged(1 << INPUT_START_SNEAKING), &mut out);
    assert_eq!(heights(&out, 1), vec![(2, SNEAKING_HEIGHT)]);
    assert!(heights(&out, 2).is_empty());

    out.clear();
    act(&mut level, 2, flagged(1 << INPUT_START_SNEAKING), &mut out);
    assert!(heights(&out, 1).is_empty());

    out.clear();
    act(
        &mut level,
        2,
        flagged((1 << INPUT_STOP_SNEAKING) | (1 << INPUT_START_SWIMMING)),
        &mut out,
    );
    assert_eq!(heights(&out, 1), vec![(2, LOW_POSE_HEIGHT)]);
    let Some((_, GamePacket::SetActorData(data))) = packets(&out).next() else {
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
    act(
        &mut level,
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

fn equipment_level() -> Server {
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
    Server::new(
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
        settings(),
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
    packets(out)
        .filter(|(id, _)| *id == viewer)
        .filter_map(|(_, packet)| match packet {
            GamePacket::AddPlayer(add) => Some(("add", add.runtime_id, 0)),
            GamePacket::MobArmourEquipment(worn) => {
                assert_eq!(worn.armour[0].stack_id, 0);
                Some(("armour", worn.runtime_id, worn.armour[0].stack.network_id))
            }
            GamePacket::HeldItemUpdate(held) if held.window == 119 => {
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
    act(&mut level, 2, equip(-1, 1, 6, 0), &mut out);
    act(&mut level, 2, equip(-3, 2, 34, 1), &mut out);
    assert_eq!(
        equipment(&out, 1),
        vec![("armour", 2, HELMET), ("offhand", 2, SHIELD)]
    );
    assert!(equipment(&out, 2).is_empty());

    let mut late = spawn(&mut level, 3);
    act(&mut level, 3, flagged(0), &mut late);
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

fn sent_chunks(out: &Events, viewer: PlayerId) -> Vec<[i32; 2]> {
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::LevelChunk(chunk) if id == viewer => Some([chunk.x, chunk.z]),
            _ => None,
        })
        .collect()
}

fn break_many(positions: &[[i32; 3]]) -> GamePacket {
    let GamePacket::PlayerAuthInput(mut input) = flagged(0) else {
        unreachable!("flagged builds an input");
    };
    input.block_actions = positions
        .iter()
        .map(|position| BlockAction {
            action: BLOCK_ACTION_PREDICT_DESTROY,
            position: *position,
            face: 1,
        })
        .collect();
    GamePacket::PlayerAuthInput(input)
}

#[test]
fn a_burst_of_input_costs_each_viewer_one_event() {
    let mut level = level();
    for id in 1..=5 {
        spawn(&mut level, id);
    }
    let mut out = Vec::new();
    for step in 0_u16..2_000 {
        let x = 0.5 + f32::from(step % 7) * 0.01;
        level.handle(1, walk([x, 65.62, 0.5]), &mut out);
    }
    assert!(out.is_empty());
    level.handle(1, walk([3.5, 65.62, 0.5]), &mut out);
    level.tick(&mut out);
    let receivers: Vec<PlayerId> = out.iter().map(|(id, _)| *id).collect();
    assert_eq!(receivers, vec![2, 3, 4, 5]);
    let seen = moves(&out, 2);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].position, [3.5, 65.62, 0.5]);

    out.clear();
    level.tick(&mut out);
    assert!(out.is_empty());
}

#[test]
fn a_tick_shows_the_final_block_to_everyone_but_its_author() {
    let mut level = level();
    for id in 1..=3 {
        spawn(&mut level, id);
    }
    let air = block("minecraft:air");
    let mut out = Vec::new();
    level.handle(1, break_block([1, 63, 1]), &mut out);
    level.handle(2, break_block([2, 63, 1]), &mut out);
    assert_eq!(updates(&out, 1), vec![([1, 63, 1], air)]);
    assert_eq!(updates(&out, 2), vec![([2, 63, 1], air)]);
    assert!(updates(&out, 3).is_empty());

    out.clear();
    level.tick(&mut out);
    assert_eq!(updates(&out, 1), vec![([2, 63, 1], air)]);
    assert_eq!(updates(&out, 2), vec![([1, 63, 1], air)]);
    assert_eq!(updates(&out, 3), vec![([1, 63, 1], air), ([2, 63, 1], air)]);
}

#[test]
fn the_last_author_of_a_block_gets_no_echo() {
    let mut level = building_level();
    for id in 1..=3 {
        spawn(&mut level, id);
    }
    let stone = block("minecraft:stone");
    let mut out = Vec::new();
    level.handle(1, equip(-1, 1, 28, 0), &mut out);
    level.handle(2, break_block([3, 63, 3]), &mut out);
    level.tick(&mut out);

    out.clear();
    level.handle(1, place_beside([2, 63, 3]), &mut out);
    assert_eq!(level.block([3, 63, 3]), stone);
    out.clear();
    level.tick(&mut out);
    assert!(updates(&out, 1).is_empty());
    assert_eq!(updates(&out, 2), vec![([3, 63, 3], stone)]);

    level.handle(2, break_block([3, 63, 3]), &mut out);
    level.handle(1, place_beside([2, 63, 3]), &mut out);
    level.handle(2, break_block([3, 63, 3]), &mut out);
    out.clear();
    level.tick(&mut out);
    let air = block("minecraft:air");
    assert_eq!(updates(&out, 1), vec![([3, 63, 3], air)]);
    assert!(updates(&out, 2).is_empty());
    assert_eq!(updates(&out, 3), vec![([3, 63, 3], air)]);
}

#[test]
fn many_changes_in_a_chunk_send_the_chunk_instead() {
    let mut level = filled_level();
    for id in 1..=2 {
        spawn(&mut level, id);
    }
    let positions: Vec<[i32; 3]> = (0..8)
        .flat_map(|x| (0..8).flat_map(move |z| (64..73).map(move |y| [x, y, z])))
        .collect();
    let limit = MAX_BLOCK_UPDATES_PER_CHUNK;
    assert!(positions.len() > limit);

    let mut out = Vec::new();
    for group in positions[..limit].chunks(64) {
        level.handle(1, break_many(group), &mut out);
    }
    out.clear();
    level.tick(&mut out);
    assert_eq!(updates(&out, 2).len(), limit);
    assert!(sent_chunks(&out, 2).is_empty());

    let mut level = filled_level();
    for id in 1..=2 {
        spawn(&mut level, id);
    }
    for group in positions[..=limit].chunks(64) {
        level.handle(1, break_many(group), &mut out);
    }
    out.clear();
    level.tick(&mut out);
    assert!(updates(&out, 2).is_empty());
    assert_eq!(sent_chunks(&out, 2), vec![[0, 0]]);
    assert!(
        packets(&out).any(|sent| { sent == (2, &GamePacket::LevelChunk(level.column([0, 0])),) })
    );
    assert!(packets(&out).all(|(id, _)| id == 2));
}

#[test]
fn chunks_follow_the_tick_and_not_the_input() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    level.handle(
        1,
        GamePacket::RequestChunkRadius(RequestChunkRadius {
            radius: 8,
            max_radius: 8,
        }),
        &mut out,
    );
    for _ in 0..100 {
        level.handle(1, flagged(0), &mut out);
    }
    assert!(sent_chunks(&out, 1).is_empty());
    out.clear();
    level.tick(&mut out);
    assert_eq!(sent_chunks(&out, 1).len(), 37);
}

#[test]
fn a_player_appears_after_its_chunk_and_its_list_entry() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    for step in 1_u8..=16 {
        act(
            &mut level,
            1,
            walk([0.5 + 10.0 * f32::from(step), 65.62, 0.5]),
            &mut out,
        );
    }
    let joined = spawn(&mut level, 2);
    assert_eq!(listed(&joined, 1), vec![vec![2]]);
    assert!(added(&joined, 1).is_empty());

    out.clear();
    for step in (0_u8..16).rev() {
        act(
            &mut level,
            1,
            walk([0.5 + 10.0 * f32::from(step), 65.62, 0.5]),
            &mut out,
        );
    }
    let order: Vec<&GamePacket> = packets(&out)
        .filter(|(id, _)| *id == 1)
        .map(|(_, packet)| packet)
        .collect();
    let chunk = order.iter().position(
        |packet| matches!(packet, GamePacket::LevelChunk(chunk) if [chunk.x, chunk.z] == [0, 0]),
    );
    let player = order
        .iter()
        .position(|packet| matches!(packet, GamePacket::AddPlayer(_)));
    assert!(chunk.is_some() && chunk < player);
}

#[test]
fn slow_clients_skip_to_the_last_movement_of_each_player() {
    let moved = |runtime_id: u64, x: f32| {
        GamePacket::MoveActorAbsolute(MoveActorAbsolute {
            runtime_id,
            flags: 0,
            position: [x, 65.62, 0.5],
            rotation: [0.0; 3],
        })
    };
    let gone = GamePacket::RemoveActor(RemoveActor { unique_id: 2 });
    let mut queued = vec![
        moved(1, 1.0),
        moved(2, 1.0),
        gone.clone(),
        moved(1, 2.0),
        moved(3, 1.0),
        moved(1, 3.0),
    ];
    keep_last_movements(&mut queued);
    assert_eq!(
        queued,
        vec![moved(2, 1.0), gone, moved(3, 1.0), moved(1, 3.0)]
    );
}

fn place_on_top(clicked: [i32; 3]) -> GamePacket {
    let GamePacket::InventoryTransaction(mut transaction) = place_beside(clicked) else {
        unreachable!("place_beside builds a transaction");
    };
    if let InventoryTransaction::UseItem(use_item) = &mut transaction {
        use_item.face = 1;
    }
    GamePacket::InventoryTransaction(transaction)
}

#[test]
fn blocks_do_not_go_inside_other_players() {
    let mut level = building_level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let (air, stone) = (block("minecraft:air"), block("minecraft:stone"));
    let mut out = Vec::new();
    level.handle(1, equip(-1, 1, 28, 0), &mut out);
    level.handle(1, walk([3.5, 65.62, 0.5]), &mut out);

    out.clear();
    act(&mut level, 1, place_on_top([0, 63, 0]), &mut out);
    assert_eq!(level.block([0, 64, 0]), air);
    assert_eq!(
        updates(&out, 1),
        vec![([0, 64, 0], air), ([0, 63, 0], stone)]
    );
    assert!(updates(&out, 2).is_empty());

    level.handle(2, walk([1.2, 65.62, 0.5]), &mut out);
    level.handle(1, place_on_top([0, 63, 0]), &mut out);
    assert_eq!(level.block([0, 64, 0]), air);

    level.handle(2, walk([1.3, 65.62, 0.5]), &mut out);
    level.handle(1, place_on_top([0, 63, 0]), &mut out);
    assert_eq!(level.block([0, 64, 0]), stone);
}

#[test]
fn the_pose_of_other_players_decides_the_space_they_take() {
    let mut level = building_level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let (air, stone) = (block("minecraft:air"), block("minecraft:stone"));
    let mut out = Vec::new();
    level.handle(1, equip(-1, 1, 28, 0), &mut out);
    level.handle(1, walk([3.5, 65.62, 0.5]), &mut out);
    level.handle(1, place_beside([0, 63, 0]), &mut out);
    for clicked in [[0, 63, 1], [0, 64, 1]] {
        level.handle(1, place_on_top(clicked), &mut out);
    }
    assert_eq!(level.block([0, 65, 1]), stone);

    let GamePacket::InventoryTransaction(mut transaction) = place_beside([0, 65, 1]) else {
        unreachable!("place_beside builds a transaction");
    };
    if let InventoryTransaction::UseItem(use_item) = &mut transaction {
        use_item.face = 2;
    }
    let above_feet = GamePacket::InventoryTransaction(transaction);
    level.handle(1, above_feet.clone(), &mut out);
    assert_eq!(level.block([0, 65, 0]), air);

    level.handle(2, flagged(1 << INPUT_START_CRAWLING), &mut out);
    level.handle(1, above_feet, &mut out);
    assert_eq!(level.block([0, 65, 0]), stone);
}

#[test]
fn the_largest_skins_of_many_players_fit_in_the_packets_of_the_list() {
    let skin = Arc::new(Skin {
        image: SkinImage {
            width: MAX_SKIN_SIDE,
            height: MAX_SKIN_SIDE,
            data: vec![7; 512 * 512 * 4],
        },
        ..Skin::default()
    });
    let mut level = level();
    let mut out = Vec::new();
    for id in 1..=10 {
        out.clear();
        let profile = PlayerProfile {
            skin: Arc::clone(&skin),
            ..profile(id)
        };
        level.join(id, profile, &mut out);
        load_rest(&mut level, id, &mut out);
        level.handle(id, initialised(id), &mut out);
    }
    let sizes: Vec<usize> = packets(&out)
        .filter(|(id, packet)| *id == 10 && matches!(packet, GamePacket::PlayerList(_)))
        .map(|(_, packet)| {
            let mut raw = BytesMut::new();
            assert!(packet.encode(&mut raw).is_ok());
            raw.len()
        })
        .collect();
    assert_eq!(sizes.len(), 10);
    assert!(sizes.iter().all(|size| *size <= DEFAULT_MAX_PACKET_BYTES));
    assert!(sizes.iter().sum::<usize>() > DEFAULT_MAX_PACKET_BYTES);
}

#[test]
fn refuses_players_past_the_limit_and_admits_them_when_a_seat_is_free() {
    let mut level = small_level(2);
    spawn(&mut level, 1);
    let mut out = load(&mut level, 2);
    assert!(kicks(&out).is_empty());

    out.clear();
    level.join(3, profile(3), &mut out);
    assert_eq!(kicks(&out), vec![(3, DISCONNECT_SERVER_FULL)]);
    assert_eq!(out.len(), 1);
    assert_eq!(level.len(), 2);
    out.clear();
    level.handle(3, pack(PackResponse::HaveAllPacks), &mut out);
    assert!(out.is_empty());
    assert!(!level.leave(3, &mut out));

    level.leave(2, &mut out);
    spawn(&mut level, 3);
    assert_eq!(level.len(), 2);
}

#[test]
fn a_returning_account_takes_its_seat_back_even_when_the_level_is_full() {
    let mut level = small_level(2);
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    level.join(9, profile(2), &mut out);
    assert_eq!(kicks(&out), vec![(2, DISCONNECT_LOGGED_IN_ELSEWHERE)]);
    assert_eq!(removed(&out, 1), vec![2]);
    assert!(level.player(2).is_none());
    assert_eq!(level.len(), 2);

    load_rest(&mut level, 9, &mut out);
    out.clear();
    act(&mut level, 9, initialised(9), &mut out);
    assert_eq!(listed(&out, 1), vec![vec![9]]);
    assert_eq!(added(&out, 1), vec![9]);
    out.clear();
    assert!(!level.leave(2, &mut out));
    assert!(out.is_empty());
}

#[test]
fn accounts_are_the_same_by_uuid_or_by_xuid_but_not_by_a_missing_xuid() {
    let with = |id: PlayerId, xuid: &str| PlayerProfile {
        xuid: xuid.to_owned(),
        ..profile(id)
    };
    let mut level = level();
    let mut out = Vec::new();
    level.join(1, with(1, "77"), &mut out);
    level.join(2, with(2, ""), &mut out);
    level.join(3, with(3, ""), &mut out);
    assert!(kicks(&out).is_empty());
    level.join(4, with(4, "77"), &mut out);
    assert_eq!(kicks(&out), vec![(1, DISCONNECT_LOGGED_IN_ELSEWHERE)]);
    assert_eq!(level.len(), 3);
}

#[test]
fn closing_says_goodbye_to_everyone_even_while_they_spawn() {
    let mut level = level();
    spawn(&mut level, 1);
    load(&mut level, 2);
    let mut out = Vec::new();
    level.handle(1, break_block([1, 63, 1]), &mut out);
    out.clear();
    level.close(&Disconnect::new(DISCONNECT_SHUTDOWN, "bye"), &mut out);
    assert_eq!(
        kicks(&out),
        vec![(1, DISCONNECT_SHUTDOWN), (2, DISCONNECT_SHUTDOWN)]
    );
    assert!(level.is_empty());
    out.clear();
    level.tick(&mut out);
    assert!(out.is_empty());
}

#[test]
fn spawning_waits_for_its_columns_in_order() {
    let mut level = level();
    let mut out = Vec::new();
    level.0.join(1, profile(1), &mut out);
    assert_eq!(level.take_player_requests().len(), 1);
    level.load_player(1, LoadedPlayer::New, &mut out);
    for packet in [
        pack(PackResponse::HaveAllPacks),
        pack(PackResponse::Completed),
        radius(),
    ] {
        level.0.handle(1, packet, &mut out);
    }
    assert!(sent_chunks(&out, 1).is_empty());
    let play_status = |out: &Events| packets(out).any(|(_, packet)| packet.packet_id() == 2);
    assert!(!play_status(&out));

    let requests = level.take_column_requests();
    let spawn_columns = 49;
    assert_eq!(requests.len(), spawn_columns);
    assert!(level.take_column_requests().is_empty());
    for position in requests.into_iter().rev() {
        assert!(sent_chunks(&out, 1).is_empty());
        assert!(!play_status(&out));
        let column = level.world().generate(position);
        level.load(position, column, &mut out);
    }
    assert_eq!(sent_chunks(&out, 1).len(), spawn_columns);
    assert_eq!(sent_chunks(&out, 1)[0], [0, 0]);
    assert!(play_status(&out));
}

#[test]
fn columns_nobody_uses_are_unloaded_unless_edited() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    let loaded = level.world().loaded_columns();
    assert!(loaded > 1);
    level.leave(1, &mut out);
    for _ in 0..UNLOAD_INTERVAL_TICKS {
        level.tick(&mut out);
    }
    assert_eq!(level.world().loaded_columns(), 1);
    assert_eq!(level.block([1, 63, 1]), block("minecraft:air"));
}

#[test]
fn ignores_columns_that_were_not_requested() {
    let mut level = level();
    let column = level.world().generate([0, 0]);
    let mut out = Vec::new();
    level.load([0, 0], column, &mut out);
    assert_eq!(level.world().loaded_columns(), 0);
    assert!(out.is_empty());
}

#[test]
fn saves_edited_columns_on_an_interval_one_save_at_a_time() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    assert!(level.take_unsaved_columns().is_empty());
    for _ in 0..SAVE_INTERVAL_TICKS {
        level.tick(&mut out);
    }
    let unsaved = level.take_unsaved_columns();
    assert_eq!(unsaved.len(), 1);
    assert_eq!(unsaved[0].position, [0, 0]);
    assert!(level.is_saving());

    for _ in 0..SAVE_INTERVAL_TICKS {
        level.tick(&mut out);
    }
    assert!(level.take_unsaved_columns().is_empty());
    level.finish_save(&[]);
    let again = level.take_unsaved_columns();
    assert_eq!(again.len(), 1);
    level.finish_save(&[again[0].saved()]);
    assert!(!level.is_saving());
}

#[test]
fn closing_saves_what_is_left_even_during_another_save() {
    let mut level = level();
    spawn(&mut level, 1);
    let mut out = Vec::new();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    for _ in 0..SAVE_INTERVAL_TICKS {
        level.tick(&mut out);
    }
    let first = level.take_unsaved_columns();
    act(&mut level, 1, break_block([2, 63, 2]), &mut out);
    level.close(&Disconnect::new(68, "closed"), &mut out);
    assert!(level.take_unsaved_columns().is_empty());
    assert!(level.is_saving());
    level.finish_save(&[first[0].saved()]);
    let last = level.take_unsaved_columns();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].column.block([2, 63, 2]), block("minecraft:air"));
    level.finish_save(&[last[0].saved()]);
    assert!(!level.is_saving());
}

#[test]
fn blocks_of_a_protected_column_are_sent_back_unchanged() {
    let mut level = level();
    let mut out = Vec::new();
    level.0.join(1, profile(1), &mut out);
    assert_eq!(level.take_player_requests().len(), 1);
    level.load_player(1, LoadedPlayer::New, &mut out);
    for packet in [
        pack(PackResponse::HaveAllPacks),
        pack(PackResponse::Completed),
        radius(),
        initialised(1),
    ] {
        level.0.handle(1, packet, &mut out);
        for position in level.take_column_requests() {
            let column = level.world().generate(position).protect();
            level.load(position, column, &mut out);
        }
        level.serve(&mut out);
    }
    out.clear();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    assert_eq!(level.block([1, 63, 1]), block("minecraft:stone"));
    assert_eq!(
        updates(&out, 1),
        vec![([1, 63, 1], block("minecraft:stone"))]
    );
}

#[test]
fn a_tick_resends_the_inventory_of_the_rejected_player_only() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    let unsupported = StackRequest {
        id: -1,
        actions: vec![StackAction::Unsupported(9)],
    };
    for _ in 0..50 {
        let packet = GamePacket::ItemStackRequest(vec![unsupported.clone()]);
        level.handle(1, packet, &mut out);
    }
    out.clear();
    level.tick(&mut out);
    let windows = |out: &Events, id| {
        out.iter()
            .filter(|(to, _)| *to == id)
            .filter_map(|(_, event)| match event {
                LevelEvent::Packets(packets) => Some(packets),
                _ => None,
            })
            .flatten()
            .filter(|packet| matches!(packet, GamePacket::InventoryContent(_)))
            .count()
    };
    assert_eq!((windows(&out, 1), windows(&out, 2)), (5, 0));
    out.clear();
    level.tick(&mut out);
    assert_eq!(windows(&out, 1), 0);
}

fn solid_level() -> Server {
    let Ok(collision) = xo_vanilla::collision_shapes(xo_vanilla::COLLISION_SHAPES_NBT, &palette())
    else {
        unreachable!("the collision shapes must decode");
    };
    let blocks = ["torch", "stone", "oak_slab", "white_carpet", "oak_fence"];
    let items = (1..)
        .zip(blocks)
        .map(|(network_id, name)| CreativeItem {
            network_id,
            item: ItemStack {
                network_id: network_id.cast_signed(),
                count: 1,
                metadata: 0,
                block_runtime_id: block(&format!("minecraft:{name}")).cast_signed(),
                nbt: None,
            },
            group_index: 0,
        })
        .collect();
    Server::new(
        world(),
        SpawnCatalog {
            blocks: palette(),
            collision: Arc::new(collision),
            creative: Arc::new(CreativeContent {
                items,
                ..CreativeContent::default()
            }),
            ..SpawnCatalog::default()
        },
        settings(),
    )
}

fn place(creative_id: u32, ground: [i32; 3], stands: [f32; 3]) -> u32 {
    let mut level = solid_level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    let eye = |[x, y, z]: [f32; 3]| [x, y + 1.62, z];
    level.handle(1, walk(eye([3.5, 64.0, 0.5])), &mut out);
    level.handle(2, walk(eye(stands)), &mut out);
    let hotbar = SlotRef {
        container: 28,
        dynamic_id: None,
        slot: 0,
        stack_id: 0,
    };
    let pick = StackRequest {
        id: -1,
        actions: vec![
            StackAction::CraftCreative {
                creative_id,
                crafts: 1,
            },
            StackAction::Take {
                count: 1,
                source: SlotRef {
                    container: 60,
                    slot: 50,
                    ..hotbar
                },
                destination: hotbar,
            },
        ],
    };
    level.handle(1, GamePacket::ItemStackRequest(vec![pick]), &mut out);
    let click = GamePacket::InventoryTransaction(InventoryTransaction::UseItem(UseItem {
        action: 0,
        trigger: 1,
        position: ground,
        face: 1,
        hotbar_slot: 0,
        hand: 0,
        held: HeldItem {
            network_id: creative_id.cast_signed(),
            count: 1,
            metadata: 0,
            block_runtime_id: 0,
            stack_id: 1,
        },
        player_position: eye([3.5, 64.0, 0.5]),
        clicked_position: [0.5, 1.0, 0.5],
        block_runtime_id: 0,
        prediction: 1,
    }));
    level.handle(1, click, &mut out);
    level.block([ground[0], ground[1] + 1, ground[2]])
}

#[test]
fn blocks_take_only_the_space_of_their_shape() {
    let air = block("minecraft:air");
    let (torch, stone, slab, carpet, fence) = (1, 2, 3, 4, 5);
    for ground in [[0, 63, 0], [3, 63, 0]] {
        let placed = |creative_id| place(creative_id, ground, [0.5, 64.0, 0.5]) != air;
        assert!(placed(torch), "{ground:?}");
        for solid in [stone, slab, carpet, fence] {
            assert!(!placed(solid), "{ground:?} {solid}");
        }
    }
    let above = |creative_id, height| place(creative_id, [0, 63, 0], [0.5, height, 0.5]) != air;
    assert!(above(slab, 64.5) && !above(slab, 64.4));
    assert!(above(stone, 65.0) && !above(fence, 65.0));
    assert!(above(fence, 65.5));
}

fn account(id: PlayerId) -> AccountKey {
    profile(id).account()
}

fn give_stone(level: &mut Server, id: PlayerId, slot: u8) {
    let destination = SlotRef {
        container: 28,
        dynamic_id: None,
        slot,
        stack_id: 0,
    };
    let source = SlotRef {
        container: 60,
        slot: 50,
        ..destination
    };
    let pick = StackRequest {
        id: -1,
        actions: vec![
            StackAction::CraftCreative {
                creative_id: 1,
                crafts: 1,
            },
            StackAction::Take {
                count: 7,
                source,
                destination,
            },
        ],
    };
    level.handle(
        id,
        GamePacket::ItemStackRequest(vec![pick]),
        &mut Vec::new(),
    );
    let select = GamePacket::MobEquipment(MobEquipment {
        runtime_id: id,
        item: HeldItem {
            network_id: 0,
            count: 0,
            metadata: 0,
            block_runtime_id: 0,
            stack_id: 0,
        },
        inventory_slot: slot,
        hotbar_slot: slot,
        window: 0,
    });
    level.handle(id, select, &mut Vec::new());
}

fn save_now(level: &mut Server) -> Vec<UnsavedPlayer> {
    for _ in 0..SAVE_INTERVAL_TICKS {
        level.tick(&mut Vec::new());
    }
    level
        .take_unsaved()
        .map(|unsaved| unsaved.players)
        .unwrap_or_default()
}

fn confirm(level: &mut Server, players: &[UnsavedPlayer]) {
    let saved: Vec<SavedPlayer> = players.iter().map(UnsavedPlayer::saved).collect();
    level.0.finish_save(&[], &saved);
}

fn visit() -> (Server, PlayerRecord) {
    let mut level = building_level();
    spawn(&mut level, 1);
    give_stone(&mut level, 1, 4);
    let GamePacket::PlayerAuthInput(mut input) = walk([9.5, 65.62, -3.5]) else {
        unreachable!("walk builds an input");
    };
    (input.pitch, input.yaw, input.head_yaw) = (10.0, 200.0, 190.0);
    level.handle(1, GamePacket::PlayerAuthInput(input), &mut Vec::new());
    let Some(record) = level.player(1).map(|session| session.record()) else {
        unreachable!("the player is in the level");
    };
    assert_eq!(record.position[0], 9.5);
    assert_eq!(record.rotation, [10.0, 200.0, 190.0]);
    assert_eq!(record.items.held_slot, 4);
    assert!(record.items.slots[4].is_some());
    (level, record)
}

fn returns_with(level: &mut Server, record: &PlayerRecord) {
    let mut out = Vec::new();
    load_rest(level, 1, &mut out);
    level.handle(1, initialised(1), &mut out);
    assert_eq!(level.player(1).map(|s| s.record()).as_ref(), Some(record));
    let started = packets(&out).find_map(|(_, packet)| match packet {
        GamePacket::StartGame(start) => Some(start),
        _ => None,
    });
    let Some(started) = started else {
        unreachable!("the player must receive StartGame");
    };
    assert_eq!(started.player_position, [9.5, 65.62, -3.5]);
    assert_eq!((started.pitch, started.yaw), (10.0, 200.0));
    assert_eq!(started.world_spawn, [0, 64, 0]);
    let held: Vec<u8> = packets(&out)
        .filter_map(|(_, packet)| match packet {
            GamePacket::HeldItemUpdate(held) => Some(held.hotbar_slot),
            _ => None,
        })
        .collect();
    assert_eq!(held, [4]);
}

#[test]
fn a_player_that_returns_before_the_save_continues_where_it_left() {
    let (mut level, record) = visit();
    level.leave(1, &mut Vec::new());
    level.0.join(1, profile(1), &mut Vec::new());
    assert!(level.take_player_requests().is_empty());
    returns_with(&mut level, &record);
}

#[test]
fn a_second_login_continues_from_the_first() {
    let (mut level, record) = visit();
    let mut out = Vec::new();
    level.0.join(2, profile(1), &mut out);
    assert!(level.take_player_requests().is_empty());
    load_rest(&mut level, 2, &mut out);
    level.handle(2, initialised(2), &mut out);
    assert_eq!(level.player(2).map(|s| s.record()), Some(record));
}

#[test]
fn a_saved_player_is_requested_and_restored() {
    let (mut level, record) = visit();
    level.leave(1, &mut Vec::new());
    let players = save_now(&mut level);
    assert_eq!(players.len(), 1);
    assert_eq!(
        (&players[0].account, &players[0].record),
        (&account(1), &record)
    );
    confirm(&mut level, &players);
    let mut out = Vec::new();
    level.0.join(1, profile(1), &mut out);
    assert!(out.is_empty());
    assert_eq!(level.take_player_requests(), [(1, account(1))]);
    level
        .0
        .handle(1, pack(PackResponse::HaveAllPacks), &mut out);
    assert!(out.is_empty());
    let loaded = LoadedPlayer::Saved(Box::new(record.clone()));
    level.load_player(1, loaded, &mut out);
    returns_with(&mut level, &record);
    assert!(save_now(&mut level).is_empty());
}

#[test]
fn only_changed_players_are_saved_and_a_failed_save_is_repeated() {
    let (mut level, _) = visit();
    spawn(&mut level, 2);
    let first = save_now(&mut level);
    assert_eq!(first.len(), 2);
    level.0.finish_save(&[], &[first[1].saved()]);
    let again = save_now(&mut level);
    assert_eq!(again, first[..1]);

    level.handle(1, walk([8.5, 65.62, -3.5]), &mut Vec::new());
    level.leave(1, &mut Vec::new());
    confirm(&mut level, &again);
    let last = save_now(&mut level);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].record.position[0], 8.5);
    confirm(&mut level, &last);
    assert!(save_now(&mut level).is_empty());
    assert!(!level.is_saving());
}

#[test]
fn closing_saves_every_player() {
    let (mut level, record) = visit();
    level.close(&Disconnect::new(68, "closed"), &mut Vec::new());
    let Some(unsaved) = level.take_unsaved() else {
        unreachable!("the player must be saved");
    };
    assert_eq!(unsaved.players.len(), 1);
    assert_eq!(unsaved.players[0].record, record);
    confirm(&mut level, &unsaved.players);
    assert!(!level.is_saving());
}

#[test]
fn an_unreadable_player_is_turned_away_and_never_saved() {
    let mut level = level();
    let mut out = Vec::new();
    level.0.join(1, profile(1), &mut out);
    assert_eq!(level.take_player_requests().len(), 1);
    level.load_player(1, LoadedPlayer::Unreadable, &mut out);
    assert!(matches!(out.as_slice(), [(1, LevelEvent::Kick(_))]));
    assert!(level.is_empty());
    assert!(save_now(&mut level).is_empty());
}

#[test]
fn a_late_answer_for_a_player_that_left_is_ignored() {
    let mut level = level();
    let mut out = Vec::new();
    level.0.join(1, profile(1), &mut out);
    assert_eq!(level.take_player_requests().len(), 1);
    level.leave(1, &mut out);
    level.load_player(1, LoadedPlayer::New, &mut out);
    assert!(out.is_empty() && level.is_empty());

    spawn(&mut level, 2);
    let record = level.player(2).map(|session| session.record());
    level.load_player(2, LoadedPlayer::Unreadable, &mut out);
    assert!(out.is_empty());
    assert_eq!(level.player(2).map(|session| session.record()), record);
}

#[test]
fn a_player_lost_below_the_world_returns_at_the_spawn() {
    let (mut level, mut record) = visit();
    level.leave(1, &mut Vec::new());
    let players = save_now(&mut level);
    confirm(&mut level, &players);
    record.position[1] = -65.0;
    level.0.join(1, profile(1), &mut Vec::new());
    assert_eq!(level.take_player_requests().len(), 1);
    let loaded = LoadedPlayer::Saved(Box::new(record.clone()));
    level.load_player(1, loaded, &mut Vec::new());
    load_rest(&mut level, 1, &mut Vec::new());
    level.handle(1, initialised(1), &mut Vec::new());
    record.position = settings().position;
    assert_eq!(level.player(1).map(|s| s.record()), Some(record));
}

#[test]
fn player_requests_are_bounded() {
    let mut level = Server::new(
        world(),
        SpawnCatalog::default(),
        LevelSettings {
            max_players: 200,
            ..settings()
        },
    );
    let mut out = Vec::new();
    for id in 1..=100 {
        level.0.join(id, profile(id), &mut out);
    }
    for id in 1..=10 {
        level.leave(id, &mut out);
    }
    let requested = level.take_player_requests();
    assert_eq!(requested.len(), MAX_LOADING_PLAYERS);
    assert_eq!(requested[0].0, 11);
    assert!(level.take_player_requests().is_empty());
    level.load_player(11, LoadedPlayer::New, &mut out);
    assert_eq!(level.take_player_requests().len(), 1);
}

fn effects(out: &Events, id: PlayerId) -> Vec<GamePacket> {
    packets(out)
        .filter(|(target, packet)| {
            *target == id
                && matches!(
                    packet,
                    GamePacket::WorldEvent(_) | GamePacket::WorldSound(_)
                )
        })
        .map(|(_, packet)| packet.clone())
        .collect()
}

#[test]
fn plays_broken_blocks_at_once_for_their_author_and_on_the_tick_for_others() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let expected = [GamePacket::WorldEvent(WorldEvent {
        event: WORLD_EVENT_DESTROY_BLOCK,
        position: [1.5, 63.5, -1.5],
        data: block("minecraft:stone").cast_signed(),
    })];

    let mut out = Vec::new();
    level.handle(1, break_block([1, 63, -2]), &mut out);
    assert_eq!(effects(&out, 1), expected);
    assert!(effects(&out, 2).is_empty());

    out.clear();
    level.tick(&mut out);
    assert!(effects(&out, 1).is_empty());
    assert_eq!(effects(&out, 2), expected);

    out.clear();
    level.tick(&mut out);
    assert!(effects(&out, 2).is_empty());
}

#[test]
fn plays_placed_blocks_and_stays_silent_for_rejected_edits() {
    let mut level = building_level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    act(&mut level, 1, equip(-1, 1, 28, 0), &mut out);
    act(&mut level, 1, break_block([4, 63, 3]), &mut out);
    out.clear();

    act(&mut level, 1, place_beside([3, 63, 3]), &mut out);
    let stone = block("minecraft:stone");
    assert_eq!(level.block([4, 63, 3]), stone);
    let expected = [GamePacket::WorldSound(WorldSound {
        sound: SOUND_PLACE,
        position: [4.0, 63.0, 3.0],
        data: stone.cast_signed(),
        is_from_player: false,
    })];
    assert_eq!(effects(&out, 1), expected);
    assert_eq!(effects(&out, 2), expected);

    out.clear();
    act(&mut level, 1, place_beside([3, 63, 3]), &mut out);
    act(&mut level, 1, break_block([60, 63, 3]), &mut out);
    act(&mut level, 1, break_block([4, 70, 3]), &mut out);
    assert!(effects(&out, 1).is_empty() && effects(&out, 2).is_empty());
}

#[test]
fn keeps_effects_from_players_without_the_chunk_or_still_spawning() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    load(&mut level, 3);
    let mut out = Vec::new();
    act(&mut level, 1, break_block([1, 63, 1]), &mut out);
    assert_eq!(effects(&out, 2).len(), 1);
    assert!(effects(&out, 3).is_empty());
    assert_eq!(updates(&out, 3).len(), 1);

    for step in 1_u8..=16 {
        let x = 0.5 + 10.0 * f32::from(step);
        act(&mut level, 1, walk([x, 65.62, 0.5]), &mut out);
    }
    out.clear();
    act(&mut level, 1, break_block([160, 63, 0]), &mut out);
    assert_eq!(effects(&out, 1).len(), 1);
    assert!(effects(&out, 2).is_empty());
}

#[test]
fn limits_the_effects_of_others_but_never_the_blocks() {
    let mut level = level();
    spawn(&mut level, 1);
    spawn(&mut level, 2);
    let mut out = Vec::new();
    for x in 0..10 {
        for z in 0..10 {
            level.handle(1, break_block([x - 5, 63, z - 5]), &mut out);
        }
    }
    assert_eq!(effects(&out, 1).len(), 100);
    level.tick(&mut out);
    assert_eq!(effects(&out, 2).len(), MAX_BLOCK_EFFECTS_PER_TICK);
    assert_eq!(updates(&out, 2).len(), 100);
}

fn button(name: &str, is_pressed: i8) -> u32 {
    let blocks = palette();
    let name = format!("minecraft:{name}");
    let mut states = blocks
        .default_state(&name)
        .and_then(|block| blocks.state(block))
        .map(|state| state.states.clone())
        .unwrap_or_default();
    let pressed = xo_nbt::NbtTag::Byte(is_pressed);
    states.insert("button_pressed_bit".to_owned(), pressed);
    let found = blocks.hash(&name, &states);
    assert!(found.is_some(), "{name} is not in the palette");
    found.unwrap_or_default()
}

const BUTTON: [i32; 3] = [3, 64, 3];

fn button_level(block: u32) -> Server {
    let mut world = world();
    world.load([0, 0], world.generate([0, 0]));
    assert!(world.set(BUTTON, block).is_ok());
    Server::new(
        world,
        SpawnCatalog {
            blocks: palette(),
            ..SpawnCatalog::default()
        },
        settings(),
    )
}

fn sounds(out: &Events, id: PlayerId) -> Vec<(&'static str, i32)> {
    effects(out, id)
        .into_iter()
        .filter_map(|packet| match packet {
            GamePacket::WorldSound(sound) => Some((sound.sound, sound.data)),
            _ => None,
        })
        .collect()
}

#[test]
fn buttons_come_back_up_on_time_for_everyone() {
    for (name, ticks) in [
        ("wooden_button", WOODEN_BUTTON_TICKS),
        ("cherry_button", WOODEN_BUTTON_TICKS),
        ("stone_button", STONE_BUTTON_TICKS),
        ("polished_blackstone_button", STONE_BUTTON_TICKS),
    ] {
        let [up, down] = [0, 1].map(|is_pressed| button(name, is_pressed));
        let mut level = button_level(up);
        spawn(&mut level, 1);
        spawn(&mut level, 2);
        let mut out = Vec::new();
        level.handle(1, place_beside(BUTTON), &mut out);
        assert_eq!(level.block(BUTTON), down);
        assert_eq!(sounds(&out, 1), [("button.click_on", down.cast_signed())]);
        for tick in 1..ticks {
            level.tick(&mut out);
            if tick == 5 {
                level.handle(2, place_beside(BUTTON), &mut out);
            }
        }
        assert_eq!(level.block(BUTTON), down, "{name}");
        assert_eq!(sounds(&out, 1).len(), 1);
        assert_eq!(sounds(&out, 2), [("button.click_on", down.cast_signed())]);
        out.clear();
        level.tick(&mut out);
        assert_eq!(level.block(BUTTON), up, "{name}");
        for id in [1, 2] {
            assert_eq!(updates(&out, id), [(BUTTON, up)]);
            assert_eq!(sounds(&out, id), [("button.click_off", up.cast_signed())]);
        }
    }
}

#[test]
fn a_broken_button_does_not_come_back() {
    let mut level = button_level(button("stone_button", 0));
    spawn(&mut level, 1);
    let mut out = Vec::new();
    level.handle(1, place_beside(BUTTON), &mut out);
    level.handle(1, break_block(BUTTON), &mut out);
    level.tick(&mut out);
    out.clear();
    for _ in 0..STONE_BUTTON_TICKS {
        level.tick(&mut out);
    }
    assert_eq!(level.block(BUTTON), block("minecraft:air"));
    assert!(out.is_empty());
}

#[test]
fn a_button_left_down_by_a_crash_is_released_after_a_click() {
    let mut level = button_level(button("stone_button", 1));
    spawn(&mut level, 1);
    let mut out = Vec::new();
    level.handle(1, place_beside(BUTTON), &mut out);
    assert!(sounds(&out, 1).is_empty());
    for _ in 0..STONE_BUTTON_TICKS {
        level.tick(&mut out);
    }
    assert_eq!(level.block(BUTTON), button("stone_button", 0));
}

#[test]
fn closing_releases_the_buttons_before_the_last_save() {
    let up = button("wooden_button", 0);
    let mut level = button_level(up);
    spawn(&mut level, 1);
    let mut out = Vec::new();
    level.handle(1, place_beside(BUTTON), &mut out);
    level.close(&Disconnect::new(DISCONNECT_SHUTDOWN, "bye"), &mut out);
    let saved = level.take_unsaved_columns();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].column.block(BUTTON), up);
}

#[test]
fn a_pressed_button_keeps_its_saved_column_until_it_is_released() {
    let [up, down] = [0, 1].map(|is_pressed| button("wooden_button", is_pressed));
    let mut level = button_level(up);
    let mut out = Vec::new();
    let unload = SAVE_INTERVAL_TICKS + UNLOAD_INTERVAL_TICKS;
    for _ in 0..unload - 20 {
        level.tick(&mut out);
    }
    spawn(&mut level, 1);
    level.handle(1, place_beside(BUTTON), &mut out);
    level.leave(1, &mut out);
    let unsaved = level.take_unsaved_columns();
    let saved: Vec<SavedColumn> = unsaved.iter().map(UnsavedColumn::saved).collect();
    assert_eq!(saved.len(), 1);
    level.finish_save(&saved);
    for _ in 0..20 {
        level.tick(&mut out);
    }
    assert_eq!(level.world().loaded_columns(), 1);
    assert_eq!(level.block(BUTTON), down);
    for _ in 0..WOODEN_BUTTON_TICKS {
        level.tick(&mut out);
    }
    assert_eq!(level.block(BUTTON), up);
}

fn without_connections(column: &Column, position: [i32; 2]) -> Column {
    let blocks = palette();
    let records: Vec<(Vec<u8>, Vec<u8>)> = column
        .to_disk(position, &blocks)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|record| {
            let mut value = record.value?.to_vec();
            for side in ["east", "north", "south", "west"] {
                let name = format!("minecraft:connection_{side}");
                let field = [&[1, 26 - u8::from(side.len() == 4), 0], name.as_bytes()].concat();
                while let Some(at) = value.windows(field.len()).position(|part| part == field) {
                    value.drain(at..=at + field.len());
                }
            }
            Some((record.key, value))
        })
        .collect();
    let stored = records
        .iter()
        .map(|(key, value)| (key.as_slice(), value.as_slice()));
    let air = block("minecraft:air");
    let old = Column::from_disk(position, air, &blocks, &BlockUpgrades::default(), stored);
    let Ok(Some(old)) = old else {
        unreachable!("{old:?}")
    };
    old
}

#[test]
fn fences_of_an_older_game_connect_once_their_neighbours_are_loaded() {
    let fence = block("minecraft:oak_fence");
    let catalog = xo_vanilla::load().unwrap_or_default();
    let mut level = Server::new(world(), catalog, settings());
    let mut out = Vec::new();
    level.0.join(1, profile(1), &mut out);
    for (id, _) in level.take_player_requests() {
        level.load_player(id, LoadedPlayer::New, &mut out);
    }
    for packet in [
        pack(PackResponse::HaveAllPacks),
        pack(PackResponse::Completed),
        radius(),
    ] {
        level.0.handle(1, packet, &mut out);
    }
    let connections = |level: &Server, position| {
        let blocks = palette();
        let Some(state) = blocks.state(level.block(position)) else {
            unreachable!("the block is known");
        };
        assert_eq!(state.name, "minecraft:oak_fence");
        ["west", "east", "north", "south"].map(|side| {
            state.states.get(&format!("minecraft:connection_{side}")) == Some(&NbtTag::Byte(1))
        })
    };
    let mut held = Vec::new();
    loop {
        let requests = level.take_column_requests();
        if requests.is_empty() {
            break;
        }
        for position in requests {
            let mut column = level.world().generate(position);
            let edits: &[[i32; 3]] = match position {
                [0, 0] => &[[14, 64, 3], [15, 64, 3]],
                [1, 0] => &[[0, 64, 3]],
                _ => &[],
            };
            for edit in edits {
                column.set(*edit, fence);
            }
            if !edits.is_empty() {
                column = without_connections(&column, position);
            }
            if position == [2, 0] {
                held.push(column);
            } else {
                level.load(position, column, &mut out);
            }
        }
    }
    assert_eq!(
        connections(&level, [14, 64, 3]),
        [false, true, false, false]
    );
    assert_eq!(connections(&level, [15, 64, 3]), [true, true, false, false]);
    assert_eq!(connections(&level, [16, 64, 3]), [false; 4]);
    for column in held {
        level.load([2, 0], column, &mut out);
    }
    assert_eq!(
        connections(&level, [16, 64, 3]),
        [true, false, false, false]
    );
}

fn shown_times(out: &Events) -> Vec<(PlayerId, i32)> {
    packets(out)
        .filter_map(|(id, packet)| match packet {
            GamePacket::SetTime(time) => Some((id, *time)),
            _ => None,
        })
        .collect()
}

#[test]
fn everyone_sees_the_time_of_the_level() {
    let mut level = level();
    for _ in 0..50 {
        level.tick(&mut Vec::new());
    }
    let mut out = load(&mut level, 1);
    level.handle(1, initialised(1), &mut out);
    assert_eq!(shown_times(&out), [(1, 1_050)]);
    spawn(&mut level, 2);
    out.clear();
    while level.time() < 1_200 {
        level.tick(&mut out);
    }
    assert_eq!(shown_times(&out), [(1, 1_200), (2, 1_200)]);
    assert_eq!(level.time(), 1_200);
}

#[test]
fn a_stopped_time_does_not_pass() {
    let settings = LevelSettings {
        time: -1,
        daylight_cycle: false,
        ..settings()
    };
    let catalog = SpawnCatalog {
        blocks: palette(),
        ..SpawnCatalog::default()
    };
    let mut level = Server::new(world(), catalog, settings);
    let mut out = load(&mut level, 1);
    level.handle(1, initialised(1), &mut out);
    for _ in 0..TIME_INTERVAL_TICKS {
        level.tick(&mut out);
    }
    assert_eq!(shown_times(&out), [(1, 191_999)]);
    assert_eq!(level.time(), -1);
}

#[test]
fn closing_saves_the_time_and_can_be_repeated() {
    let mut level = level();
    level.tick(&mut Vec::new());
    level.close(&Disconnect::new(68, "closed"), &mut Vec::new());
    for _ in 0..2 {
        assert!(matches!(level.take_unsaved(), Some(unsaved) if unsaved.time == 1_001));
        level.0.finish_save(&[], &[]);
        assert!(!level.is_saving() && level.take_unsaved().is_none());
        level.request_save();
    }
}

#[test]
fn a_new_time_is_saved_even_when_nothing_else_changed() {
    let mut level = level();
    let commands = xo_player::vanilla_commands();
    assert!(
        commands
            .map(|commands| level.0.set_commands(commands))
            .is_ok()
    );
    level.0.run_console("time set 18000", &mut Vec::new());
    let time = |level: &mut Server| level.0.take_unsaved().map(|unsaved| unsaved.time);
    assert_eq!(time(&mut level), Some(18_000));
    level.0.fail_save();
    level.0.request_save();
    assert_eq!(time(&mut level), Some(18_000));
    level.finish_save(&[]);
    level.0.request_save();
    assert_eq!(time(&mut level), None);
}
