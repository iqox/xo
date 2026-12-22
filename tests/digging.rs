use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    InventoryItems, Level, LevelEvent, LevelSettings, LoadedPlayer, MAX_LATE_INPUTS,
    MiningConditions, PlayerId, PlayerProfile, PlayerRecord, progress_per_tick,
};
use xo_protocol::{
    BLOCK_ACTION_ABORT_BREAK, BLOCK_ACTION_CONTINUE_DESTROY, BLOCK_ACTION_PREDICT_DESTROY,
    BLOCK_ACTION_START_BREAK, BlockAction, GameMode, GamePacket, ItemStack, PLAYER_EYE_HEIGHT,
    PackResponse, PlayerAuthInput, RequestChunkRadius, ResourcePackClientResponse, SOUND_HIT,
    SetLocalPlayerAsInitialised, Skin, SpawnCatalog, WORLD_EVENT_DESTROY_BLOCK,
    WORLD_EVENT_HIT_BLOCK, WORLD_EVENT_START_CRACKS, WORLD_EVENT_STOP_CRACKS,
    WORLD_EVENT_UPDATE_CRACKS,
};
use xo_world::World;

const FLOOR: f32 = 64.0;
const TARGET: [i32; 3] = [1, 64, 0];
const MINER: PlayerId = 1;
const WITNESS: PlayerId = 2;

fn catalog() -> &'static SpawnCatalog {
    static CATALOG: LazyLock<SpawnCatalog> =
        LazyLock::new(|| xo_vanilla::load().unwrap_or_default());
    &CATALOG
}

fn block(name: &str) -> u32 {
    let name = format!("minecraft:{name}");
    let block = catalog().blocks.default_state(&name);
    assert!(block.is_some(), "{name}");
    block.unwrap_or_default()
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

fn enchanted(name: &str, enchantments: &[(i16, i16)]) -> ItemStack {
    let list = enchantments.iter().map(|(id, level)| {
        let fields = [("id", *id), ("lvl", *level)];
        NbtTag::Compound(
            fields
                .map(|(name, value)| (name.to_owned(), NbtTag::Short(value)))
                .into(),
        )
    });
    let nbt = NbtTag::Compound([("ench".to_owned(), NbtTag::List(list.collect()))].into());
    ItemStack {
        nbt: Some(Arc::new(nbt)),
        ..item(name, 1)
    }
}

fn holding(stack: ItemStack) -> InventoryItems {
    let mut items = InventoryItems::default();
    items.slots[0] = Some(stack);
    items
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

fn act(kind: i32, position: [i32; 3]) -> BlockAction {
    BlockAction {
        action: kind,
        position,
        face: 1,
    }
}

fn start(position: [i32; 3]) -> BlockAction {
    act(BLOCK_ACTION_START_BREAK, position)
}

fn predict(position: [i32; 3]) -> BlockAction {
    act(BLOCK_ACTION_PREDICT_DESTROY, position)
}

struct Server {
    level: Level,
    sent: BTreeMap<PlayerId, Vec<GamePacket>>,
    feet: [f32; 3],
}

impl Server {
    fn new(world: World, game_mode: GameMode, items: InventoryItems) -> Self {
        let settings = LevelSettings {
            game_mode,
            position: [0.5, FLOOR, 0.5],
            world_name: "xo".to_owned(),
            time: 1_000,
            daylight_cycle: false,
            max_chunk_radius: 4,
            max_players: 8,
        };
        let mut server = Self {
            level: Level::new(world, catalog().clone(), settings),
            sent: BTreeMap::new(),
            feet: [0.5, FLOOR, 0.5],
        };
        server.spawn(MINER, items);
        server.spawn(WITNESS, InventoryItems::default());
        server
    }

    fn survival(blocks: &[([i32; 3], u32)], held: ItemStack) -> Self {
        Self::new(flat(blocks), GameMode::Survival, holding(held))
    }

    fn collect(&mut self, mut out: Vec<(PlayerId, LevelEvent)>) {
        for position in self.level.take_column_requests() {
            let column = self.level.world().generate(position);
            self.level.load(position, column, &mut out);
        }
        for (id, event) in out {
            if let LevelEvent::Packets(packets) = event {
                self.sent.entry(id).or_default().extend(packets);
            }
        }
    }

    fn spawn(&mut self, id: PlayerId, items: InventoryItems) {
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
            position: self.feet,
            rotation: [0.0; 3],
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
            let response = ResourcePackClientResponse { response };
            self.handle(id, GamePacket::ResourcePackClientResponse(response));
        }
        let radius = RequestChunkRadius {
            radius: 2,
            max_radius: 2,
        };
        self.handle(id, GamePacket::RequestChunkRadius(radius));
        let initialised = SetLocalPlayerAsInitialised { runtime_id: id };
        self.handle(id, GamePacket::SetLocalPlayerAsInitialised(initialised));
        assert!(self.level.player(id).is_some());
        for _ in 0..8 {
            self.tick();
        }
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

    fn input(&mut self, block_actions: Vec<BlockAction>) {
        let [x, y, z] = self.feet;
        let input = PlayerAuthInput {
            flags: 0,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            position: [x, y + PLAYER_EYE_HEIGHT, z],
            tick: 0,
            use_item: None,
            stack_request: None,
            block_actions,
        };
        self.handle(MINER, GamePacket::PlayerAuthInput(Box::new(input)));
    }

    fn step(&mut self, block_actions: Vec<BlockAction>) {
        self.input(block_actions);
        self.tick();
    }

    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            self.step(Vec::new());
        }
    }

    fn dig(&mut self, position: [i32; 3], ticks: usize) {
        self.step(vec![start(position)]);
        self.steps(ticks.saturating_sub(2));
        self.step(vec![predict(position)]);
    }

    fn is_broken(&self, position: [i32; 3]) -> bool {
        self.level.world().block(position) == Some(block("air"))
    }

    fn updates(&self, id: PlayerId, position: [i32; 3]) -> Vec<u32> {
        let sent = self.sent.get(&id).into_iter().flatten();
        sent.filter_map(|packet| match packet {
            GamePacket::UpdateBlock(update) if update.position == position => Some(update.block),
            _ => None,
        })
        .collect()
    }

    fn events(&self, id: PlayerId) -> Vec<(i32, i32)> {
        let sent = self.sent.get(&id).into_iter().flatten();
        sent.filter_map(|packet| match packet {
            GamePacket::WorldEvent(event) => Some((event.event, event.data)),
            _ => None,
        })
        .collect()
    }
}

