use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    CONTAINER_SLOTS, Containers, Control, DroppedItems, Level, LevelEvent, LevelSettings,
    LoadedPlayer, Module, PlaySession, PlaySettings, PlayerId, PlayerProfile,
};
use xo_protocol::{
    BLOCK_EVENT_LID, BlockEvent, CONTAINER_BARREL, CONTAINER_CREATED_OUTPUT, CONTAINER_CURSOR,
    CONTAINER_HOTBAR, CONTAINER_LEVEL_ENTITY, CONTAINER_SHULKER_BOX, CONTAINER_TYPE_CHEST,
    CollisionBox, ContainerClose, Disconnect, GameMode, GamePacket, HeldItem, INPUT_START_SNEAKING,
    INPUT_STOP_SNEAKING, InventoryTransaction, ItemInstance, MobEquipment, PackResponse,
    PlayerAuthInput, RequestChunkRadius, ResourcePackClientResponse, SOUND_BARREL_OPEN,
    SOUND_CHEST_CLOSE, SOUND_CHEST_OPEN, SetLocalPlayerAsInitialised, Skin, SlotRef, SpawnCatalog,
    StackAction, StackOutcome, StackRequest, USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_BLOCK, UseItem,
};
use xo_world::World;

const CHEST: [i32; 3] = [3, 64, 3];
const CREATED_SLOT: u8 = 50;

fn catalog() -> &'static SpawnCatalog {
    static CATALOG: LazyLock<SpawnCatalog> =
        LazyLock::new(|| xo_vanilla::load().unwrap_or_default());
    &CATALOG
}

fn block(name: &str) -> u32 {
    let name = format!("minecraft:{name}");
    catalog().blocks.default_state(&name).unwrap_or_default()
}

fn item(name: &str) -> i32 {
    let name = format!("minecraft:{name}");
    let mut items = catalog().items.iter();
    items
        .find(|entry| entry.name == name)
        .map_or(0, |entry| i32::from(entry.runtime_id))
}

