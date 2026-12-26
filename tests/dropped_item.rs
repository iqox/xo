use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    DROPPED_ITEM_LIFE_TICKS, DROPPED_ITEM_SIZE, DroppedItem, INVENTORY_SLOTS, InventoryItems,
    Level, LevelEvent, LevelSettings, LoadedPlayer, MAX_DROPPED_ITEMS_PER_CHUNK, PlayerId,
    PlayerProfile, PlayerRecord, UNLOAD_INTERVAL_TICKS, keep_last_movements,
};
use xo_protocol::{
    ACTOR_EVENT_STACK_SIZE, BLOCK_ACTION_PREDICT_DESTROY, BlockAction, CONTAINER_CURSOR,
    CONTAINER_HOTBAR, ContainerClose, GameMode, GamePacket, HeldItem, InventoryTransaction,
    ItemDrop, ItemStack, MoveActorAbsolute, PackResponse, PlayerAuthInput, RequestChunkRadius,
    ResourcePackClientResponse, SetActorMotion, SetLocalPlayerAsInitialised, Skin, SlotRef,
    SpawnCatalog, StackAction, StackOutcome, StackRequest, TakeItemActor,
};
use xo_world::{Column, UnsavedColumn, World};

const FLOOR: f32 = 64.0;

fn catalog() -> &'static SpawnCatalog {
    static CATALOG: LazyLock<SpawnCatalog> =
        LazyLock::new(|| xo_vanilla::load().unwrap_or_default());
    &CATALOG
}

fn block(name: &str) -> u32 {
    let name = format!("minecraft:{name}");
    catalog().blocks.default_state(&name).unwrap_or_default()
}

fn item(name: &str, count: u16) -> ItemStack {
    let name = format!("minecraft:{name}");
    let mut items = catalog().items.iter();
    let network_id = items
        .find(|entry| entry.name == name)
        .map_or(0, |entry| i32::from(entry.runtime_id));
    let mut creative = catalog().creative.items.iter();
    let created = creative.find(|entry| entry.item.network_id == network_id);
    ItemStack {
        count,
        ..created.map_or_else(ItemStack::empty, |entry| entry.item.clone())
    }
}

fn flat(blocks: &[([i32; 3], u32)]) -> World {
    let mut layers = vec![block("air"); 127];
    layers.push(block("stone"));
    let mut world = World::flat(block("air"), &layers);
    for (position, block) in blocks {
        let column = [position[0] >> 4, position[2] >> 4];
        if !world.is_loaded(column) {
            world.load(column, world.generate(column));
        }
        assert!(world.set(*position, *block).is_ok());
    }
    world
}

fn dropped_entity(name: &str, count: i8, position: [f32; 3], motion: [f32; 3]) -> NbtTag {
    let vector = |value: [f32; 3]| NbtTag::List(value.map(NbtTag::Float).to_vec());
    compound(&[
        ("identifier", NbtTag::String("minecraft:item".to_owned())),
        ("Pos", vector(position)),
        ("Motion", vector(motion)),
        (
            "Item",
            compound(&[
                ("Name", NbtTag::String(format!("minecraft:{name}"))),
                ("Count", NbtTag::Byte(count)),
                ("Damage", NbtTag::Short(0)),
            ]),
        ),
    ])
}