#[test]
fn progress_follows_the_tool_and_the_conditions() {
    let progress = |name: &str, held: &str, conditions| {
        let mining = catalog().mining.block(&format!("minecraft:{name}"));
        let tool = catalog().mining.tool(item(held, 1).network_id);
        mining.map_or(0.0, |mining| progress_per_tick(mining, tool, conditions))
    };
    let still = MiningConditions::default();
    let efficient = MiningConditions {
        efficiency: 5,
        ..still
    };
    let airborne = MiningConditions {
        is_airborne: true,
        ..still
    };
    let drowned = MiningConditions {
        is_airborne: true,
        is_submerged: true,
        ..still
    };
    for (name, held, conditions, ticks) in [
        ("stone", "stick", still, 150.0),
        ("stone", "wooden_pickaxe", still, 22.5),
        ("stone", "diamond_pickaxe", still, 5.625),
        ("dirt", "stick", still, 15.0),
        ("oak_log", "iron_axe", still, 10.0),
        ("obsidian", "diamond_pickaxe", still, 131.25),
        ("obsidian", "iron_pickaxe", still, 3_500.0),
        ("iron_ore", "wooden_pickaxe", still, 300.0),
        ("obsidian", "diamond_pickaxe", efficient, 1_050.0 / 34.0),
        ("dirt", "diamond_pickaxe", efficient, 15.0),
        ("dirt", "stick", airborne, 75.0),
        ("dirt", "stick", drowned, 375.0),
        ("poppy", "stick", still, 1.0),
        ("dirt", "diamond_shovel", efficient, 1.0),
    ] {
        let found = 1.0 / progress(name, held, conditions);
        assert!(
            (found / ticks - 1.0).abs() < 1e-3,
            "{name} with {held}: {found}"
        );
    }
}

#[test]
fn a_block_breaks_when_its_time_has_passed() {
    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.dig(TARGET, 15);
    assert!(server.is_broken(TARGET));
    assert_eq!(server.updates(MINER, TARGET), [block("air")]);
    assert_eq!(server.updates(WITNESS, TARGET), [block("air")]);
    assert!(
        server
            .events(MINER)
            .iter()
            .any(|(event, _)| *event == WORLD_EVENT_DESTROY_BLOCK)
    );
}

