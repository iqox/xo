use std::sync::LazyLock;

use bytes::BytesMut;
use xo_nbt::NbtTag;
use xo_player::{
    Containers, DroppedItems, InventoryItems, MAX_SIGN_CHARACTERS, PlaySession, PlaySettings,
    PlayerRecord,
};
use xo_protocol::{
    BlockActorData, CollisionBox, GameMode, GamePacket, HeldItem, INPUT_START_SNEAKING,
    InventoryTransaction, ItemStack, MAX_BLOCK_ACTOR_DATA_BYTES, OpenSign, PlayerAuthInput,
    SpawnCatalog, USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_BLOCK, UseItem,
};
use xo_world::World;

const FLOOR: [i32; 3] = [3, 63, 3];
const SIGN: [i32; 3] = [3, 64, 3];

fn catalog() -> &'static SpawnCatalog {
    static CATALOG: LazyLock<SpawnCatalog> =
        LazyLock::new(|| xo_vanilla::load().unwrap_or_default());
    &CATALOG
}

fn block(name: &str) -> u32 {
    let name = format!("minecraft:{name}");
    catalog().blocks.default_state(&name).unwrap_or_default()
}

fn stack(name: &str) -> ItemStack {
    let name = format!("minecraft:{name}");
    let mut items = catalog().items.iter();
    let network_id = items
        .find(|entry| entry.name == name)
        .map_or(0, |entry| i32::from(entry.runtime_id));
    let mut created = catalog().creative.items.iter().map(|entry| &entry.item);
    created
        .find(|item| item.network_id == network_id)
        .cloned()
        .unwrap_or(ItemStack {
            network_id: 0,
            count: 0,
            metadata: 0,
            block_runtime_id: 0,
            nbt: None,
        })
}

struct Player {
    session: PlaySession,
    containers: Containers,
    dropped: DroppedItems,
    world: World,
    held: Option<ItemStack>,
    out: Vec<GamePacket>,
}

impl Player {
    fn new(game_mode: GameMode, held: &str, yaw: f32) -> Self {
        let mut layers = vec![block("air"); 127];
        layers.push(block("stone"));
        let mut world = World::flat(block("air"), &layers);
        world.load([0, 0], world.generate([0, 0]));
        let held = (!held.is_empty()).then(|| stack(held));
        let mut items = InventoryItems::default();
        items.slots[0].clone_from(&held);
        let settings = PlaySettings {
            runtime_id: 1,
            game_mode,
            position: [0.5, 64.0, 0.5],
            chunk_radius: 4,
            max_chunk_radius: 4,
        };
        let record = PlayerRecord {
            position: [3.5, 64.0, 0.5],
            rotation: [0.0, yaw, yaw],
            items,
            set_aside: Vec::new(),
            ..PlayerRecord::default()
        };
        Self {
            session: PlaySession::with_record(settings, catalog(), record),
            containers: Containers::new(catalog().clone()),
            dropped: DroppedItems::new(catalog().clone()),
            world,
            held,
            out: Vec::new(),
        }
    }

    fn handle(&mut self, packet: GamePacket) {
        self.out.clear();
        let mut nobody = |_: [i32; 3], _: &[CollisionBox]| false;
        self.session.handle(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            &mut nobody,
            packet,
            &mut self.out,
        );
        for _ in 0..3 {
            self.session.tick(&self.world, &mut Vec::new());
        }
    }

    fn act(&mut self, action: i32, position: [i32; 3], face: u8) {
        let held = self.held.clone();
        self.handle(GamePacket::InventoryTransaction(
            InventoryTransaction::UseItem(UseItem {
                action,
                trigger: 1,
                position,
                face,
                hotbar_slot: 0,
                hand: 0,
                held: HeldItem {
                    network_id: held.as_ref().map_or(0, |held| held.network_id),
                    count: 1,
                    metadata: 0,
                    block_runtime_id: held.map_or(0, |held| held.block_runtime_id),
                    stack_id: 1,
                },
                player_position: [3.5, 65.62, 0.5],
                clicked_position: [0.5, 1.0, 0.5],
                block_runtime_id: 0,
                prediction: 1,
            }),
        ));
    }

    fn click(&mut self, position: [i32; 3], face: u8) {
        self.act(USE_ITEM_CLICK_BLOCK, position, face);
    }

