use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    DROPPED_ITEM_LIFE_TICKS, DroppedItem, INVENTORY_SLOTS, InventoryItems, Level, LevelEvent,
    LevelSettings, LoadedPlayer, MAX_DROPPED_ITEMS_PER_CHUNK, PlayerId, PlayerProfile,
    PlayerRecord, UNLOAD_INTERVAL_TICKS, keep_last_movements,
};
use xo_protocol::{
    CONTAINER_CURSOR, CONTAINER_HOTBAR, ContainerClose, GameMode, GamePacket, HeldItem,
    InventoryTransaction, ItemDrop, ItemStack, MoveActorAbsolute, PackResponse, PlayerAuthInput,
    RequestChunkRadius, ResourcePackClientResponse, SetActorMotion, SetLocalPlayerAsInitialised,
    Skin, SlotRef, SpawnCatalog, StackAction, StackOutcome, StackRequest,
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

    fn walk(&mut self, id: PlayerId, [x, y, z]: [f32; 3]) {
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
                block_actions: Vec::new(),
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
    let broken = xo_protocol::BlockAction {
        action: xo_protocol::BLOCK_ACTION_PREDICT_DESTROY,
        position: [4, 64, 4],
        face: 1,
    };
    server.handle(
        1,
        GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
            flags: 0,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            position: [8.0, FLOOR + 1.62, 4.5],
            tick: 0,
            use_item: None,
            stack_request: None,
            block_actions: vec![broken],
        })),
    );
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