fn compound(fields: &[(&str, NbtTag)]) -> NbtTag {
    let fields = fields.iter().cloned();
    NbtTag::Compound(
        fields
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn with_entities(mut world: World, entities: Vec<NbtTag>) -> World {
    if !world.is_loaded([0, 0]) {
        world.load([0, 0], world.generate([0, 0]));
    }
    let entities = entities.into_iter().map(Arc::new).collect();
    assert!(world.set_entities([0, 0], entities).is_ok());
    world
}

struct Server {
    level: Level,
    disk: BTreeMap<[i32; 2], Column>,
    sent: BTreeMap<PlayerId, Vec<GamePacket>>,
    request_id: i32,
}

impl Server {
    fn new(world: World) -> Self {
        Self::in_mode(world, GameMode::Creative)
    }

    fn in_mode(world: World, game_mode: GameMode) -> Self {
        let settings = LevelSettings {
            game_mode,
            position: [0.5, FLOOR, 0.5],
            world_name: "xo".to_owned(),
            time: 1_000,
            daylight_cycle: false,
            max_chunk_radius: 4,
            max_players: 8,
        };
        Self {
            level: Level::new(world, catalog().clone(), settings),
            disk: BTreeMap::new(),
            sent: BTreeMap::new(),
            request_id: 1,
        }
    }

    fn with_player(world: World, items: InventoryItems) -> Self {
        let mut server = Self::new(world);
        server.spawn(1, items);
        server
    }

    fn collect(&mut self, mut out: Vec<(PlayerId, LevelEvent)>) {
        loop {
            let requests = self.level.take_column_requests();
            if requests.is_empty() {
                break;
            }
            for position in requests {
                let stored = self.disk.get(&position).cloned();
                let column = stored.unwrap_or_else(|| self.level.world().generate(position));
                self.level.load(position, column, &mut out);
            }
        }
        for (id, event) in out {
            if let LevelEvent::Packets(packets) = event {
                self.sent.entry(id).or_default().extend(packets);
            }
        }
    }

    fn spawn(&mut self, id: PlayerId, items: InventoryItems) {
        self.spawn_at(id, items, [0.5, FLOOR, 0.5], [0.0; 3]);
    }

    fn spawn_at(
        &mut self,
        id: PlayerId,
        items: InventoryItems,
        position: [f32; 3],
        rotation: [f32; 3],
    ) {
        let mut uuid = [0; 16];
        uuid[..8].copy_from_slice(&id.to_le_bytes());
        let profile = PlayerProfile {
            name: format!("player{id}"),
            uuid,
            xuid: String::new(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        };
        let record = PlayerRecord {
            position,
            rotation,
            items,
            set_aside: Vec::new(),
            ..PlayerRecord::default()
        };
        let mut out = Vec::new();
        self.level.join(id, profile, &mut out);
        for (id, _) in self.level.take_player_requests() {
            let loaded = LoadedPlayer::Saved(Box::new(record.clone()));
            self.level.load_player(id, loaded, &mut out);
        }
        self.collect(out);
        for response in [PackResponse::HaveAllPacks, PackResponse::Completed] {
            self.handle(
                id,
                GamePacket::ResourcePackClientResponse(ResourcePackClientResponse { response }),
            );
        }
        self.handle(
            id,
            GamePacket::RequestChunkRadius(RequestChunkRadius {
                radius: 2,
                max_radius: 2,
            }),
        );
        let initialised = SetLocalPlayerAsInitialised { runtime_id: id };
        self.handle(id, GamePacket::SetLocalPlayerAsInitialised(initialised));
        assert!(self.level.player(id).is_some());
        self.ticks(8);
        self.sent.clear();
    }

    fn handle(&mut self, id: PlayerId, packet: GamePacket) {
        let mut out = Vec::new();
        self.level.handle(id, packet, &mut out);
        self.collect(out);
    }

    fn tick(&mut self) {
        let mut out = Vec::new();
        self.level.tick(&mut out);
        self.collect(out);
    }

    fn ticks(&mut self, count: u64) {
        for _ in 0..count {
            self.tick();
        }
    }

    fn settle(&mut self) {
        for _ in 0..400 {
            if self
                .level
                .dropped_items()
                .iter()
                .all(|(_, item)| item.is_resting())
            {
                return;
            }
            self.tick();
        }
        unreachable!("{:?}", self.items());
    }

    fn press_drop(&mut self, id: PlayerId, slot: u32, held: &ItemStack, count: u16) {
        let item = ItemDrop {
            slot,
            held: HeldItem {
                network_id: held.network_id,
                count: held.count,
                metadata: held.metadata,
                block_runtime_id: held.block_runtime_id,
                stack_id: 0,
            },
            count,
        };
        let request_id = 0;
        let drop = InventoryTransaction::Drop { request_id, item };
        self.handle(id, GamePacket::InventoryTransaction(drop));
    }

    fn drop_from(&mut self, id: PlayerId, source: SlotRef, count: u8) -> bool {
        self.request_id -= 2;
        let request = StackRequest {
            id: self.request_id,
            actions: vec![StackAction::Drop { count, source }],
        };
        self.handle(id, GamePacket::ItemStackRequest(vec![request]));
        let sent = self.sent.get(&id).and_then(|sent| {
            sent.iter().rev().find_map(|packet| match packet {
                GamePacket::ItemStackResponse(responses) => responses.first(),
                _ => None,
            })
        });
        matches!(
            sent.map(|response| &response.outcome),
            Some(StackOutcome::Accepted(_))
        )
    }

    fn walk(&mut self, id: PlayerId, position: [f32; 3]) {
        self.act(id, position, Vec::new());
    }

    fn break_block(&mut self, id: PlayerId, from: [f32; 3], position: [i32; 3]) {
        let action = BlockAction {
            action: BLOCK_ACTION_PREDICT_DESTROY,
            position,
            face: 1,
        };
        self.act(id, from, vec![action]);
    }

    fn act(&mut self, id: PlayerId, [x, y, z]: [f32; 3], block_actions: Vec<BlockAction>) {
        self.handle(
            id,
            GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
                flags: 0,
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                position: [x, y + 1.62, z],
                tick: 0,
                use_item: None,
                stack_request: None,
                block_actions,
            })),
        );
    }

    fn items(&self) -> Vec<DroppedItem> {
        let items = self.level.dropped_items().iter();
        items.map(|(_, item)| item.clone()).collect()
    }

    fn only_item(&self) -> DroppedItem {
        let items = self.items();
        let [item] = items.as_slice() else {
            unreachable!("{items:?}")
        };
        item.clone()
    }

    fn take_sent(&mut self, id: PlayerId) -> Vec<GamePacket> {
        self.sent.remove(&id).unwrap_or_default()
    }

    fn held(&self, id: PlayerId, slot: usize) -> u16 {
        let player = self.level.player(id);
        player
            .and_then(|player| player.inventory().slot(slot))
            .map_or(0, |stack| stack.count)
    }

    fn save(&mut self) -> Vec<UnsavedColumn> {
        self.level.request_save();
        let unsaved = self.level.take_unsaved();
        let columns = unsaved.map(|unsaved| unsaved.columns).unwrap_or_default();
        let saved: Vec<_> = columns.iter().map(UnsavedColumn::saved).collect();
        self.level.finish_save(&saved, &[]);
        for unsaved in &columns {
            self.disk.insert(unsaved.position, unsaved.column.clone());
        }
        columns
    }
}

fn hotbar(stacks: &[ItemStack]) -> InventoryItems {
    let mut items = InventoryItems::default();
    for (slot, stack) in items.slots.iter_mut().zip(stacks) {
        *slot = Some(stack.clone());
    }
    items
}

fn slot(container: u8, slot: u8, stack_id: i32) -> SlotRef {
    SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id,
    }
}

fn near(left: f32, right: f32) -> bool {
    (left - right).abs() < 1e-3
}