fn compound(fields: &[(&str, NbtTag)]) -> NbtTag {
    let fields = fields.iter().cloned();
    NbtTag::Compound(
        fields
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn stored(slot: i8, name: &str, count: i8, damage: i16) -> NbtTag {
    compound(&[
        ("Slot", NbtTag::Byte(slot)),
        ("Name", NbtTag::String(format!("minecraft:{name}"))),
        ("Count", NbtTag::Byte(count)),
        ("Damage", NbtTag::Short(damage)),
    ])
}

fn container_data(id: &str, items: Vec<NbtTag>) -> NbtTag {
    compound(&[
        ("id", NbtTag::String(id.to_owned())),
        ("Items", NbtTag::List(items)),
    ])
}

struct Server {
    level: Level,
    sent: BTreeMap<PlayerId, Vec<GamePacket>>,
    request_id: i32,
}

impl Server {
    fn new(blocks: &[([i32; 3], u32)], data: &[([i32; 3], NbtTag)], players: PlayerId) -> Self {
        let mut layers = vec![block("air"); 127];
        layers.push(block("stone"));
        let mut world = World::flat(block("air"), &layers);
        world.load([0, 0], world.generate([0, 0]));
        for (position, block) in blocks {
            assert!(world.set(*position, *block).is_ok());
        }
        for (position, data) in data {
            assert!(world.set_block_data(*position, data.clone()).is_ok());
        }
        let settings = LevelSettings {
            game_mode: GameMode::Creative,
            position: [0.5, 64.0, 0.5],
            world_name: "xo".to_owned(),
            time: 1_000,
            daylight_cycle: true,
            max_chunk_radius: 4,
            max_players: 8,
        };
        let mut server = Self {
            level: Level::new(world, catalog().clone(), settings),
            sent: BTreeMap::new(),
            request_id: 1,
        };
        for id in 1..=players {
            server.spawn(id);
        }
        server.sent.clear();
        server
    }

    fn collect(&mut self, mut out: Vec<(PlayerId, LevelEvent)>) {
        loop {
            for (id, _) in self.level.take_player_requests() {
                self.level.load_player(id, LoadedPlayer::New, &mut out);
            }
            let requests = self.level.take_column_requests();
            if requests.is_empty() {
                break;
            }
            for position in requests {
                let column = self.level.world().generate(position);
                self.level.load(position, column, &mut out);
            }
        }
        for (id, event) in out {
            if let LevelEvent::Packets(packets) = event {
                self.sent.entry(id).or_default().extend(packets);
            }
        }
    }

    fn spawn(&mut self, id: PlayerId) {
        let mut uuid = [0; 16];
        uuid[..8].copy_from_slice(&id.to_le_bytes());
        let profile = PlayerProfile {
            name: format!("player{id}"),
            uuid,
            xuid: String::new(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        };
        let mut out = Vec::new();
        self.level.join(id, profile, &mut out);
        self.collect(out);
        let pack = |response| {
            GamePacket::ResourcePackClientResponse(ResourcePackClientResponse { response })
        };
        for packet in [
            pack(PackResponse::HaveAllPacks),
            pack(PackResponse::Completed),
            GamePacket::RequestChunkRadius(RequestChunkRadius {
                radius: 4,
                max_radius: 4,
            }),
            GamePacket::SetLocalPlayerAsInitialised(SetLocalPlayerAsInitialised { runtime_id: id }),
        ] {
            self.handle(id, packet);
        }
        for _ in 0..40 {
            self.tick();
        }
        assert!(self.level.player(id).is_some());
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

    fn take(&mut self, id: PlayerId) -> Vec<GamePacket> {
        self.sent.remove(&id).unwrap_or_default()
    }

    fn use_item(&mut self, id: PlayerId, action: i32, position: [i32; 3], face: i32) {
        let held = self
            .level
            .player(id)
            .map(|player| player.inventory().held_instance())
            .unwrap_or_else(ItemInstance::empty);
        let use_item = UseItem {
            action,
            trigger: 1,
            position,
            face: u8::try_from(face).unwrap_or_default(),
            hotbar_slot: 0,
            hand: 0,
            held: HeldItem {
                network_id: held.stack.network_id,
                count: held.stack.count,
                metadata: held.stack.metadata,
                block_runtime_id: held.stack.block_runtime_id,
                stack_id: held.stack_id,
            },
            player_position: [0.5, 65.62, 0.5],
            clicked_position: [0.5, 1.0, 0.5],
            block_runtime_id: 0,
            prediction: 1,
        };
        self.handle(
            id,
            GamePacket::InventoryTransaction(InventoryTransaction::UseItem(use_item)),
        );
    }

    fn click(&mut self, id: PlayerId, position: [i32; 3]) {
        self.use_item(id, USE_ITEM_CLICK_BLOCK, position, 1);
        self.tick();
        self.tick();
        self.tick();
    }

    fn break_block(&mut self, id: PlayerId, position: [i32; 3]) {
        self.use_item(id, USE_ITEM_BREAK_BLOCK, position, 1);
    }

    fn walk(&mut self, id: PlayerId, x: f32, flags: u128) {
        self.handle(
            id,
            GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
                flags,
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                position: [x, 65.62, 0.5],
                tick: 1,
                use_item: None,
                stack_request: None,
                block_actions: Vec::new(),
            })),
        );
    }

    fn request(&mut self, id: PlayerId, actions: Vec<StackAction>) -> StackOutcome {
        self.request_id -= 2;
        let request = StackRequest {
            id: self.request_id,
            actions,
        };
        let before = self.sent.get(&id).map_or(0, Vec::len);
        self.handle(id, GamePacket::ItemStackRequest(vec![request]));
        let sent = self.sent.get(&id).into_iter().flatten().skip(before);
        sent.filter_map(|packet| match packet {
            GamePacket::ItemStackResponse(responses) => responses.first(),
            _ => None,
        })
        .map(|response| response.outcome.clone())
        .next()
        .unwrap_or(StackOutcome::Rejected)
    }

    fn hold(&mut self, id: PlayerId, name: &str) {
        let network_id = item(name);
        let mut items = catalog().creative.items.iter();
        let creative_id = items
            .find(|entry| entry.item.network_id == network_id)
            .map_or(0, |entry| entry.network_id);
        let expected = self
            .level
            .player(id)
            .map_or(0, |player| player.inventory().instances()[0].stack_id);
        let mut actions = Vec::new();
        if expected != 0 {
            actions.push(StackAction::Destroy {
                count: self
                    .level
                    .player(id)
                    .and_then(|player| player.inventory().slot(0))
                    .and_then(|stack| u8::try_from(stack.count).ok())
                    .unwrap_or_default(),
                source: slot(CONTAINER_HOTBAR, 0, expected),
            });
        }
        actions.push(StackAction::CraftCreative {
            creative_id,
            crafts: 1,
        });
        actions.push(StackAction::Take {
            count: 1,
            source: slot(CONTAINER_CREATED_OUTPUT, CREATED_SLOT, 0),
            destination: slot(CONTAINER_HOTBAR, 0, 0),
        });
        assert!(matches!(
            self.request(id, actions),
            StackOutcome::Accepted(_)
        ));
        self.handle(
            id,
            GamePacket::MobEquipment(MobEquipment {
                runtime_id: id,
                inventory_slot: 0,
                hotbar_slot: 0,
                window: 0,
                item: HeldItem {
                    network_id,
                    count: 1,
                    metadata: 0,
                    block_runtime_id: 0,
                    stack_id: 0,
                },
            }),
        );
    }

    fn block(&self, position: [i32; 3]) -> u32 {
        self.level.world().block(position).unwrap_or_default()
    }

    fn items(&self, position: [i32; 3]) -> Vec<NbtTag> {
        let data = self.level.world().block_data(position);
        data.and_then(|data| data.get("Items")?.as_list())
            .unwrap_or_default()
            .to_vec()
    }
}

fn slot(container: u8, slot: u8, stack_id: i32) -> SlotRef {
    SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id,
    }
}

