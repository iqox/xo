use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use xo_nbt::NbtTag;
use xo_player::{
    Harvest, InventoryItems, Level, LevelEvent, LevelSettings, LoadedPlayer,
    MAX_DROPPED_ITEMS_PER_CHUNK, MAX_LATE_INPUTS, MiningConditions, PlayerId, PlayerProfile,
    PlayerRecord, drops_of, progress_per_tick,
};
use xo_protocol::{
    BLOCK_ACTION_ABORT_BREAK, BLOCK_ACTION_CONTINUE_DESTROY, BLOCK_ACTION_PREDICT_DESTROY,
    BLOCK_ACTION_START_BREAK, BlockAction, GameMode, GamePacket, HeldItem, InventoryTransaction,
    ItemStack, PLAYER_EYE_HEIGHT, PackResponse, PlayerAuthInput, RequestChunkRadius,
    ResourcePackClientResponse, SOUND_HIT, SOUND_TOOL_BREAK, SetLocalPlayerAsInitialised, Skin,
    SpawnCatalog, StackAction, StackRequest, ToolKind, USE_ITEM_CLICK_BLOCK, UseItem,
    WORLD_EVENT_DESTROY_BLOCK, WORLD_EVENT_HIT_BLOCK, WORLD_EVENT_START_CRACKS,
    WORLD_EVENT_STOP_CRACKS, WORLD_EVENT_UPDATE_CRACKS,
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

fn block_with(name: &str, changes: &[(&str, NbtTag)]) -> u32 {
    let name = format!("minecraft:{name}");
    let blocks = &catalog().blocks;
    let state = blocks
        .default_state(&name)
        .and_then(|hash| blocks.state(hash));
    let mut states = state.map(|state| state.states.clone()).unwrap_or_default();
    for (key, value) in changes {
        assert!(states.insert((*key).to_owned(), value.clone()).is_some());
    }
    let block = blocks.hash(&name, &states);
    assert!(block.is_some(), "{name} {changes:?}");
    block.unwrap_or_default()
}

fn drops(block: u32, harvest: Harvest, roll: f64) -> Vec<(i32, u16)> {
    let state = catalog().blocks.state(block);
    let stacks = state.map(|state| drops_of(&catalog().mining, state, harvest, &mut || roll));
    let stacks = stacks.into_iter().flatten();
    stacks
        .map(|stack| (stack.network_id, stack.count))
        .collect()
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
        self.send_input(block_actions, None);
    }

    fn send_input(&mut self, block_actions: Vec<BlockAction>, stack_request: Option<StackRequest>) {
        let [x, y, z] = self.feet;
        let input = PlayerAuthInput {
            flags: 0,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            position: [x, y + PLAYER_EYE_HEIGHT, z],
            tick: 0,
            use_item: None,
            stack_request,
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

    fn dropped(&self) -> Vec<(i32, u16)> {
        let mut items: Vec<_> = self
            .level
            .dropped_items()
            .iter()
            .map(|(_, item)| (item.stack().network_id, item.stack().count))
            .collect();
        items.sort_unstable();
        items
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
    let haste = |haste| MiningConditions { haste, ..still };
    let tired = MiningConditions {
        mining_fatigue: 1,
        ..still
    };
    for (name, held, conditions, ticks) in [
        ("stone", "stick", still, 150.0),
        ("stone", "stick", haste(2), 150.0 / 1.4),
        ("stone", "stick", tired, 150.0 / 0.3),
        ("grass_block", "stick", still, 18.0),
        ("grass_block", "stick", haste(1), 15.0),
        ("grass_block", "stick", haste(3), 11.25),
        ("grass_block", "stick", haste(5), 9.0),
        ("grass_block", "stick", tired, 60.0),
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
    for viewer in [MINER, WITNESS] {
        let sounds = server.sent.get(&viewer).into_iter().flatten();
        let sounds = sounds.filter(|packet| {
            matches!(packet, GamePacket::WorldSound(sound) if sound.sound == SOUND_HIT && sound.data == dirt)
        });
        assert_eq!(sounds.count(), 1);
    }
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

fn id(name: &str) -> i32 {
    item(name, 1).network_id
}

#[test]
fn drops_depend_on_the_tool_the_state_and_the_luck() {
    let hand = Harvest::default();
    let silk = Harvest {
        has_silk_touch: true,
        ..hand
    };
    let fortune = Harvest { fortune: 3, ..hand };
    let shears = Harvest {
        tool: Some(ToolKind::Shears),
        ..hand
    };
    let grown = block_with("wheat", &[("growth", NbtTag::Int(7))]);
    let high_snow = block_with("snow_layer", &[("height", NbtTag::Int(7))]);
    let mushroom = block_with("shelf_mushroom", &[("growth", NbtTag::Int(1))]);
    let faces = [("multi_face_direction_bits", NbtTag::Int(0b10_0110))];
    let resin = block_with("resin_clump", &faces);
    let (low, high) = (0.0, 0.999);
    for (block, harvest, roll, expected) in [
        (block("stone"), hand, low, vec![(id("cobblestone"), 1)]),
        (block("stone"), silk, low, vec![(id("stone"), 1)]),
        (block("glass"), hand, low, vec![]),
        (block("glass"), silk, low, vec![(id("glass"), 1)]),
        (block("diamond_ore"), hand, high, vec![(id("diamond"), 1)]),
        (block("diamond_ore"), fortune, low, vec![(id("diamond"), 1)]),
        (
            block("diamond_ore"),
            fortune,
            high,
            vec![(id("diamond"), 4)],
        ),
        (block("copper_ore"), hand, high, vec![(id("raw_copper"), 5)]),
        (
            block("redstone_ore"),
            fortune,
            high,
            vec![(id("redstone"), 8)],
        ),
        (
            block("glowstone"),
            fortune,
            high,
            vec![(id("glowstone_dust"), 4)],
        ),
        (block("gravel"), hand, 0.05, vec![(id("flint"), 1)]),
        (block("gravel"), hand, 0.5, vec![(id("gravel"), 1)]),
        (block("gravel"), fortune, high, vec![(id("flint"), 1)]),
        (block("oak_leaves"), hand, high, vec![]),
        (
            block("oak_leaves"),
            shears,
            high,
            vec![(id("oak_leaves"), 1)],
        ),
        (block("wheat"), hand, low, vec![(id("wheat_seeds"), 1)]),
        (
            grown,
            hand,
            low,
            vec![(id("wheat"), 1), (id("wheat_seeds"), 3)],
        ),
        (grown, hand, high, vec![(id("wheat"), 1)]),
        (block("snow_layer"), hand, low, vec![(id("snowball"), 1)]),
        (high_snow, hand, low, vec![(id("snowball"), 4)]),
        (
            block("oak_double_slab"),
            hand,
            low,
            vec![(id("oak_slab"), 2)],
        ),
        (block("wall_sign"), hand, low, vec![(id("oak_sign"), 1)]),
        (block("mob_spawner"), silk, low, vec![]),
        (resin, hand, low, vec![(id("resin_clump"), 3)]),
        (mushroom, hand, low, vec![(id("shelf_mushroom"), 2)]),
    ] {
        let name = catalog().blocks.state(block).map(|state| &state.name);
        assert_eq!(
            drops(block, harvest, roll),
            expected,
            "{name:?} {harvest:?} {roll}"
        );
    }
}

#[test]
fn a_mined_block_leaves_its_item_only_for_the_right_tool() {
    for (held, expected) in [
        (item("wooden_pickaxe", 1), vec![(id("cobblestone"), 1)]),
        (
            enchanted("stone_pickaxe", &[(16, 1)]),
            vec![(id("stone"), 1)],
        ),
        (item("wooden_shovel", 1), vec![]),
    ] {
        let mut server = Server::survival(&[(TARGET, block("stone"))], held);
        server.dig(TARGET, 150);
        assert!(server.is_broken(TARGET));
        assert_eq!(server.dropped(), expected);
    }
    let world = flat(&[(TARGET, block("dirt"))]);
    let mut server = Server::new(world, GameMode::Creative, InventoryItems::default());
    server.step(vec![start(TARGET)]);
    assert!(server.is_broken(TARGET));
    assert_eq!(server.dropped(), []);
}

#[test]
fn blocks_without_support_drop_and_halves_drop_once() {
    let above = [TARGET[0], TARGET[1] + 1, TARGET[2]];
    let top = [TARGET[0], TARGET[1] + 2, TARGET[2]];
    let upper = [("upper_block_bit", NbtTag::Byte(1))];
    let door = [
        (above, block("wooden_door")),
        (top, block_with("wooden_door", &upper)),
    ];
    let flower = [(above, block("poppy"))];
    let dirt = (id("dirt"), 1);
    for game_mode in [GameMode::Survival, GameMode::Creative] {
        for (target, blocks, mut expected) in [
            (TARGET, &flower[..], vec![dirt, (id("poppy"), 1)]),
            (TARGET, &door[..], vec![dirt, (id("wooden_door"), 1)]),
            (above, &door[..], vec![(id("wooden_door"), 1)]),
            (top, &door[..], vec![(id("wooden_door"), 1)]),
        ] {
            let mut blocks = blocks.to_vec();
            blocks.push((TARGET, block("dirt")));
            let mut server = Server::new(flat(&blocks), game_mode, InventoryItems::default());
            server.dig(target, 100);
            if game_mode == GameMode::Creative {
                expected.remove(0);
            }
            expected.sort_unstable();
            assert_eq!(server.dropped(), expected, "{target:?} {game_mode:?}");
            assert!(server.is_broken(top) && server.is_broken(above));
        }
    }
}

#[test]
fn a_bed_is_broken_whole_and_keeps_its_colour() {
    let head = [TARGET[0], TARGET[1], TARGET[2] + 1];
    let blocks = [
        (TARGET, block("bed")),
        (
            head,
            block_with("bed", &[("head_piece_bit", NbtTag::Byte(1))]),
        ),
    ];
    for half in [TARGET, head] {
        let mut world = flat(&blocks);
        for part in [TARGET, head] {
            let data = [("color".to_owned(), NbtTag::Byte(14))].into();
            assert!(world.set_block_data(part, NbtTag::Compound(data)).is_ok());
        }
        let mut server = Server::new(world, GameMode::Survival, InventoryItems::default());
        server.dig(half, 6);
        assert!(server.is_broken(TARGET) && server.is_broken(head));
        assert_eq!(server.dropped(), [(id("bed"), 1)]);
        let items = server.level.dropped_items().iter();
        assert_eq!(items.map(|(_, item)| item.stack().metadata).max(), Some(14));
    }
}

#[test]
fn a_crowded_chunk_gives_the_item_to_the_miner_or_keeps_the_block() {
    let item_entity = |index: usize| {
        let vector = |value: [f32; 3]| NbtTag::List(value.map(NbtTag::Float).to_vec());
        let stack = [
            ("Name", NbtTag::String("minecraft:diamond_sword".to_owned())),
            ("Count", NbtTag::Byte(1)),
            ("Damage", NbtTag::Short(0)),
        ];
        let owned = |(name, value): (&str, NbtTag)| (name.to_owned(), value);
        let depth = f32::from(u8::try_from(index % 8).unwrap_or(0));
        Arc::new(NbtTag::Compound(
            [
                ("identifier", NbtTag::String("minecraft:item".to_owned())),
                ("Pos", vector([12.5, FLOOR, 4.5 + depth])),
                ("Item", NbtTag::Compound(stack.map(owned).into())),
            ]
            .map(owned)
            .into(),
        ))
    };
    let full: [Option<ItemStack>; 36] = std::array::from_fn(|_| Some(item("diamond_sword", 1)));
    for (slots, is_broken) in [(InventoryItems::default().slots, true), (full, false)] {
        let mut world = flat(&[(TARGET, block("dirt"))]);
        let entities = (0..MAX_DROPPED_ITEMS_PER_CHUNK).map(item_entity).collect();
        assert!(world.set_entities([0, 0], entities).is_ok());
        let items = InventoryItems {
            slots,
            ..InventoryItems::default()
        };
        let mut server = Server::new(world, GameMode::Survival, items);
        server.dig(TARGET, 16);
        assert_eq!(server.is_broken(TARGET), is_broken);
        assert_eq!(server.dropped().len(), MAX_DROPPED_ITEMS_PER_CHUNK);
        let player = server.level.player(MINER);
        let first = player.and_then(|player| player.inventory().slot(0).cloned());
        let held = if is_broken { "dirt" } else { "diamond_sword" };
        assert_eq!(first.map(|stack| stack.network_id), Some(id(held)));
    }
}

fn worn(mut stack: ItemStack, damage: i32) -> ItemStack {
    let mut fields = match stack.nbt.as_deref() {
        Some(NbtTag::Compound(fields)) => fields.clone(),
        _ => BTreeMap::new(),
    };
    fields.insert("Damage".to_owned(), NbtTag::Int(damage));
    stack.nbt = Some(Arc::new(NbtTag::Compound(fields)));
    stack
}

impl Server {
    fn held(&self) -> Option<ItemStack> {
        let player = self.level.player(MINER);
        player.and_then(|player| player.inventory().held().cloned())
    }

    fn damage(&self) -> Option<i32> {
        let held = self.held()?;
        let damage = held
            .nbt
            .as_deref()
            .and_then(|nbt| nbt.get("Damage")?.as_i32());
        Some(damage.unwrap_or(0))
    }

    fn take_slots(&mut self) -> Vec<(u32, u16)> {
        let sent = self.sent.remove(&MINER).unwrap_or_default();
        let slots = sent.into_iter().filter_map(|packet| match packet {
            GamePacket::InventorySlot(slot) => Some((slot.slot, slot.item.stack.count)),
            _ => None,
        });
        slots.collect()
    }

    fn mine_predicting(&mut self, position: [i32; 3], damage: i32) {
        let player = self.level.player(MINER);
        let stack_id = player.map_or(0, |player| player.inventory().held_instance().stack_id);
        let request = StackRequest {
            id: -1,
            actions: vec![StackAction::MineBlock {
                hotbar_slot: 0,
                predicted_durability: damage,
                stack_id,
            }],
        };
        self.send_input(vec![start(position), predict(position)], Some(request));
        self.tick();
    }

    fn place(&mut self, clicked: [i32; 3], held: &ItemStack, prediction: u8) {
        let [x, y, z] = self.feet;
        let use_item = UseItem {
            action: USE_ITEM_CLICK_BLOCK,
            trigger: 1,
            position: clicked,
            face: 1,
            hotbar_slot: 0,
            hand: 0,
            held: HeldItem {
                network_id: held.network_id,
                count: held.count,
                metadata: held.metadata,
                block_runtime_id: held.block_runtime_id,
                stack_id: 0,
            },
            player_position: [x, y + PLAYER_EYE_HEIGHT, z],
            clicked_position: [0.5, 1.0, 0.5],
            block_runtime_id: self.level.world().block(clicked).unwrap_or(0),
            prediction,
        };
        let packet = InventoryTransaction::UseItem(use_item);
        self.handle(MINER, GamePacket::InventoryTransaction(packet));
        self.tick();
    }
}

#[test]
fn tools_wear_by_kind_and_hardness() {
    for (held, name, ticks, damage) in [
        (item("iron_pickaxe", 1), "stone", 9, 1),
        (item("iron_sword", 1), "dirt", 16, 2),
        (item("iron_shovel", 1), "stone", 151, 1),
        (item("iron_pickaxe", 1), "poppy", 2, 0),
        (item("stick", 1), "dirt", 16, 0),
    ] {
        let below = [TARGET[0], TARGET[1] - 1, TARGET[2]];
        let blocks = [(below, block("dirt")), (TARGET, block(name))];
        let mut server = Server::survival(&blocks, held);
        server.dig(TARGET, ticks);
        assert!(server.is_broken(TARGET), "{name}");
        assert_eq!(server.damage(), Some(damage), "{name}");
    }
    let world = flat(&[(TARGET, block("stone"))]);
    let held = holding(item("iron_pickaxe", 1));
    let mut server = Server::new(world, GameMode::Creative, held);
    server.step(vec![start(TARGET)]);
    assert_eq!(server.damage(), Some(0));
}

#[test]
fn a_tool_breaks_with_its_last_use() {
    let pickaxe = item("wooden_pickaxe", 1);
    for (damage, survives) in [(57, true), (58, false)] {
        let held = worn(pickaxe.clone(), damage);
        let mut server = Server::survival(&[(TARGET, block("stone"))], held);
        server.dig(TARGET, 23);
        assert!(server.is_broken(TARGET));
        assert_eq!(server.dropped(), [(id("cobblestone"), 1)]);
        assert_eq!(server.damage(), survives.then_some(58));
        for player in [MINER, WITNESS] {
            let sent = server.sent.get(&player).into_iter().flatten();
            let sounds = sent.filter(|packet| {
                matches!(packet, GamePacket::WorldSound(sound) if sound.sound == SOUND_TOOL_BREAK)
            });
            assert_eq!(sounds.count(), usize::from(!survives));
        }
    }
}

#[test]
fn unbreaking_spares_the_tool() {
    let row: Vec<_> = (0..5)
        .flat_map(|x| (1..5).map(move |z| [x, 64, z]))
        .collect();
    let blocks: Vec<_> = row.iter().map(|spot| (*spot, block("dirt"))).collect();
    let held = enchanted("diamond_shovel", &[(15, 5), (17, 3)]);
    let mut server = Server::survival(&blocks, held);
    let mut damage = 0;
    for spot in &row {
        server.step(vec![start(*spot)]);
        assert!(server.is_broken(*spot));
        let is_spared = server.damage().unwrap_or(0) == damage;
        damage = server.damage().unwrap_or(0);
        let is_told = server.take_slots().iter().any(|(slot, _)| *slot == 0);
        assert_ne!(is_told, is_spared);
    }
    assert!((1..=12).contains(&damage), "{damage}");
}

#[test]
fn the_client_hears_about_wear_only_when_it_guessed_wrong() {
    let shovel = || enchanted("diamond_shovel", &[(15, 5)]);
    let mut server = Server::survival(&[(TARGET, block("dirt"))], shovel());
    server.mine_predicting(TARGET, 1);
    assert_eq!(server.damage(), Some(1));
    assert_eq!(server.take_slots(), []);

    let mut server = Server::survival(&[(TARGET, block("dirt"))], shovel());
    server.mine_predicting(TARGET, 0);
    assert_eq!(server.take_slots(), [(0, 1)]);

    let mut server = Server::survival(&[(TARGET, block("bedrock"))], shovel());
    server.mine_predicting(TARGET, 1);
    assert_eq!(server.damage(), Some(0));
    assert_eq!(server.take_slots(), [(0, 1)]);
}

#[test]
fn placing_spends_one_block_and_only_when_it_is_placed() {
    let ground = [1, 63, 1];
    let mut server = Server::survival(&[], item("oak_planks", 2));
    server.place(ground, &item("oak_planks", 2), 1);
    assert_eq!(server.held().map(|held| held.count), Some(1));
    assert_eq!(server.take_slots(), []);
    server.place([0, 63, 0], &item("oak_planks", 1), 1);
    assert_eq!(server.held().map(|held| held.count), Some(1));
    assert_eq!(server.take_slots(), [(0, 1)]);
    server.place([0, 63, 0], &item("oak_planks", 1), 0);
    assert_eq!(server.take_slots(), []);
    server.place([1, 64, 1], &item("oak_planks", 1), 0);
    assert_eq!(server.held(), None);
    assert_eq!(server.take_slots(), [(0, 0)]);
    server.place([1, 65, 1], &item("oak_planks", 1), 1);
    assert!(server.is_broken([1, 66, 1]));
    assert!(!server.is_broken([1, 65, 1]));

    let held = holding(item("oak_planks", 2));
    let mut server = Server::new(flat(&[]), GameMode::Creative, held);
    server.place(ground, &item("oak_planks", 2), 1);
    assert!(!server.is_broken([1, 64, 1]));
    assert_eq!(server.held().map(|held| held.count), Some(2));
}

#[test]
fn a_block_with_two_parts_costs_one_item() {
    let mut server = Server::survival(&[], item("wooden_door", 3));
    server.place([1, 63, 1], &item("wooden_door", 3), 1);
    assert!(!server.is_broken([1, 64, 1]) && !server.is_broken([1, 65, 1]));
    assert_eq!(server.held().map(|held| held.count), Some(2));
}