fn physics(blocks: &[([i32; 3], u32)], position: [f32; 3], motion: [f32; 3]) -> Server {
    let entity = dropped_entity("diamond", 1, position, motion);
    let world = with_entities(flat(blocks), vec![entity]);
    let mut server = Server::new(world);
    server.spawn_at(1, InventoryItems::default(), [40.5, FLOOR, 0.5], [0.0; 3]);
    server
}

#[test]
fn the_drop_key_throws_items_where_the_player_looks() {
    let stone = item("stone", 64);
    let mut server = Server::with_player(flat(&[]), hotbar(std::slice::from_ref(&stone)));
    server.spawn(2, InventoryItems::default());
    server.press_drop(1, 0, &stone, 1);
    assert_eq!(server.held(1, 0), 63);
    let answer = server.take_sent(1);
    assert!(matches!(
        answer.as_slice(),
        [GamePacket::InventorySlot(update)] if update.slot == 0 && update.item.stack.count == 63
    ));

    server.tick();
    let thrown = server.only_item();
    assert_eq!(
        (thrown.stack().count, thrown.stack().network_id),
        (1, stone.network_id)
    );
    for player in [1, 2] {
        let sent = server.take_sent(player);
        let added = sent.iter().any(|packet| {
            matches!(packet, GamePacket::AddItemActor(added) if added.item.stack == *thrown.stack()
                && added.position == thrown.position())
        });
        assert!(added, "{sent:?}");
    }
    server.settle();
    let [x, y, z] = server.only_item().position();
    assert!(near(x, 0.5) && near(y, FLOOR) && z > 2.0, "{:?}", [x, y, z]);
}

#[test]
fn resting_items_send_nothing() {
    let stone = item("stone", 64);
    let mut server = Server::with_player(flat(&[]), hotbar(std::slice::from_ref(&stone)));
    server.press_drop(1, 0, &stone, 64);
    assert_eq!(server.held(1, 0), 0);
    server.tick();
    server.take_sent(1);
    server.tick();
    let moving = server.take_sent(1);
    assert!(matches!(
        moving.as_slice(),
        [
            GamePacket::MoveActorAbsolute(_),
            GamePacket::SetActorMotion(_)
        ]
    ));
    server.settle();
    let last = server.take_sent(1);
    assert!(matches!(
        last.last(),
        Some(GamePacket::SetActorMotion(motion)) if motion.velocity == [0.0; 3]
    ));
    server.ticks(20);
    assert_eq!(server.take_sent(1), []);
}

#[test]
fn a_crowd_of_falling_items_takes_turns_to_be_shown() {
    let mut world = flat(&[]);
    for column in [[0, 0], [1, 0], [0, 1], [1, 1]] {
        world.load(column, world.generate(column));
        let entities = (0..256_i16).map(|index| {
            let place = |axis: i32, step: i16| (axis * 16) as f32 + 0.5 + f32::from(step);
            let position = [
                place(column[0], index % 16),
                300.0,
                place(column[1], index / 16),
            ];
            Arc::new(dropped_entity("diamond_sword", 1, position, [0.0; 3]))
        });
        assert!(world.set_entities(column, entities.collect()).is_ok());
    }
    let mut server = Server::with_player(world, InventoryItems::default());
    let mut shown = BTreeMap::new();
    for _ in 0..4 {
        server.tick();
        let sent = server.take_sent(1);
        assert!(sent.len() <= 2 * 256 + 8, "{}", sent.len());
        for packet in sent {
            if let GamePacket::MoveActorAbsolute(movement) = packet {
                assert_eq!(shown.insert(movement.runtime_id, movement.position), None);
            }
        }
    }
    assert_eq!(shown.len(), 1_024);
    server.settle();
    for packet in server.take_sent(1) {
        if let GamePacket::MoveActorAbsolute(movement) = packet {
            shown.insert(movement.runtime_id, movement.position);
        }
    }
    for (id, item) in server.level.dropped_items().iter() {
        let [x, y, z] = item.position();
        assert_eq!(shown.get(&id), Some(&[x, y + DROPPED_ITEM_SIZE / 2.0, z]));
    }
}

#[test]
fn a_drop_the_server_does_not_hold_is_refused_and_corrected() {
    let stone = item("stone", 10);
    let mut server = Server::with_player(flat(&[]), hotbar(std::slice::from_ref(&stone)));
    let dirt = item("dirt", 10);
    let corrected = |server: &mut Server| {
        server.tick();
        let sent = server.take_sent(1);
        sent.iter()
            .any(|packet| matches!(packet, GamePacket::InventoryContent(_)))
    };
    for (slot, held, count) in [
        (0, &dirt, 1),
        (0, &stone, 11),
        (0, &stone, 0),
        (0, &stone, u16::MAX),
        (1, &stone, 1),
        (36, &stone, 1),
        (u32::MAX, &stone, 1),
    ] {
        server.press_drop(1, slot, held, count);
        assert!(corrected(&mut server), "{slot} {count}");
    }
    let mismatch = GamePacket::InventoryTransaction(InventoryTransaction::Mismatch);
    server.handle(1, mismatch);
    assert!(corrected(&mut server));
    assert_eq!(server.items(), []);
    assert_eq!(server.held(1, 0), 10);
}

#[test]
fn spectators_drop_nothing() {
    let stone = item("stone", 10);
    let mut server = Server::in_mode(flat(&[]), GameMode::Spectator);
    server.spawn(1, hotbar(std::slice::from_ref(&stone)));
    server.press_drop(1, 0, &stone, 1);
    assert!(!server.drop_from(1, slot(CONTAINER_HOTBAR, 0, 1), 1));
    assert_eq!(server.items(), []);
    assert_eq!(server.held(1, 0), 10);
}