fn take(count: u8, source: SlotRef, destination: SlotRef) -> Vec<StackAction> {
    vec![StackAction::Take {
        count,
        source,
        destination,
    }]
}

fn close(window: u8) -> GamePacket {
    GamePacket::ContainerClose(ContainerClose {
        window,
        container_type: CONTAINER_TYPE_CHEST,
        server_side: false,
    })
}

fn windows(packets: &[GamePacket]) -> Vec<(u8, Vec<ItemInstance>)> {
    let mut opened = Vec::new();
    for packet in packets {
        match packet {
            GamePacket::ContainerOpen(open) => opened.push((open.window, Vec::new())),
            GamePacket::InventoryContent(content) => {
                let mut windows = opened.iter_mut();
                if let Some((_, items)) =
                    windows.find(|(window, _)| u32::from(*window) == content.window)
                {
                    items.clone_from(&content.items);
                }
            }
            _ => {}
        }
    }
    opened
}

fn lids(packets: &[GamePacket]) -> Vec<([i32; 3], i32)> {
    let lids = packets.iter().filter_map(|packet| match packet {
        GamePacket::BlockEvent(BlockEvent {
            position,
            event: BLOCK_EVENT_LID,
            data,
        }) => Some((*position, *data)),
        _ => None,
    });
    lids.collect()
}

fn sounds(packets: &[GamePacket]) -> Vec<&'static str> {
    let sounds = packets.iter().filter_map(|packet| match packet {
        GamePacket::WorldSound(sound) => Some(sound.sound),
        _ => None,
    });
    sounds.collect()
}

fn closed(packets: &[GamePacket]) -> Vec<(u8, bool)> {
    let closed = packets.iter().filter_map(|packet| match packet {
        GamePacket::ContainerClose(close) => Some((close.window, close.server_side)),
        _ => None,
    });
    closed.collect()
}