#[test]
fn an_early_block_waits_for_its_time_and_a_hasty_one_returns() {
    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.dig(TARGET, 10);
    assert!(!server.is_broken(TARGET));
    assert!(server.updates(MINER, TARGET).is_empty());
    server.steps(4);
    assert!(!server.is_broken(TARGET));
    server.steps(1);
    assert!(server.is_broken(TARGET));

    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.dig(TARGET, 5);
    assert_eq!(server.updates(MINER, TARGET), [block("dirt")]);
    server.steps(40);
    assert!(!server.is_broken(TARGET));
}

#[test]
fn a_prediction_without_digging_breaks_nothing() {
    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.step(vec![predict(TARGET)]);
    assert!(!server.is_broken(TARGET));
    assert_eq!(server.updates(MINER, TARGET), [block("dirt")]);
}

#[test]
fn only_one_block_is_dug_at_a_time() {
    let other = [0, 64, 1];
    let dirt = block("dirt");
    let mut server = Server::survival(&[(TARGET, dirt), (other, dirt)], ItemStack::empty());
    server.step(vec![start(TARGET), start(other)]);
    server.steps(13);
    server.step(vec![predict(TARGET), predict(other)]);
    assert!(!server.is_broken(TARGET));
    assert!(server.is_broken(other));

    let mut server = Server::survival(&[(TARGET, dirt), (other, dirt)], ItemStack::empty());
    server.dig(TARGET, 10);
    server.step(vec![start(other)]);
    server.steps(4);
    assert!(server.is_broken(TARGET));
    server.steps(12);
    server.step(vec![predict(other)]);
    assert!(!server.is_broken(other));
    server.steps(2);
    assert!(server.is_broken(other));
}

#[test]
fn a_block_let_go_starts_again() {
    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.step(vec![start(TARGET)]);
    server.steps(12);
    server.step(vec![act(BLOCK_ACTION_ABORT_BREAK, [0; 3])]);
    server.dig(TARGET, 5);
    assert!(!server.is_broken(TARGET));
}

#[test]
fn a_client_with_a_faster_clock_gains_no_time() {
    let mut server = Server::survival(&[(TARGET, block("stone"))], ItemStack::empty());
    server.input(vec![start(TARGET)]);
    for _ in 0..149 {
        server.input(Vec::new());
    }
    server.input(vec![predict(TARGET)]);
    assert!(!server.is_broken(TARGET));
    assert_eq!(server.updates(MINER, TARGET), [block("stone")]);

    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    for _ in 0..MAX_LATE_INPUTS {
        server.tick();
    }
    server.input(vec![start(TARGET)]);
    for _ in 0..13 {
        server.input(Vec::new());
    }
    server.input(vec![predict(TARGET)]);
    assert!(server.is_broken(TARGET));
}

#[test]
fn soft_blocks_break_at_once_but_not_all_of_them() {
    let row: Vec<_> = (-3..=3).map(|x| [x, 64, 2]).collect();
    let mut blocks: Vec<_> = row.iter().map(|flower| (*flower, block("poppy"))).collect();
    blocks.extend(row.iter().map(|[x, y, z]| ([*x, y - 1, *z], block("dirt"))));
    let mut server = Server::survival(&blocks, ItemStack::empty());
    server.step(row.iter().copied().map(predict).collect());
    let broken = row.iter().filter(|flower| server.is_broken(**flower));
    assert_eq!(broken.count(), 2);
    server.step(vec![start(row[6]), predict(row[6])]);
    assert!(server.is_broken(row[6]));
}

#[test]
fn what_cannot_be_mined_stays() {
    for (name, game_mode, held) in [
        ("bedrock", GameMode::Survival, "diamond_pickaxe"),
        ("poppy", GameMode::Adventure, "stick"),
        ("dirt", GameMode::Creative, "diamond_sword"),
        ("dirt", GameMode::Creative, "trident"),
    ] {
        let below = [TARGET[0], TARGET[1] - 1, TARGET[2]];
        let world = flat(&[(below, block("dirt")), (TARGET, block(name))]);
        let mut server = Server::new(world, game_mode, holding(item(held, 1)));
        server.dig(TARGET, 60);
        assert!(!server.is_broken(TARGET), "{name}");
        let restored = server.updates(MINER, TARGET);
        assert_eq!(restored.last(), Some(&block(name)), "{name}");
    }
    let mut server = Server::new(
        flat(&[(TARGET, block("bedrock"))]),
        GameMode::Creative,
        holding(item("diamond_pickaxe", 1)),
    );
    server.step(vec![start(TARGET)]);
    assert!(server.is_broken(TARGET));
}