#[test]
fn items_dragged_out_of_the_inventory_are_thrown() {
    let mut items = hotbar(&[item("stone", 10)]);
    items.cursor = Some(item("diamond", 5));
    let mut server = Server::with_player(flat(&[]), items);
    assert!(server.drop_from(1, slot(CONTAINER_CURSOR, 0, 2), 5));
    assert!(server.drop_from(1, slot(CONTAINER_HOTBAR, 0, 1), 3));
    assert_eq!(server.held(1, 0), 7);
    let counts: Vec<u16> = server
        .items()
        .iter()
        .map(|item| item.stack().count)
        .collect();
    assert_eq!(counts, [5, 3]);
}

#[test]
fn a_cursor_with_no_room_to_return_is_thrown_when_the_inventory_closes() {
    let mut items = hotbar(&vec![item("stone", 64); INVENTORY_SLOTS]);
    items.cursor = Some(item("diamond", 5));
    let mut server = Server::with_player(flat(&[]), items);
    server.handle(
        1,
        GamePacket::ContainerClose(ContainerClose {
            window: 0,
            container_type: 0,
            server_side: false,
        }),
    );
    assert_eq!(server.only_item().stack(), &item("diamond", 5));
    let player = server.level.player(1);
    assert!(player.is_some_and(|player| player.inventory().cursor().is_none()));
}

#[test]
fn a_full_chunk_takes_no_more_items() {
    let entities = (0..MAX_DROPPED_ITEMS_PER_CHUNK)
        .map(|index| {
            let place = |index: usize| (index % 16) as f32 + 0.5;
            let position = [place(index), FLOOR, place(index / 16)];
            dropped_entity("diamond", 64, position, [0.0; 3])
        })
        .collect();
    let stone = item("stone", 10);
    let mut server = Server::new(with_entities(flat(&[]), entities));
    server.spawn_at(
        1,
        hotbar(std::slice::from_ref(&stone)),
        [8.5, 90.0, 8.5],
        [0.0; 3],
    );
    server.press_drop(1, 0, &stone, 1);
    assert!(!server.drop_from(1, slot(CONTAINER_HOTBAR, 0, 1), 1));
    assert_eq!(server.items().len(), MAX_DROPPED_ITEMS_PER_CHUNK);
    assert_eq!(server.held(1, 0), 10);

    server.walk(1, [15.9, 90.0, 8.5]);
    server.walk(1, [16.1, 90.0, 8.5]);
    server.press_drop(1, 0, &stone, 1);
    assert_eq!(server.items().len(), MAX_DROPPED_ITEMS_PER_CHUNK + 1);
}

#[test]
fn items_stay_out_of_a_full_chunk() {
    let mut entities: Vec<NbtTag> = (0..MAX_DROPPED_ITEMS_PER_CHUNK)
        .map(|_| dropped_entity("diamond", 64, [2.5, FLOOR, 8.5], [0.0; 3]))
        .collect();
    let world = with_entities(flat(&[]), std::mem::take(&mut entities));
    let mut server = Server::new(world);
    let stone = item("stone", 1);
    server.spawn_at(
        1,
        hotbar(std::slice::from_ref(&stone)),
        [16.5, 80.0, 8.5],
        [0.0, 90.0, 90.0],
    );
    server.press_drop(1, 0, &stone, 1);
    server.settle();
    let thrown = server
        .items()
        .into_iter()
        .find(|dropped| dropped.stack() == &stone);
    assert!(thrown.is_some_and(|thrown| thrown.chunk() == [1, 0]));
}

#[test]
fn items_fall_onto_the_real_shape_of_blocks() {
    let cases = [
        ("stone", 1.0),
        ("smooth_stone_slab", 0.5),
        ("oak_fence", 1.5),
        ("white_carpet", 0.0625),
    ];
    for (name, height) in cases {
        let mut server = physics(&[([4, 64, 4], block(name))], [4.5, 68.0, 4.5], [0.0; 3]);
        server.settle();
        let [_, y, _] = server.only_item().position();
        assert!(near(y, FLOOR + height), "{name}: {y}");
    }
}

#[test]
fn walls_stop_items_and_ice_carries_them_further() {
    let wall = [([6, 64, 4], block("stone"))];
    let mut server = physics(&wall, [4.5, FLOOR, 4.5], [1.5, 0.0, 0.0]);
    server.settle();
    assert!(near(server.only_item().position()[0], 5.875));

    let slide = |name: &str| {
        let ground: Vec<_> = (0..16).map(|x| ([x, 63, 4], block(name))).collect();
        let mut server = physics(&ground, [1.5, FLOOR, 4.5], [0.2, 0.0, 0.0]);
        server.settle();
        server.only_item().position()[0]
    };
    let [stone, slime, ice, blue_ice] = ["stone", "slime", "ice", "blue_ice"].map(slide);
    assert!(stone < slime && slime < ice && ice < blue_ice);
    assert!(stone < 2.1 && ice > 5.0, "{stone} {ice}");
}

#[test]
fn items_float_on_water() {
    let pool: Vec<_> = (0..16)
        .flat_map(|x| (0..16).map(move |z| [x, z]))
        .flat_map(|[x, z]| [64, 65].map(|y| ([x, y, z], block("water"))))
        .collect();
    let mut server = physics(&pool, [8.5, 64.2, 8.5], [0.0; 3]);
    server.settle();
    let [_, y, _] = server.only_item().position();
    assert!(near(y, 65.0 + 8.0 / 9.0), "{y}");
}