    fn walk(&mut self, position: [f32; 3], yaw: f32, flags: u128) {
        self.handle(GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
            flags,
            pitch: 0.0,
            yaw,
            head_yaw: yaw,
            position: [position[0], position[1] + 1.62, position[2]],
            tick: 1,
            use_item: None,
            stack_request: None,
            block_actions: Vec::new(),
        })));
    }

    fn opened(&self) -> Option<OpenSign> {
        self.out.iter().find_map(|packet| match packet {
            GamePacket::OpenSign(sign) => Some(*sign),
            _ => None,
        })
    }

    fn write(&mut self, position: [i32; 3], front: &str, back: &str) {
        let side = |text: &str| {
            NbtTag::Compound([("Text".to_owned(), NbtTag::String(text.to_owned()))].into())
        };
        let data = NbtTag::Compound(
            [
                ("id".to_owned(), NbtTag::String("Chest".to_owned())),
                ("FrontText".to_owned(), side(front)),
                ("BackText".to_owned(), side(back)),
                ("IsWaxed".to_owned(), NbtTag::Byte(1)),
            ]
            .into(),
        );
        self.handle(GamePacket::BlockActorData(BlockActorData {
            position,
            data,
        }));
    }

    fn text(&self, side: &str) -> Option<&str> {
        let data = self.world.block_data(SIGN)?;
        data.get(side)?.get("Text")?.as_str()
    }

    fn state(&self, position: [i32; 3]) -> (String, Vec<(String, i32)>) {
        let block = self.world.block(position).unwrap_or_default();
        let Some(state) = catalog().blocks.state(block) else {
            return (String::new(), Vec::new());
        };
        let states = state.states.iter().filter_map(|(name, value)| {
            let value = match value {
                NbtTag::Byte(value) => i32::from(*value),
                NbtTag::Int(value) => *value,
                _ => return None,
            };
            (value != 0).then(|| (name.clone(), value))
        });
        (state.name.replace("minecraft:", ""), states.collect())
    }
}

fn states(states: &[(&str, i32)]) -> Vec<(String, i32)> {
    states
        .iter()
        .map(|(name, value)| ((*name).to_owned(), *value))
        .collect()
}

#[test]
fn every_sign_item_stands_on_floors_and_hangs_on_walls() {
    for wood in [
        "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "poplar", "cherry",
        "pale_oak", "bamboo", "crimson", "warped",
    ] {
        let prefix = match wood {
            "oak" => String::new(),
            "dark_oak" => "darkoak_".to_owned(),
            wood => format!("{wood}_"),
        };
        let mut player = Player::new(GameMode::Creative, &format!("{wood}_sign"), 0.0);
        player.click(FLOOR, 1);
        let standing = states(&[("ground_sign_direction", 8)]);
        assert_eq!(
            player.state(SIGN),
            (format!("{prefix}standing_sign"), standing)
        );
        let opened = player.opened();
        assert_eq!(
            opened.map(|sign| (sign.position, sign.is_front)),
            Some((SIGN, true))
        );
        let id = player.world.block_data(SIGN);
        assert_eq!(id.and_then(|data| data.get("id")?.as_str()), Some("Sign"));

        let wall = [3, 64, 5];
        assert!(player.world.set(wall, block("stone")).is_ok());
        player.click(wall, 2);
        let on_wall = states(&[("facing_direction", 2)]);
        let placed = player.state([3, 64, 4]);
        assert_eq!(placed, (format!("{prefix}wall_sign"), on_wall));
    }
    for (yaw, direction) in [
        (0.0, 8),
        (90.0, 12),
        (-90.0, 4),
        (180.0, 0),
        (-200.0, 15),
        (34.0, 10),
    ] {
        let mut player = Player::new(GameMode::Creative, "oak_sign", yaw);
        player.click(FLOOR, 1);
        let found = player.state(SIGN).1;
        assert_eq!(found.first().map_or(0, |(_, value)| *value), direction);
    }
}