#[test]
fn a_chest_of_an_older_world_opens_and_keeps_what_it_does_not_know() {
    let unknown = stored(4, "removed_item", 3, 0);
    let adventure = NbtTag::Compound(
        stored(5, "stone", 1, 0)
            .as_compound()
            .into_iter()
            .flatten()
            .map(|(name, value)| (name.clone(), value.clone()))
            .chain([("CanPlaceOn".to_owned(), NbtTag::List(Vec::new()))])
            .collect(),
    );
    let items = vec![
        stored(0, "wool", 10, 14),
        unknown.clone(),
        adventure.clone(),
        stored(9, "diamond", 127, 0),
        stored(26, "", 0, 0),
    ];
    let data = container_data("Chest", items);
    let mut server = Server::new(&[(CHEST, block("chest"))], &[(CHEST, data)], 2);
    server.click(1, CHEST);
    let opener = server.take(1);
    let other = server.take(2);
    let [(window, items)] = &windows(&opener)[..] else {
        unreachable!("one window opens");
    };
    assert_eq!((*window, items.len()), (1, CONTAINER_SLOTS));
    assert_eq!(items[0].stack.network_id, item("red_wool"));
    assert_eq!((items[0].stack.count, items[0].stack.metadata), (10, 0));
    let wool = block("red_wool").cast_signed();
    assert_eq!(items[0].stack.block_runtime_id, wool);
    assert!(items[1..].iter().all(|item| *item == ItemInstance::empty()));
    for packets in [&opener, &other] {
        assert_eq!(lids(packets), [(CHEST, 1)]);
        assert_eq!(sounds(packets), [SOUND_CHEST_OPEN]);
    }
    assert!(windows(&other).is_empty());

    let wool = slot(CONTAINER_LEVEL_ENTITY, 0, items[0].stack_id);
    let blocked = slot(CONTAINER_LEVEL_ENTITY, 4, 0);
    assert_eq!(
        server.request(1, take(1, wool, blocked)),
        StackOutcome::Rejected
    );
    let cursor = slot(CONTAINER_CURSOR, 0, 0);
    let accepted = server.request(1, take(10, wool, cursor));
    assert!(matches!(accepted, StackOutcome::Accepted(_)));
    let left = server.items(CHEST);
    assert_eq!(left.len(), 4);
    assert!(left.contains(&unknown) && left.contains(&adventure));
    server.break_block(1, CHEST);
    assert_eq!(server.block(CHEST), block("chest"));
    assert_eq!(server.items(CHEST), left);
}

#[test]
fn viewers_of_a_container_see_each_change() {
    let data = container_data("Barrel", vec![stored(2, "diamond", 5, 0)]);
    let mut server = Server::new(&[(CHEST, block("barrel"))], &[(CHEST, data)], 2);
    server.click(1, CHEST);
    server.click(2, CHEST);
    let state = catalog().blocks.state(server.block(CHEST));
    let open = state.and_then(|state| state.states.get("open_bit"));
    assert_eq!(open, Some(&NbtTag::Byte(1)));
    assert_eq!(sounds(&server.take(1)), [SOUND_BARREL_OPEN]);
    let items = windows(&server.take(2))
        .pop()
        .map(|(_, items)| items)
        .unwrap_or_default();
    let diamonds = slot(CONTAINER_BARREL, 2, items[2].stack_id);
    let cursor = slot(CONTAINER_CURSOR, 0, 0);
    let first = server.request(1, take(3, diamonds, cursor));
    assert!(matches!(first, StackOutcome::Accepted(_)));
    let second = server.request(2, take(5, diamonds, cursor));
    assert_eq!(second, StackOutcome::Rejected);
    server.tick();
    let own = server.take(1);
    assert!(
        !own.iter()
            .any(|packet| matches!(packet, GamePacket::InventorySlot(_)))
    );
    let shown: Vec<_> = server
        .take(2)
        .into_iter()
        .filter_map(|packet| match packet {
            GamePacket::InventorySlot(update) => {
                Some((update.window, update.slot, update.item.stack.count))
            }
            _ => None,
        })
        .collect();
    assert_eq!(shown, [(1, 2, 2)]);
    let count = server.items(CHEST);
    let count = count.first().and_then(|stored| stored.get("Count"));
    assert_eq!(count, Some(&NbtTag::Byte(2)));
}

#[test]
fn containers_close_when_they_should() {
    let mut server = Server::new(&[(CHEST, block("chest"))], &[], 2);
    server.click(1, CHEST);
    server.click(2, CHEST);
    server.sent.clear();
    server.handle(1, close(7));
    assert!(lids(&server.take(1)).is_empty());
    server.handle(1, close(1));
    server.tick();
    assert!(lids(&server.take(2)).is_empty());
    server.walk(2, 14.0, 0);
    server.tick();
    server.walk(2, 28.0, 0);
    server.tick();
    let far = server.take(2);
    assert_eq!(closed(&far), [(1, true)]);
    assert_eq!(lids(&server.take(1)), [(CHEST, 0)]);

    server.click(1, CHEST);
    let opened = server.take(1);
    assert_eq!(windows(&opened).first().map(|(window, _)| *window), Some(2));
    server.break_block(1, CHEST);
    server.tick();
    assert_eq!(server.block(CHEST), block("air"));
    assert_eq!(server.level.world().block_data(CHEST), None);
    assert_eq!(closed(&server.take(1)), [(2, true)]);

    let mut server = Server::new(&[(CHEST, block("barrel"))], &[], 2);
    server.click(1, CHEST);
    server.sent.clear();
    let mut out = Vec::new();
    server.level.leave(1, &mut out);
    server.tick();
    assert_eq!(server.block(CHEST), block("barrel"));
    server.click(2, CHEST);
    assert_ne!(server.block(CHEST), block("barrel"));
    server
        .level
        .close(&Disconnect::new(0, "bye"), &mut Vec::new());
    assert_eq!(server.block(CHEST), block("barrel"));
}