#[test]
fn items_wake_when_a_block_beside_them_changes() {
    let pillar = [([4, 64, 4], block("dirt"))];
    let mut server = physics(&pillar, [4.5, 65.0, 4.5], [0.0; 3]);
    server.settle();
    server.walk(1, [30.0, FLOOR, 0.5]);
    server.walk(1, [17.0, FLOOR, 0.5]);
    server.walk(1, [8.0, FLOOR, 4.5]);
    server.break_block(1, [8.0, FLOOR, 4.5], [4, 64, 4]);
    server.tick();
    assert!(!server.only_item().is_resting());
    server.settle();
    assert!(near(server.only_item().position()[1], FLOOR));
}

#[test]
fn items_inside_a_block_leave_it_and_buried_ones_stay() {
    let covered = [([4, 64, 4], block("stone"))];
    let mut server = physics(&covered, [4.7, FLOOR, 4.5], [0.0; 3]);
    server.settle();
    let [x, y, _] = server.only_item().position();
    assert!(x > 5.12 && near(y, FLOOR), "{x} {y}");

    let buried: Vec<_> = (0..27)
        .map(|index| [3 + index % 3, 64 + index / 3 % 3, 3 + index / 9])
        .map(|position| (position, block("stone")))
        .collect();
    let mut server = physics(&buried, [4.5, 65.4, 4.5], [0.0; 3]);
    server.settle();
    assert_eq!(server.only_item().position(), [4.5, 65.4, 4.5]);
}

#[test]
fn items_end_with_age_or_in_the_void() {
    let mut server = physics(&[], [4.5, FLOOR, 4.5], [0.0; 3]);
    let life = u64::try_from(DROPPED_ITEM_LIFE_TICKS).unwrap_or_default();
    server.ticks(life - 10);
    assert_eq!(server.items().len(), 1);
    server.sent.clear();
    server.ticks(10);
    assert_eq!(server.items(), []);
    let sent = server.take_sent(1);
    assert!(matches!(sent.as_slice(), [GamePacket::RemoveActor(_)]));

    let mut server = physics(&[([4, 63, 4], block("air"))], [4.5, FLOOR, 4.5], [0.0; 3]);
    server.ticks(90);
    assert_eq!(server.items().len(), 1);
    server.ticks(120);
    assert_eq!(server.items(), []);
}

#[test]
fn items_appear_and_disappear_with_their_chunk() {
    let mut server = physics(&[], [4.5, FLOOR, 4.5], [0.0; 3]);
    server.settle();
    server.sent.clear();
    for x in [54.0, 68.0, 80.0] {
        server.walk(1, [x, FLOOR, 0.5]);
        server.ticks(10);
    }
    let seen = |sent: &[GamePacket]| {
        let added = |packet: &&GamePacket| matches!(packet, GamePacket::AddItemActor(_));
        let removed = |packet: &&GamePacket| matches!(packet, GamePacket::RemoveActor(_));
        (
            sent.iter().filter(added).count(),
            sent.iter().filter(removed).count(),
        )
    };
    assert_eq!(seen(&server.take_sent(1)), (0, 1));
    for x in [68.0, 54.0, 40.0, 28.0] {
        server.walk(1, [x, FLOOR, 0.5]);
        server.ticks(10);
    }
    assert_eq!(seen(&server.take_sent(1)), (1, 0));
}

#[test]
fn items_are_saved_with_their_chunk_and_come_back() {
    let diamonds = item("diamond", 7);
    let mut server = Server::with_player(flat(&[]), hotbar(std::slice::from_ref(&diamonds)));
    server.press_drop(1, 0, &diamonds, 7);
    server.settle();
    let before = server.only_item();
    let saved = server.save();
    assert!(
        saved
            .iter()
            .any(|unsaved| unsaved.position == before.chunk())
    );
    assert!(server.save().is_empty());

    let mut restarted = Server::new(flat(&[]));
    restarted.disk = std::mem::take(&mut server.disk);
    restarted.spawn_at(1, InventoryItems::default(), [40.5, FLOOR, 0.5], [0.0; 3]);
    restarted.settle();
    let after = restarted.only_item();
    assert_eq!(after.stack(), before.stack());
    assert!(
        after
            .position()
            .into_iter()
            .zip(before.position())
            .all(|(a, b)| near(a, b))
    );
}

#[test]
fn chunks_nobody_uses_leave_memory_with_their_items() {
    let mut server = physics(&[], [4.5, FLOOR, 4.5], [0.0; 3]);
    server.settle();
    for x in [54.0, 68.0, 82.0, 96.0, 110.0] {
        server.walk(1, [x, FLOOR, 0.5]);
        server.tick();
    }
    for _ in 0..3 {
        server.ticks(UNLOAD_INTERVAL_TICKS);
        server.save();
    }
    assert!(!server.level.world().is_loaded([0, 0]));
    assert_eq!(server.items(), []);
    for x in [96.0, 82.0, 68.0, 54.0, 40.0, 28.0] {
        server.walk(1, [x, FLOOR, 0.5]);
        server.ticks(10);
    }
    assert_eq!(server.only_item().stack(), &item("diamond", 1));
}