#[test]
fn a_block_out_of_reach_is_let_go() {
    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.step(vec![start(TARGET)]);
    server.steps(10);
    server.feet = [-7.5, FLOOR, 0.5];
    server.steps(1);
    server.feet = [0.5, FLOOR, 0.5];
    server.steps(5);
    server.step(vec![predict(TARGET)]);
    assert!(!server.is_broken(TARGET));
}

#[test]
fn mining_is_slower_in_the_air_and_under_water() {
    let speed = |blocks: &[([i32; 3], u32)], feet: [f32; 3], items: InventoryItems| {
        let mut blocks = blocks.to_vec();
        blocks.push((TARGET, block("dirt")));
        let mut server = Server::new(flat(&blocks), GameMode::Survival, items);
        server.feet = feet;
        server.steps(1);
        server.step(vec![act(BLOCK_ACTION_CONTINUE_DESTROY, TARGET)]);
        server.events(MINER)
    };
    let cracks = |ticks: i32| vec![(WORLD_EVENT_START_CRACKS, 65_535 / ticks)];
    let water: Vec<_> = (64..=66).map(|y| ([0, y, 0], block("water"))).collect();
    let ground = [0.5, FLOOR, 0.5];
    let mut diver = InventoryItems::default();
    diver.armour[0] = Some(enchanted("turtle_helmet", &[(8, 1)]));
    let none = InventoryItems::default;
    assert_eq!(speed(&[], ground, none()), cracks(15));
    assert_eq!(speed(&[], [0.5, FLOOR + 0.5, 0.5], none()), cracks(75));
    assert_eq!(speed(&water, ground, none()), cracks(75));
    assert_eq!(speed(&water, ground, diver), cracks(15));
}

#[test]
fn an_enchanted_tool_is_faster() {
    let mut server = Server::survival(
        &[(TARGET, block("obsidian"))],
        enchanted("diamond_pickaxe", &[(15, 5)]),
    );
    server.dig(TARGET, 31);
    assert!(server.is_broken(TARGET));
}

#[test]
fn others_see_the_cracks_the_hits_and_the_end() {
    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.step(vec![start(TARGET)]);
    server.steps(5);
    server.feet = [0.5, FLOOR + 1.0, 0.5];
    server.steps(1);
    server.step(vec![act(BLOCK_ACTION_ABORT_BREAK, TARGET)]);
    let dirt = block("dirt").cast_signed();
    let cracks = [
        (WORLD_EVENT_START_CRACKS, 65_535 / 15),
        (WORLD_EVENT_UPDATE_CRACKS, 65_535 / 75),
        (WORLD_EVENT_STOP_CRACKS, 0),
    ];
    assert_eq!(server.events(MINER), cracks);
    let hits = |events: Vec<(i32, i32)>| {
        let is_hit = |event: &(i32, i32)| *event == (WORLD_EVENT_HIT_BLOCK[1], dirt);
        let (hits, others): (Vec<_>, Vec<_>) = events.into_iter().partition(is_hit);
        (hits.len(), others)
    };
    let (seen, others) = hits(server.events(WITNESS));
    assert_eq!(others, cracks);
    assert_eq!(seen, 1);
    let sounds = server.sent.get(&WITNESS).into_iter().flatten();
    let sounds = sounds.filter(|packet| {
        matches!(packet, GamePacket::WorldSound(sound) if sound.sound == SOUND_HIT && sound.data == dirt)
    });
    assert_eq!(sounds.count(), 1);
}

#[test]
fn cracks_disappear_when_the_miner_leaves() {
    let mut server = Server::survival(&[(TARGET, block("dirt"))], ItemStack::empty());
    server.step(vec![start(TARGET)]);
    server.level.leave(MINER, &mut Vec::new());
    server.tick();
    assert_eq!(
        server.events(WITNESS).last(),
        Some(&(WORLD_EVENT_STOP_CRACKS, 0))
    );
}