#[test]
fn a_block_above_keeps_a_chest_shut_but_not_a_barrel() {
    let above = [CHEST[0], CHEST[1] + 1, CHEST[2]];
    for (container, above_name, opens) in [
        ("chest", "stone", false),
        ("trapped_chest", "stone", false),
        ("waxed_copper_chest", "stone", false),
        ("chest", "glass", true),
        ("chest", "oak_slab", true),
        ("chest", "chest", true),
        ("barrel", "stone", true),
    ] {
        let blocks = [(CHEST, block(container)), (above, block(above_name))];
        let mut server = Server::new(&blocks, &[], 1);
        server.click(1, CHEST);
        let is_open = !windows(&server.take(1)).is_empty();
        assert_eq!(is_open, opens, "{container} under {above_name}");
    }
}

#[test]
fn placed_containers_have_data_and_sneaking_places_beside_them() {
    let mut server = Server::new(&[], &[], 1);
    server.hold(1, "chest");
    server.use_item(1, USE_ITEM_CLICK_BLOCK, [3, 63, 3], 1);
    let sent = server.take(1);
    let data = sent.iter().find_map(|packet| match packet {
        GamePacket::BlockActorData(data) if data.position == CHEST => Some(&data.data),
        _ => None,
    });
    let id = data.and_then(|data| data.get("id")?.as_str());
    assert_eq!(id, Some("Chest"));
    assert_eq!(data.and_then(|data| data.get("Items")), None);
    server.tick();
    server.tick();
    server.walk(1, 0.5, 1 << INPUT_START_SNEAKING);
    server.sent.clear();
    server.click(1, CHEST);
    assert!(windows(&server.take(1)).is_empty());
    let above = [CHEST[0], CHEST[1] + 1, CHEST[2]];
    assert!(server.level.world().block_data(above).is_some());
    server.walk(1, 0.5, 1 << INPUT_STOP_SNEAKING);
    server.click(1, CHEST);
    assert_eq!(windows(&server.take(1)).len(), 1);
    server.handle(1, close(1));
    assert_eq!(sounds(&server.take(1)), [SOUND_CHEST_CLOSE]);
}

#[derive(Default)]
struct View {
    chest: Vec<(u8, i32)>,
    hotbar: [(u8, i32); 9],
    cursor: (u8, i32),
}