#[test]
fn entities_xo_does_not_know_are_kept() {
    let mut unknown_item = dropped_entity("diamond", 1, [4.5, FLOOR, 4.5], [0.0; 3]);
    if let NbtTag::Compound(fields) = &mut unknown_item {
        let name = NbtTag::String("someone:else".to_owned());
        let stack = compound(&[("Name", name), ("Count", NbtTag::Byte(3))]);
        fields.insert("Item".to_owned(), stack);
    }
    let others = vec![
        compound(&[("identifier", NbtTag::String("minecraft:cow".to_owned()))]),
        unknown_item,
        dropped_entity("diamond", 1, [40.5, FLOOR, 4.5], [0.0; 3]),
        dropped_entity("diamond", 1, [f32::NAN, FLOOR, 4.5], [0.0; 3]),
        NbtTag::Int(3),
    ];
    let mut entities = others.clone();
    entities.push(dropped_entity("diamond", 2, [4.5, 66.0, 4.5], [0.0; 3]));
    let mut server = Server::new(with_entities(flat(&[]), entities));
    server.spawn_at(1, InventoryItems::default(), [40.5, FLOOR, 0.5], [0.0; 3]);
    server.settle();
    assert_eq!(server.only_item().stack().count, 2);
    server.save();
    let stored = server.level.world().entities([0, 0]);
    assert_eq!(stored.len(), others.len() + 1);
    let kept = stored
        .iter()
        .zip(&others)
        .filter(|(stored, other)| format!("{stored:?}") == format!("{other:?}"));
    assert_eq!(kept.count(), others.len());
}

#[test]
fn a_slow_connection_keeps_only_the_last_movement_of_an_item() {
    let moved = |runtime_id, x| {
        GamePacket::MoveActorAbsolute(MoveActorAbsolute {
            runtime_id,
            flags: 0,
            position: [x, 0.0, 0.0],
            rotation: [0.0; 3],
        })
    };
    let pushed = |runtime_id, x| {
        GamePacket::SetActorMotion(SetActorMotion {
            runtime_id,
            velocity: [x, 0.0, 0.0],
        })
    };
    let mut packets = vec![
        moved(1, 1.0),
        pushed(1, 1.0),
        moved(2, 1.0),
        moved(1, 2.0),
        pushed(1, 2.0),
    ];
    keep_last_movements(&mut packets);
    assert_eq!(packets, [moved(2, 1.0), moved(1, 2.0), pushed(1, 2.0)]);
}

#[test]
fn item_ids_never_meet_player_ids() {
    let mut entities = vec![dropped_entity("diamond", 1, [4.5, FLOOR, 4.5], [0.0; 3])];
    entities.push(dropped_entity("stone", 1, [9.5, FLOOR, 9.5], [0.0; 3]));
    let server = Server::new(with_entities(flat(&[]), entities));
    let ids: BTreeSet<u64> = server
        .level
        .dropped_items()
        .iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|id| *id > u64::from(u32::MAX)));
}

fn slots_sent(sent: &[GamePacket]) -> Vec<(u32, u16)> {
    let slots = sent.iter().filter_map(|packet| match packet {
        GamePacket::InventorySlot(update) => Some((update.slot, update.item.stack.count)),
        _ => None,
    });
    slots.collect()
}

#[test]
fn a_thrown_item_can_be_picked_up_after_its_delay() {
    let stone = item("stone", 5);
    let mut server = Server::new(flat(&[]));
    server.spawn_at(
        1,
        hotbar(std::slice::from_ref(&stone)),
        [0.5, FLOOR, 0.5],
        [90.0, 0.0, 0.0],
    );
    server.spawn_at(2, InventoryItems::default(), [5.5, FLOOR, 0.5], [0.0; 3]);
    server.press_drop(1, 0, &stone, 5);
    server.ticks(39);
    assert_eq!((server.items().len(), server.held(1, 0)), (1, 0));
    let (id, _) = server
        .level
        .dropped_items()
        .iter()
        .next()
        .unwrap_or_else(|| unreachable!());
    server.sent.clear();
    server.tick();
    assert_eq!((server.items().len(), server.held(1, 0)), (0, 5));
    let taken = GamePacket::TakeItemActor(TakeItemActor {
        item_runtime_id: id,
        taker_runtime_id: 1,
    });
    let own = server.take_sent(1);
    assert_eq!(slots_sent(&own), [(0, 5)]);
    for sent in [own, server.take_sent(2)] {
        let at = sent.iter().position(|packet| *packet == taken);
        assert!(
            at.is_some_and(|at| matches!(sent.get(at + 1), Some(GamePacket::RemoveActor(_)))),
            "{sent:?}"
        );
    }
}

#[test]
fn picked_items_join_equal_stacks_before_free_slots() {
    let mut items = hotbar(&[item("dirt", 1), item("stone", 60), item("stone", 64)]);
    items.offhand = Some(item("stone", 63));
    let ground = vec![dropped_entity("stone", 64, [1.0, FLOOR, 0.5], [0.0; 3])];
    let mut server = Server::new(with_entities(flat(&[]), ground));
    server.spawn(1, items);
    let held = [0, 1, 2, 3].map(|slot| server.held(1, slot));
    assert_eq!(held, [1, 64, 64, 59]);
    let player = server.level.player(1);
    assert!(player.is_some_and(|player| player.inventory().offhand().stack.count == 64));
    assert_eq!(server.items(), []);
}