#[test]
fn hanging_signs_choose_how_they_hang() {
    let above = [3, 66, 3];
    let hung = [3, 65, 3];
    let place = |support: &str, sneaking: bool, clicked: [i32; 3], face: u8, yaw: f32| {
        let mut player = Player::new(GameMode::Creative, "oak_hanging_sign", yaw);
        assert!(player.world.set(above, block(support)).is_ok());
        if sneaking {
            player.walk([3.5, 64.0, 0.5], yaw, 1 << INPUT_START_SNEAKING);
        }
        player.click(clicked, face);
        player
    };
    let edges = states(&[("facing_direction", 2), ("hanging", 1)]);
    let player = place("stone", false, above, 0, 0.0);
    assert_eq!(player.state(hung), ("oak_hanging_sign".to_owned(), edges));
    let center = states(&[
        ("attached_bit", 1),
        ("facing_direction", 2),
        ("ground_sign_direction", 8),
        ("hanging", 1),
    ]);
    for (support, sneaking) in [("stone", true), ("oak_fence", false)] {
        let player = place(support, sneaking, above, 0, 0.0);
        assert_eq!(player.state(hung).1, center);
    }
    let player = place("torch", false, above, 0, 0.0);
    assert_eq!(player.state(hung).0, "air");

    let mut player = place("stone", false, above, 5, 0.0);
    let beside = [4, 66, 3];
    assert_eq!(player.state(beside).1, states(&[("facing_direction", 2)]));
    player.act(USE_ITEM_BREAK_BLOCK, above, 1);
    assert_eq!(player.state(above).0, "air");
    assert_eq!(player.state(beside).0, "oak_hanging_sign");

    let mut player = place("stone", false, above, 0, 0.0);
    player.act(USE_ITEM_BREAK_BLOCK, above, 1);
    assert_eq!(player.state(hung).0, "air");
    assert_eq!(player.world.block_data(hung), None);
}

#[test]
fn signs_fall_with_what_holds_them() {
    let mut player = Player::new(GameMode::Creative, "oak_sign", 0.0);
    player.click(FLOOR, 1);
    let wall = [3, 64, 5];
    assert!(player.world.set(wall, block("stone")).is_ok());
    player.click(wall, 2);
    player.act(USE_ITEM_BREAK_BLOCK, wall, 1);
    assert_eq!(player.state([3, 64, 4]).0, "air");
    assert_eq!(player.state(SIGN).0, "standing_sign");
    player.act(USE_ITEM_BREAK_BLOCK, FLOOR, 1);
    assert_eq!(player.state(SIGN).0, "air");
}

#[test]
fn only_the_opened_side_takes_text_and_only_once() {
    let mut player = Player::new(GameMode::Creative, "oak_sign", 0.0);
    player.click(FLOOR, 1);
    player.write([9, 64, 3], "elsewhere", "");
    player.write(SIGN, "", "");
    player.write(SIGN, "Hi\u{7}\nthere\n\n", "back");
    assert_eq!(player.text("FrontText"), Some("Hi\nthere"));
    assert_eq!(player.text("BackText"), Some(""));
    let data = player.world.block_data(SIGN);
    let field = |name: &str| data.and_then(|data| data.get(name));
    assert_eq!(field("id").and_then(NbtTag::as_str), Some("Sign"));
    assert_eq!(field("IsWaxed"), Some(&NbtTag::Byte(0)));
    player.write(SIGN, "again", "");
    assert_eq!(player.text("FrontText"), Some("Hi\nthere"));
    let undone = player
        .out
        .iter()
        .any(|packet| matches!(packet, GamePacket::BlockActorData(data) if data.position == SIGN));
    assert!(undone);

    player.walk([3.5, 64.0, 6.5], 180.0, 0);
    player.click(SIGN, 3);
    assert_eq!(player.opened().map(|sign| sign.is_front), Some(false));
    let longest = "é".repeat(MAX_SIGN_CHARACTERS);
    player.write(SIGN, "", &format!("{longest}x"));
    assert_eq!(player.text("BackText"), Some(""));
    player.write(SIGN, "", &longest);
    assert_eq!(player.text("BackText"), Some(longest.as_str()));
    assert_eq!(player.text("FrontText"), Some("Hi\nthere"));

    player.walk([3.5, 64.0, 0.5], 0.0, 0);
    player.click(SIGN, 2);
    assert_eq!(player.opened().map(|sign| sign.is_front), Some(true));
    let beyond = player.world.generate([0, 1]);
    player.world.load([0, 1], beyond);
    player.walk([3.5, 64.0, 14.5], 0.0, 0);
    player.walk([3.5, 64.0, 27.5], 0.0, 0);
    player.write(SIGN, "too far", "");
    assert_eq!(player.text("FrontText"), Some("Hi\nthere"));
}