impl View {
    fn read(&mut self, packets: &[GamePacket]) {
        let shown = |item: &ItemInstance| {
            (
                u8::try_from(item.stack.count).unwrap_or_default(),
                item.stack_id,
            )
        };
        for packet in packets {
            match packet {
                GamePacket::InventoryContent(content) => match content.window {
                    0 => {
                        for (slot, item) in self.hotbar.iter_mut().zip(&content.items) {
                            *slot = shown(item);
                        }
                    }
                    1 => self.chest = content.items.iter().map(shown).collect(),
                    124 => self.cursor = shown(&content.items[0]),
                    _ => {}
                },
                GamePacket::InventorySlot(update) => {
                    let slot = usize::try_from(update.slot).unwrap_or_default();
                    self.chest[slot] = shown(&update.item);
                }
                GamePacket::ItemStackResponse(responses) => {
                    for response in responses {
                        let StackOutcome::Accepted(containers) = &response.outcome else {
                            continue;
                        };
                        for container in containers {
                            for info in &container.slots {
                                *self.slot(container.container, info.slot) =
                                    (info.count, info.stack_id);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn slot(&mut self, container: u8, slot: u8) -> &mut (u8, i32) {
        match container {
            CONTAINER_HOTBAR => &mut self.hotbar[usize::from(slot)],
            CONTAINER_CURSOR => &mut self.cursor,
            _ => &mut self.chest[usize::from(slot)],
        }
    }
}

#[test]
fn two_players_never_duplicate_or_lose_an_item() {
    let items = (0..6).map(|slot| stored(slot, "diamond", 40, 0));
    let data = container_data("Chest", items.collect());
    let mut server = Server::new(&[(CHEST, block("chest"))], &[(CHEST, data)], 2);
    let mut views = [View::default(), View::default()];
    for id in [1, 2] {
        server.click(id, CHEST);
    }
    let mut seed = 7_u32;
    let mut random = |limit: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        u8::try_from((seed >> 16) % limit).unwrap_or_default()
    };
    let mut accepted = 0;
    for step in 0..6_000 {
        for (id, view) in (1..).zip(&mut views) {
            let sent = server.take(id);
            view.read(&sent);
        }
        let player = usize::from(random(2));
        let mut pick = || match random(5) {
            0 => (CONTAINER_HOTBAR, random(3)),
            1 => (CONTAINER_CURSOR, 0),
            _ => (CONTAINER_LEVEL_ENTITY, random(8)),
        };
        let [source, destination] = [pick(), pick()].map(|(container, index)| {
            let (count, stack_id) = *views[player].slot(container, index);
            (count, slot(container, index, stack_id))
        });
        let action = if random(4) == 0 {
            StackAction::Swap {
                source: source.1,
                destination: destination.1,
            }
        } else {
            StackAction::Take {
                count: random(u32::from(source.0) + 1),
                source: source.1,
                destination: destination.1,
            }
        };
        let id = if player == 0 { 1 } else { 2 };
        accepted += usize::from(server.request(id, vec![action]) != StackOutcome::Rejected);
        if step % 3 == 0 {
            server.tick();
        }
        let in_chest: i32 = server
            .items(CHEST)
            .iter()
            .filter_map(|stored| stored.get("Count")?.as_i8())
            .map(i32::from)
            .sum();
        let carried: i32 = [1, 2]
            .into_iter()
            .filter_map(|id| server.level.player(id))
            .map(|player| {
                let inventory = player.inventory();
                let slots = (0..36).filter_map(|index| inventory.slot(index));
                slots
                    .chain(inventory.cursor())
                    .map(|stack| i32::from(stack.count))
                    .sum::<i32>()
            })
            .sum();
        assert_eq!(in_chest + carried, 240, "step {step}");
    }
    assert!(accepted > 1_000, "{accepted}");
    server.tick();
    for (id, view) in (1..).zip(&mut views) {
        let sent = server.take(id);
        view.read(&sent);
    }
    assert_eq!(views[0].chest, views[1].chest);
    let mut expected = vec![0; CONTAINER_SLOTS];
    for stored in server.items(CHEST) {
        let slot = stored.get("Slot").and_then(NbtTag::as_i8);
        let count = stored.get("Count").and_then(NbtTag::as_i8);
        if let (Some(slot), Some(count)) = (slot, count) {
            expected[usize::try_from(slot).unwrap_or_default()] = count.unsigned_abs();
        }
    }
    let counts: Vec<u8> = views[0].chest.iter().map(|(count, _)| *count).collect();
    assert_eq!(counts, expected);
}

fn chest_facing(name: &str, direction: &str) -> u32 {
    let states = BTreeMap::from([(
        "minecraft:cardinal_direction".to_owned(),
        NbtTag::String(direction.to_owned()),
    )]);
    let name = format!("minecraft:{name}");
    catalog().blocks.hash(&name, &states).unwrap_or_default()
}

fn half(partner: [i32; 3], leads: bool, items: Vec<NbtTag>) -> NbtTag {
    let NbtTag::Compound(mut fields) = container_data("Chest", items) else {
        unreachable!("the data is a compound");
    };
    fields.extend([
        ("pairx".to_owned(), NbtTag::Int(partner[0])),
        ("pairz".to_owned(), NbtTag::Int(partner[2])),
        ("pairlead".to_owned(), NbtTag::Byte(i8::from(leads))),
    ]);
    NbtTag::Compound(fields)
}

fn pair(server: &Server, position: [i32; 3]) -> Option<(i32, i32, i8)> {
    let data = server.level.world().block_data(position)?;
    Some((
        data.get("pairx")?.as_i32()?,
        data.get("pairz")?.as_i32()?,
        data.get("pairlead")?.as_i8()?,
    ))
}

#[test]
fn an_imported_double_chest_is_one_window_in_the_stored_order() {
    let lead = [4, 64, 3];
    let chest = chest_facing("chest", "north");
    let data = [
        (CHEST, half(lead, false, vec![stored(1, "diamond", 5, 0)])),
        (lead, half(CHEST, true, vec![stored(0, "stone", 7, 0)])),
    ];
    let mut server = Server::new(&[(CHEST, chest), (lead, chest)], &data, 2);
    server.click(1, CHEST);
    server.click(2, lead);
    let sent = server.take(1);
    assert_eq!(lids(&sent), [(lead, 1), (CHEST, 1)]);
    let [(_, items)] = &windows(&sent)[..] else {
        unreachable!("one window opens");
    };
    assert_eq!(items.len(), 2 * CONTAINER_SLOTS);
    assert_eq!((items[0].stack.count, items[28].stack.count), (7, 5));
    let [(_, seen)] = &windows(&server.take(2))[..] else {
        unreachable!("one window opens");
    };
    assert_eq!(seen, items);
    let moved = server.request(
        1,
        take(
            7,
            slot(CONTAINER_LEVEL_ENTITY, 0, items[0].stack_id),
            slot(CONTAINER_LEVEL_ENTITY, 53, 0),
        ),
    );
    assert!(matches!(moved, StackOutcome::Accepted(_)));
    assert!(server.items(lead).is_empty());
    let slots: Vec<_> = server
        .items(CHEST)
        .iter()
        .filter_map(|stored| stored.get("Slot")?.as_i8())
        .collect();
    assert_eq!(slots, [1, 26]);

    server.sent.clear();
    server.break_block(2, lead);
    server.tick();
    assert_eq!(server.block(lead), block("air"));
    assert_eq!(pair(&server, CHEST), None);
    assert_eq!(server.items(CHEST).len(), 2);
    for id in [1, 2] {
        let sent = server.take(id);
        assert_eq!(closed(&sent), [(1, true)]);
        assert_eq!(lids(&sent), [(CHEST, 0)]);
        let told = sent.iter().any(|packet| {
            matches!(packet, GamePacket::BlockActorData(data)
                if data.position == CHEST && data.data.get("pairx").is_none())
        });
        assert!(told);
    }
}

#[test]
fn halves_that_do_not_match_stay_single() {
    let beside = [4, 64, 3];
    let far = [9, 64, 3];
    let north = chest_facing("chest", "north");
    let trapped = chest_facing("trapped_chest", "north");
    for (other, blocks, data) in [
        (beside, north, None),
        (beside, north, Some(half(far, true, Vec::new()))),
        (beside, trapped, Some(half(CHEST, true, Vec::new()))),
        (far, north, Some(half(CHEST, true, Vec::new()))),
    ] {
        let mut stored = vec![(CHEST, half(other, true, Vec::new()))];
        stored.extend(data.map(|data| (other, data)));
        let mut server = Server::new(&[(CHEST, north), (other, blocks)], &stored, 1);
        server.click(1, CHEST);
        let opened = windows(&server.take(1));
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].1.len(), CONTAINER_SLOTS);
    }
}

#[test]
fn a_chest_with_a_half_out_of_view_stays_shut() {
    let edge = [15, 64, 3];
    let beyond = [16, 64, 3];
    let chest = chest_facing("chest", "north");
    let mut world = World::flat(block("air"), &[]);
    world.load([0, 0], world.generate([0, 0]));
    assert!(world.set(edge, chest).is_ok());
    let data = half(beyond, true, Vec::new());
    assert!(world.set_block_data(edge, data).is_ok());
    let settings = PlaySettings {
        runtime_id: 1,
        game_mode: GameMode::Creative,
        position: [12.5, 64.0, 3.5],
        chunk_radius: 4,
        max_chunk_radius: 4,
    };
    let mut session = PlaySession::new(settings, catalog());
    let mut containers = Containers::new(catalog().clone());
    let mut dropped = DroppedItems::new(catalog().clone());
    let empty = ItemInstance::empty().stack;
    let click = GamePacket::InventoryTransaction(InventoryTransaction::UseItem(UseItem {
        action: USE_ITEM_CLICK_BLOCK,
        trigger: 1,
        position: edge,
        face: 1,
        hotbar_slot: 0,
        hand: 0,
        held: HeldItem {
            network_id: empty.network_id,
            count: 0,
            metadata: 0,
            block_runtime_id: 0,
            stack_id: 0,
        },
        player_position: [12.5, 65.62, 3.5],
        clicked_position: [0.5, 1.0, 0.5],
        block_runtime_id: 0,
        prediction: 1,
    }));
    let mut nobody = |_: [i32; 3], _: &[CollisionBox]| false;
    let mut out = Vec::new();
    session.handle(
        &mut world,
        &mut containers,
        &mut dropped,
        &mut nobody,
        click,
        &mut out,
    );
    assert!(windows(&out).is_empty());
    assert_eq!(session.open_container(), None);
}

#[test]
fn placed_chests_join_once_and_close_the_open_half() {
    for (name, first_leads) in [("chest", 1), ("trapped_chest", 0)] {
        let mut server = Server::new(&[], &[], 2);
        let place = |server: &mut Server, x: i32| {
            server.hold(1, name);
            server.use_item(1, USE_ITEM_CLICK_BLOCK, [x, 63, 3], 1);
            server.tick();
        };
        place(&mut server, 4);
        server.click(2, [4, 64, 3]);
        server.sent.clear();
        place(&mut server, 3);
        assert_eq!(pair(&server, [4, 64, 3]), Some((3, 3, first_leads)));
        assert_eq!(pair(&server, [3, 64, 3]), Some((4, 3, 1 - first_leads)));
        assert_eq!(closed(&server.take(2)), [(1, true)]);
        place(&mut server, 2);
        assert_eq!(pair(&server, [2, 64, 3]), None);
        place(&mut server, 1);
        assert!(pair(&server, [1, 64, 3]).is_some());
        server.click(2, [3, 64, 3]);
        let opened = windows(&server.take(2));
        assert_eq!(
            opened.first().map(|(_, items)| items.len()),
            Some(2 * CONTAINER_SLOTS)
        );
    }
}

#[test]
fn a_shulker_box_never_goes_inside_another() {
    let mut server = Server::new(&[(CHEST, block("undyed_shulker_box"))], &[], 1);
    for (name, is_accepted) in [("white_shulker_box", false), ("stone", true)] {
        server.hold(1, name);
        server.click(1, CHEST);
        let held = server.level.player(1).map(|player| player.inventory());
        let stack_id = held.map_or(0, |inventory| inventory.instances()[0].stack_id);
        let source = slot(CONTAINER_HOTBAR, 0, stack_id);
        let inside = slot(CONTAINER_SHULKER_BOX, 0, 0);
        let outcome = server.request(1, take(1, source, inside));
        assert_eq!(outcome != StackOutcome::Rejected, is_accepted, "{name}");
        assert_eq!(server.items(CHEST).len(), usize::from(is_accepted));
    }
}

struct Restock;

impl Module for Restock {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let apple = level.item("apple", 1);
        assert!(!level.set_chest_item(CHEST, 0, apple.clone()));
        assert!(!level.set_chest_item(CHEST, 0, None));
        assert!(level.set_chest_item(CHEST, 1, apple));
        assert_eq!(level.sign_text(OLD_SIGN).as_deref(), Some("Hello"));
    }
}

const OLD_SIGN: [i32; 3] = [8, 64, 8];

#[test]
fn a_module_keeps_unknown_items_and_reads_old_signs() {
    let unknown = container_data("Chest", vec![stored(0, "thing_of_tomorrow", 1, 0)]);
    let sign = compound(&[
        ("id", NbtTag::String("Sign".to_owned())),
        ("Text", NbtTag::String("Hello".to_owned())),
    ]);
    let mut server = Server::new(
        &[(CHEST, block("chest")), (OLD_SIGN, block("standing_sign"))],
        &[(CHEST, unknown), (OLD_SIGN, sign)],
        1,
    );
    assert!(server.level.install(Restock).is_ok());
    server.level.start(&mut Vec::new());
    assert_eq!(server.items(CHEST).len(), 2);
}