#[test]
fn what_does_not_fit_stays_on_the_ground() {
    let mut stacks = vec![item("dirt", 64); INVENTORY_SLOTS];
    stacks[4] = item("diamond", 60);
    let ground = vec![
        dropped_entity("diamond", 10, [1.0, FLOOR, 0.5], [0.0; 3]),
        dropped_entity("stone", 10, [0.0, FLOOR, 0.5], [0.0; 3]),
    ];
    let mut server = Server::new(with_entities(flat(&[]), ground));
    server.spawn(1, hotbar(&stacks));
    assert_eq!(server.held(1, 4), 64);
    let mut counts: Vec<u16> = server
        .items()
        .iter()
        .map(|item| item.stack().count)
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, [6, 10]);
    server.settle();
    server.ticks(5);
    server.sent.clear();
    server.ticks(20);
    assert_eq!(server.take_sent(1), []);
}

#[test]
fn spectators_and_distant_players_pick_up_nothing() {
    let ground = || vec![dropped_entity("diamond", 1, [2.5, FLOOR, 0.5], [0.0; 3])];
    let mut server = Server::in_mode(with_entities(flat(&[]), ground()), GameMode::Spectator);
    server.spawn_at(1, InventoryItems::default(), [2.5, FLOOR, 0.5], [0.0; 3]);
    assert_eq!(server.items().len(), 1);

    let mut server = Server::with_player(
        with_entities(flat(&[]), ground()),
        InventoryItems::default(),
    );
    assert_eq!(server.items().len(), 1);
    server.walk(1, [1.2, FLOOR, 0.5]);
    server.tick();
    assert_eq!((server.items().len(), server.held(1, 0)), (0, 1));
}

#[test]
fn equal_stacks_at_rest_become_one() {
    let near_by = |name: &str, count, x| dropped_entity(name, count, [x, FLOOR, 4.5], [0.0; 3]);
    let ground = vec![
        near_by("diamond", 10, 4.0),
        near_by("diamond", 20, 4.5),
        near_by("diamond", 40, 4.3),
        near_by("stone", 5, 4.2),
        near_by("diamond", 1, 8.0),
    ];
    let mut server = Server::new(with_entities(flat(&[]), ground));
    server.spawn_at(1, InventoryItems::default(), [40.5, FLOOR, 0.5], [0.0; 3]);
    server.settle();
    let mut counts: Vec<u16> = server
        .items()
        .iter()
        .map(|item| item.stack().count)
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, [1, 5, 30, 40]);
}