#[test]
fn wall_signs_open_the_side_the_player_sees() {
    for (face, beside, front, back) in [
        (2, [3, 64, 4], [3.5, 64.0, 1.5], [3.5, 64.0, 4.5]),
        (4, [4, 64, 3], [1.5, 64.0, 3.5], [4.5, 64.0, 3.5]),
    ] {
        let mut player = Player::new(GameMode::Creative, "oak_sign", 0.0);
        assert!(player.world.set(beside, block("glass")).is_ok());
        player.click(beside, face);
        assert_eq!(player.state(SIGN).0, "wall_sign");
        for (feet, is_front) in [(front, true), (back, false)] {
            player.walk(feet, 0.0, 0);
            player.click(SIGN, face);
            assert_eq!(player.opened().map(|sign| sign.is_front), Some(is_front));
        }
    }
}

#[test]
fn waxed_signs_and_players_without_permission_stay_out() {
    let sign = block("standing_sign");
    let old = |waxed: i8| {
        NbtTag::Compound(
            [
                ("id".to_owned(), NbtTag::String("Sign".to_owned())),
                ("Text".to_owned(), NbtTag::String("Old".to_owned())),
                ("SignTextColor".to_owned(), NbtTag::Int(-5)),
                ("IsWaxed".to_owned(), NbtTag::Byte(waxed)),
            ]
            .into(),
        )
    };
    for (game_mode, waxed, opens) in [
        (GameMode::Creative, 1, false),
        (GameMode::Adventure, 0, false),
        (GameMode::Creative, 0, true),
    ] {
        let mut player = Player::new(game_mode, "", 0.0);
        assert!(player.world.set(SIGN, sign).is_ok());
        assert!(player.world.set_block_data(SIGN, old(waxed)).is_ok());
        player.walk([3.5, 64.0, 5.5], 180.0, 0);
        player.click(SIGN, 3);
        assert_eq!(player.opened().is_some(), opens);
        player.write(SIGN, "New", "");
        assert_eq!(player.text("FrontText"), opens.then_some("New"));
        let data = player.world.block_data(SIGN);
        let colour = data.and_then(|data| data.get("FrontText")?.get("SignTextColor")?.as_i32());
        assert_eq!(colour, opens.then_some(-5));
    }
}

#[test]
fn sign_data_of_a_client_is_bounded() {
    let decode = |text: &str| {
        let data = NbtTag::Compound([("Text".to_owned(), NbtTag::String(text.to_owned()))].into());
        let packet = GamePacket::BlockActorData(BlockActorData {
            position: SIGN,
            data,
        });
        let mut bytes = BytesMut::new();
        assert!(packet.encode(&mut bytes).is_ok());
        (GamePacket::decode(&bytes).ok(), packet, bytes)
    };
    let (decoded, packet, mut bytes) = decode("Hi");
    assert_eq!(decoded, Some(packet));
    bytes.extend([0]);
    assert!(GamePacket::decode(&bytes).is_err());
    let letters = "a".repeat(MAX_BLOCK_ACTOR_DATA_BYTES / 4);
    let many = (0..5).map(|index| (index.to_string(), NbtTag::String(letters.clone())));
    let packet = GamePacket::BlockActorData(BlockActorData {
        position: SIGN,
        data: NbtTag::Compound(many.collect()),
    });
    let mut bytes = BytesMut::new();
    assert!(packet.encode(&mut bytes).is_ok());
    assert!(GamePacket::decode(&bytes).is_err());
}

#[test]
fn a_sign_without_data_gets_it_only_from_someone_near() {
    for (sign, has_data) in [([3, 64, 2], true), ([14, 64, 14], false)] {
        let mut player = Player::new(GameMode::Creative, "", 0.0);
        assert!(player.world.set(sign, block("standing_sign")).is_ok());
        player.click(sign, 2);
        assert_eq!(player.world.block_data(sign).is_some(), has_data);
        assert_eq!(player.opened().is_some(), has_data);
    }
}