#[test]
fn a_joined_stack_shows_its_new_size() {
    let stone = item("stone", 10);
    let mut server = Server::with_player(flat(&[]), hotbar(std::slice::from_ref(&stone)));
    server.press_drop(1, 0, &stone, 1);
    server.settle();
    server.press_drop(1, 0, &item("stone", 9), 2);
    server.sent.clear();
    server.settle();
    assert_eq!(server.only_item().stack().count, 3);
    let resized = server.take_sent(1).into_iter().any(|packet| {
        matches!(packet, GamePacket::ActorEvent(event)
            if event.event == ACTOR_EVENT_STACK_SIZE && event.data == 3)
    });
    assert!(resized);
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

fn totals(server: &Server) -> BTreeMap<i32, u64> {
    let mut totals = BTreeMap::new();
    let ground = server.items().into_iter().map(|item| item.stack().clone());
    let mut stacks: Vec<ItemStack> = ground.collect();
    for id in [1, 2] {
        if let Some(player) = server.level.player(id) {
            let inventory = player.inventory();
            stacks.extend(inventory.instances().into_iter().map(|slot| slot.stack));
            stacks.push(inventory.offhand().stack);
            stacks.extend(inventory.cursor().cloned());
        }
    }
    for stack in stacks.into_iter().filter(|stack| stack.count > 0) {
        *totals.entry(stack.network_id).or_default() += u64::from(stack.count);
    }
    totals
}

#[test]
fn nothing_is_lost_or_created_by_random_play() {
    for seed in 1..=8 {
        let mut dice = Dice(seed * 0x9e37_79b9);
        let stacks = [
            item("stone", 64),
            item("diamond", 30),
            item("ender_pearl", 16),
            item("iron_sword", 1),
        ];
        let mut items = hotbar(&vec![stacks.to_vec(); 9].concat());
        items.offhand = Some(item("stone", 20));
        let mut server = Server::new(flat(&[([3, 64, 3], block("oak_fence"))]));
        server.spawn(1, items);
        server.spawn(2, hotbar(&stacks));
        let before = totals(&server);
        for _ in 0..1_500 {
            let id = dice.roll(2) + 1;
            let index = u8::try_from(dice.roll(36)).unwrap_or_default();
            let count = u16::try_from(dice.roll(65)).unwrap_or_default();
            match dice.roll(6) {
                0 | 1 => {
                    let player = server.level.player(id);
                    let slots = player.map(|player| player.inventory().instances());
                    let slots = slots.unwrap_or_default();
                    if let Some(held) = slots.get(usize::from(index)) {
                        server.press_drop(id, u32::from(index), &held.stack.clone(), count);
                    }
                }
                2 => {
                    let player = server.level.player(id);
                    let slots = player.map(|player| player.inventory().instances());
                    let slots = slots.unwrap_or_default();
                    if let Some(held) = slots.get(usize::from(index % 9)) {
                        let source = slot(CONTAINER_HOTBAR, index % 9, held.stack_id);
                        server.drop_from(id, source, u8::try_from(count).unwrap_or(1));
                    }
                }
                3 => {
                    let place = |roll: u64| roll as f32 / 4.0 + 0.5;
                    let position = [place(dice.roll(16)), FLOOR, place(dice.roll(16))];
                    server.walk(id, position);
                }
                _ => server.ticks(2),
            }
            assert_eq!(totals(&server), before, "seed {seed}");
        }
        assert!(!server.items().is_empty());
    }
}

fn stored(slot: i8, name: &str, count: i8) -> NbtTag {
    compound(&[
        ("Slot", NbtTag::Byte(slot)),
        ("Name", NbtTag::String(format!("minecraft:{name}"))),
        ("Count", NbtTag::Byte(count)),
        ("Damage", NbtTag::Short(0)),
    ])
}

fn holding(mut world: World, position: [i32; 3], id: &str, items: Vec<NbtTag>) -> World {
    let data = compound(&[
        ("id", NbtTag::String(id.to_owned())),
        ("Items", NbtTag::List(items)),
    ]);
    assert!(world.set_block_data(position, data).is_ok());
    world
}

const STORE: [i32; 3] = [5, 64, 5];
const BESIDE: [f32; 3] = [2.0, FLOOR, 5.5];

#[test]
fn a_broken_container_throws_its_items() {
    for (name, id) in [
        ("chest", "Chest"),
        ("barrel", "Barrel"),
        ("furnace", "Furnace"),
    ] {
        let items = vec![
            stored(0, "stone", 64),
            stored(1, "diamond", 0),
            stored(2, "stone", 64),
            stored(3, "diamond", 7),
        ];
        let world = holding(flat(&[(STORE, block(name))]), STORE, id, items);
        let mut server = Server::new(world);
        server.spawn_at(1, InventoryItems::default(), BESIDE, [0.0; 3]);
        server.break_block(1, BESIDE, STORE);
        assert_eq!(
            server.level.world().block(STORE),
            Some(block("air")),
            "{name}"
        );
        let mut counts: Vec<u16> = server
            .items()
            .iter()
            .map(|item| item.stack().count)
            .collect();
        counts.sort_unstable();
        assert_eq!(counts, [7, 64, 64], "{name}");
        server.break_block(1, BESIDE, STORE);
        assert_eq!(server.items().len(), 3);
        server.settle();
        assert!(
            server
                .items()
                .iter()
                .all(|item| near(item.position()[1], FLOOR))
        );
        assert!(server.level.world().block_data(STORE).is_none());
    }
}

#[test]
fn a_container_stays_when_its_items_would_be_lost() {
    let chest = || flat(&[(STORE, block("chest"))]);
    let unknown = compound(&[
        ("Slot", NbtTag::Byte(1)),
        ("Name", NbtTag::String("someone:else".to_owned())),
        ("Count", NbtTag::Byte(3)),
    ]);
    let kept = holding(
        chest(),
        STORE,
        "Chest",
        vec![stored(0, "stone", 1), unknown],
    );
    let crowd = (1..MAX_DROPPED_ITEMS_PER_CHUNK)
        .map(|_| dropped_entity("diamond", 64, [14.5, FLOOR, 14.5], [0.0; 3]))
        .collect();
    let items = vec![stored(0, "stone", 1), stored(1, "stone", 1)];
    let crowded = holding(with_entities(chest(), crowd), STORE, "Chest", items);
    for world in [kept, crowded] {
        let mut server = Server::new(world);
        server.spawn_at(1, InventoryItems::default(), BESIDE, [0.0; 3]);
        let before = server.items().len();
        server.break_block(1, BESIDE, STORE);
        assert_eq!(server.level.world().block(STORE), Some(block("chest")));
        assert_eq!(server.items().len(), before);
    }
}

#[test]
fn a_distant_player_cannot_empty_a_container() {
    let items = vec![stored(0, "stone", 1)];
    let world = holding(flat(&[(STORE, block("chest"))]), STORE, "Chest", items);
    let mut server = Server::new(world);
    let far = [30.0, FLOOR, 5.5];
    server.spawn_at(1, InventoryItems::default(), far, [0.0; 3]);
    server.break_block(1, far, STORE);
    assert_eq!(server.items(), []);
}

#[test]
fn a_picked_item_does_not_return_with_its_chunk() {
    let mut server = physics(&[], [4.5, FLOOR, 4.5], [0.0; 3]);
    server.settle();
    server.save();
    assert!(
        server
            .disk
            .get(&[0, 0])
            .is_some_and(|column| column.entities().len() == 1)
    );
    for x in [30.0, 17.0, 5.0] {
        server.walk(1, [x, FLOOR, 4.5]);
        server.tick();
    }
    assert_eq!((server.items().len(), server.held(1, 0)), (0, 1));
    for x in [17.0, 30.0, 45.0, 60.0, 75.0, 90.0, 105.0] {
        server.walk(1, [x, FLOOR, 4.5]);
        server.tick();
    }
    server.ticks(UNLOAD_INTERVAL_TICKS);
    for x in [90.0, 75.0, 60.0, 45.0, 30.0, 17.0] {
        server.walk(1, [x, FLOOR, 4.5]);
        server.ticks(10);
    }
    assert_eq!(server.items(), []);
}

#[test]
fn items_of_a_protected_chunk_stay_out_of_reach() {
    let source = with_entities(
        flat(&[]),
        vec![dropped_entity("diamond", 1, [1.0, FLOOR, 0.5], [0.0; 3])],
    );
    let mut column = source.generate([0, 0]);
    if let Some(unsaved) = source.unsaved_columns().first() {
        column = unsaved.column.clone();
    }
    assert_eq!(column.entities().len(), 1);
    let mut server = Server::new(flat(&[]));
    server.disk.insert([0, 0], column.protect());
    server.spawn(1, hotbar(&[item("stone", 1)]));
    assert_eq!((server.items().len(), server.held(1, 1)), (0, 0));
    server.press_drop(1, 0, &item("stone", 1), 1);
    assert_eq!((server.items().len(), server.held(1, 0)), (0, 1));
}
