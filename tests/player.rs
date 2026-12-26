use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::{Arc, LazyLock};

use xo_player::{
    CHUNKS_PER_TICK, ChunkView, Containers, DroppedItems, INTERFACE_SLOTS, INVENTORY_SLOTS,
    MAX_CHUNKS_PER_TICK, MAX_MOVE_DISTANCE, PlayOutcome, PlaySession, PlaySettings,
    PlayerInventory, Pose, WINDOW_ARMOUR, WINDOW_INTERFACE, WINDOW_INVENTORY, WINDOW_OFFHAND,
};
use xo_protocol::{
    ABILITY_BUILD, ABILITY_FLYING, ABILITY_INVULNERABLE, ABILITY_MAY_FLY, ACTOR_FLAG_BREATHING,
    ACTOR_FLAG_CLIMB, ACTOR_FLAG_HAS_GRAVITY, BLOCK_ACTION_START_BREAK, BlockAction, BlockPalette,
    ContainerClose, ContainerSlots, CreativeContent, CreativeItem, EquipmentSlot, EquipmentSlots,
    GameMode, GamePacket, HeldItem, INPUT_MISSED_SWING, INPUT_START_CRAWLING, INPUT_START_FLYING,
    INPUT_START_GLIDING, INPUT_START_SNEAKING, INPUT_START_SPRINTING, INPUT_START_SWIMMING,
    INPUT_STOP_CRAWLING, INPUT_STOP_FLYING, INPUT_STOP_GLIDING, INPUT_STOP_SNEAKING,
    INPUT_STOP_SPRINTING, INPUT_STOP_SWIMMING, Interact, InventoryContent, InventoryTransaction,
    ItemInstance, ItemStack, ItemStackSizes, METADATA_FLAGS, MOVE_MODE_RESET, MetadataValue,
    MobEquipment, PlayerAuthInput, RequestChunkRadius, SlotInfo, SlotRef, SpawnCatalog,
    StackAction, StackOutcome, StackRequest, UPDATE_BLOCK_NETWORK, USE_ITEM_CLICK_AIR, UseItem,
};
use xo_world::World;

const STONE: i32 = -2_144_268_767;
const STONE_HASH: u32 = 0x8031_0e21;
const HOTBAR: u8 = 28;
const CURSOR: u8 = 59;
const CREATED: u8 = 60;
const ARMOUR: u8 = 6;
const OFFHAND: u8 = 34;

struct Player {
    session: PlaySession,
    containers: Containers,
    dropped: DroppedItems,
    world: World,
}

impl Player {
    fn new(settings: PlaySettings, catalog: &SpawnCatalog, world: World) -> Self {
        Self {
            session: PlaySession::new(settings, catalog),
            containers: Containers::new(catalog.clone()),
            dropped: DroppedItems::new(catalog.clone()),
            world,
        }
    }

    fn handle(&mut self, packet: GamePacket, out: &mut Vec<GamePacket>) -> PlayOutcome {
        self.session.handle(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            &mut |_: [i32; 3], _: &[xo_protocol::CollisionBox]| false,
            packet,
            out,
        )
    }

    fn tick(&mut self, out: &mut Vec<GamePacket>) {
        self.session.tick(&self.world, out);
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

fn blocks() -> Arc<BlockPalette> {
    static BLOCKS: LazyLock<Arc<BlockPalette>> = LazyLock::new(|| {
        Arc::new(xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default())
    });
    Arc::clone(&BLOCKS)
}

fn air() -> u32 {
    blocks().default_state("minecraft:air").unwrap_or_default()
}

fn catalog() -> SpawnCatalog {
    SpawnCatalog {
        creative: creative(),
        stack_sizes: Arc::new(ItemStackSizes::new(BTreeMap::from([(7, 16), (9, 1)]))),
        blocks: blocks(),
        ..SpawnCatalog::default()
    }
}

fn creative() -> Arc<CreativeContent> {
    let item = |network_id: u32, id: i32, block: i32| CreativeItem {
        network_id,
        item: ItemStack {
            network_id: id,
            count: 1,
            metadata: 0,
            block_runtime_id: block,
            nbt: None,
        },
        group_index: 0,
    };
    Arc::new(CreativeContent {
        groups: Vec::new(),
        items: vec![
            item(1, 1, STONE),
            item(2, 3, 77),
            item(3, 7, 0),
            item(4, 9, 0),
        ],
        shield_runtime_id: 358,
    })
}

fn world() -> World {
    let mut layers = vec![air(); 127];
    layers.push(STONE_HASH);
    let mut world = World::flat(air(), &layers);
    for x in -20..=20 {
        for z in -10..=10 {
            world.load([x, z], world.generate([x, z]));
        }
    }
    world
}

fn session_at(position: [f32; 3], game_mode: GameMode) -> Player {
    Player::new(
        PlaySettings {
            runtime_id: 1,
            game_mode,
            position,
            chunk_radius: 4,
            max_chunk_radius: 8,
        },
        &catalog(),
        world(),
    )
}

fn slot(container: u8, slot: u8, stack_id: i32) -> SlotRef {
    SlotRef {
        container,
        dynamic_id: None,
        slot,
        stack_id,
    }
}

fn request(id: i32, actions: Vec<StackAction>) -> StackRequest {
    StackRequest { id, actions }
}

fn pick(id: i32, creative_id: u32, destination: SlotRef) -> StackRequest {
    pick_count(id, creative_id, 64, destination)
}

fn pick_count(id: i32, creative_id: u32, count: u8, destination: SlotRef) -> StackRequest {
    request(
        id,
        vec![
            StackAction::CraftCreative {
                creative_id,
                crafts: 1,
            },
            StackAction::CraftResultsDeprecated,
            StackAction::Take {
                count,
                source: slot(CREATED, 50, id),
                destination,
            },
        ],
    )
}

fn accepted(inventory: &mut PlayerInventory, request: &StackRequest) -> Vec<ContainerSlots> {
    match inventory.handle(request).outcome {
        StackOutcome::Accepted(containers) => containers,
        StackOutcome::Rejected => unreachable!("request {} was rejected", request.id),
    }
}

fn info(slot: u8, count: u8, stack_id: i32) -> SlotInfo {
    SlotInfo {
        slot,
        count,
        stack_id,
        damage: 0,
    }
}

#[test]
fn picks_a_full_stack_from_the_creative_inventory() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    let containers = accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));
    assert_eq!(
        containers,
        [ContainerSlots {
            container: HOTBAR,
            dynamic_id: None,
            slots: vec![info(0, 64, 2)],
        }]
    );
    let held = inventory.held();
    assert_eq!(
        held.map(|item| (item.network_id, item.count)),
        Some((1, 64))
    );
    assert_eq!(held.map(|item| item.block_runtime_id), Some(STONE));
}

#[test]
fn splits_and_merges_stacks_through_the_cursor() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));

    let split = request(
        -3,
        vec![StackAction::Take {
            count: 24,
            source: slot(HOTBAR, 0, 2),
            destination: slot(CURSOR, 0, 0),
        }],
    );
    assert_eq!(
        accepted(&mut inventory, &split),
        [
            ContainerSlots {
                container: HOTBAR,
                dynamic_id: None,
                slots: vec![info(0, 40, 2)],
            },
            ContainerSlots {
                container: CURSOR,
                dynamic_id: None,
                slots: vec![info(0, 24, 3)],
            },
        ]
    );

    let merge = request(
        -5,
        vec![StackAction::Place {
            count: 24,
            source: slot(CURSOR, 0, 3),
            destination: slot(HOTBAR, 0, 2),
        }],
    );
    accepted(&mut inventory, &merge);
    assert_eq!(inventory.slot(0).map(|item| item.count), Some(64));
    assert_eq!(inventory.cursor(), None);
}

#[test]
fn rejected_requests_leave_the_inventory_untouched() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));
    accepted(&mut inventory, &pick(-3, 2, slot(HOTBAR, 1, 0)));
    let before = inventory.instances();

    let invalid = [
        request(
            -5,
            vec![
                StackAction::Swap {
                    source: slot(HOTBAR, 0, 2),
                    destination: slot(HOTBAR, 2, 0),
                },
                StackAction::Place {
                    count: 1,
                    source: slot(HOTBAR, 1, 4),
                    destination: slot(HOTBAR, 0, 2),
                },
            ],
        ),
        request(
            -7,
            vec![StackAction::Take {
                count: 1,
                source: slot(HOTBAR, 0, 99),
                destination: slot(CURSOR, 0, 0),
            }],
        ),
        request(
            -9,
            vec![StackAction::Take {
                count: 65,
                source: slot(HOTBAR, 0, 2),
                destination: slot(CURSOR, 0, 0),
            }],
        ),
        request(
            -11,
            vec![StackAction::CraftCreative {
                creative_id: 9,
                crafts: 1,
            }],
        ),
        request(
            -13,
            vec![StackAction::Take {
                count: 1,
                source: slot(HOTBAR, 9, 0),
                destination: slot(CURSOR, 0, 0),
            }],
        ),
    ];
    for request in invalid {
        assert_eq!(inventory.handle(&request).outcome, StackOutcome::Rejected);
        assert_eq!(inventory.instances(), before);
    }
}

#[test]
fn accepts_slots_referenced_by_the_request_id() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    let mut chained = pick(-1, 1, slot(HOTBAR, 0, 0));
    chained.actions.push(StackAction::Take {
        count: 16,
        source: slot(HOTBAR, 0, -1),
        destination: slot(HOTBAR, 4, 0),
    });
    accepted(&mut inventory, &chained);
    assert_eq!(inventory.slot(0).map(|item| item.count), Some(48));
    assert_eq!(inventory.slot(4).map(|item| item.count), Some(16));
}

fn take(id: i32, source: SlotRef, destination: SlotRef) -> StackRequest {
    request(
        id,
        vec![StackAction::Take {
            count: 64,
            source,
            destination,
        }],
    )
}

#[test]
fn quick_clicks_name_the_request_that_is_not_answered_yet() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));
    accepted(
        &mut inventory,
        &take(-3, slot(HOTBAR, 0, -1), slot(CURSOR, 0, 0)),
    );
    accepted(
        &mut inventory,
        &take(-5, slot(CURSOR, 0, -3), slot(HOTBAR, 0, -3)),
    );
    accepted(
        &mut inventory,
        &take(-7, slot(HOTBAR, 0, -5), slot(HOTBAR, 4, 0)),
    );
    assert_eq!(inventory.slot(0), None);
    assert_eq!(inventory.cursor(), None);
    assert_eq!(
        inventory.slot(4).map(|item| (item.network_id, item.count)),
        Some((1, 64))
    );
}

#[test]
fn only_the_last_accepted_request_of_a_slot_names_it() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));
    accepted(&mut inventory, &pick(-3, 2, slot(HOTBAR, 1, 0)));
    accepted(
        &mut inventory,
        &request(
            -5,
            vec![StackAction::Swap {
                source: slot(HOTBAR, 0, -1),
                destination: slot(HOTBAR, 1, -3),
            }],
        ),
    );
    let rejected = take(-7, slot(HOTBAR, 0, -5), slot(HOTBAR, 1, -5));
    assert_eq!(inventory.handle(&rejected).outcome, StackOutcome::Rejected);
    let before = inventory.instances();
    for reference in [-1, -3, -7, -9] {
        let stale = take(-9, slot(HOTBAR, 0, reference), slot(CURSOR, 0, 0));
        assert_eq!(inventory.handle(&stale).outcome, StackOutcome::Rejected);
        assert_eq!(inventory.instances(), before);
    }
    accepted(
        &mut inventory,
        &take(-11, slot(HOTBAR, 0, -5), slot(CURSOR, 0, 0)),
    );
}

#[test]
fn a_server_change_forgets_the_request_of_a_slot() {
    let mut inventory = equipment_inventory();
    accepted(&mut inventory, &pick_count(-1, 1, 1, slot(HOTBAR, 0, 0)));
    accepted(&mut inventory, &pick_count(-3, 4, 1, slot(ARMOUR, 0, 0)));
    assert!(inventory.wear_held());
    for source in [slot(HOTBAR, 0, -1), slot(ARMOUR, 0, -3)] {
        let stale = request(
            -5,
            vec![StackAction::Take {
                count: 1,
                source,
                destination: slot(CURSOR, 0, 0),
            }],
        );
        assert_eq!(inventory.handle(&stale).outcome, StackOutcome::Rejected);
    }
}

#[test]
fn swaps_and_destroys_stacks() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));
    accepted(&mut inventory, &pick(-3, 2, slot(HOTBAR, 1, 0)));
    accepted(
        &mut inventory,
        &request(
            -5,
            vec![StackAction::Swap {
                source: slot(HOTBAR, 0, 2),
                destination: slot(HOTBAR, 1, 4),
            }],
        ),
    );
    assert_eq!(inventory.slot(0).map(|item| item.network_id), Some(3));
    assert_eq!(inventory.slot(1).map(|item| item.network_id), Some(1));

    let destroyed = accepted(
        &mut inventory,
        &request(
            -7,
            vec![StackAction::Destroy {
                count: 64,
                source: slot(HOTBAR, 0, 4),
            }],
        ),
    );
    assert_eq!(destroyed[0].slots, [info(0, 0, 0)]);
    assert_eq!(inventory.slot(0), None);
}

#[test]
fn session_opens_and_closes_the_inventory() {
    let mut session = session_at([0.5, 65.62, -2.5], GameMode::Creative);
    let mut out = Vec::new();

    session.start(&mut out);
    let windows: Vec<(u32, usize)> = out
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::InventoryContent(content) => Some((content.window, content.items.len())),
            _ => None,
        })
        .collect();
    assert_eq!(windows, [(0, INVENTORY_SLOTS), (119, 1), (120, 4)]);

    out.clear();
    let open = GamePacket::Interact(Interact {
        action: 6,
        target_runtime_id: 1,
        position: None,
    });
    session.handle(open.clone(), &mut out);
    session.handle(open.clone(), &mut out);
    assert_eq!(out.len(), 1);
    assert!(
        matches!(&out[0], GamePacket::ContainerOpen(container) if container.position == [0, 65, -3] && container.container_type == 0xff)
    );
    assert!(session.is_inventory_open());

    out.clear();
    let close = ContainerClose {
        window: 0,
        container_type: 0xff,
        server_side: false,
    };
    session.handle(GamePacket::ContainerClose(close), &mut out);
    assert_eq!(out, [GamePacket::ContainerClose(close)]);
    assert!(!session.is_inventory_open());

    out.clear();
    session.handle(open, &mut out);
    assert_eq!(out.len(), 1);
}

#[test]
fn session_tracks_the_held_slot_and_answers_stack_requests() {
    let mut session = session_at([0.0, 64.0, 0.0], GameMode::Creative);
    let mut out = Vec::new();
    let equip = |runtime_id: u64, hotbar_slot: u8| {
        GamePacket::MobEquipment(MobEquipment {
            runtime_id,
            item: HeldItem {
                network_id: 0,
                count: 0,
                metadata: 0,
                block_runtime_id: 0,
                stack_id: 0,
            },
            inventory_slot: hotbar_slot,
            hotbar_slot,
            window: 0,
        })
    };
    session.handle(equip(1, 4), &mut out);
    session.handle(equip(2, 6), &mut out);
    session.handle(equip(1, 12), &mut out);
    assert_eq!(session.inventory().held_slot(), 4);

    session.handle(
        GamePacket::ItemStackRequest(vec![pick(-1, 1, slot(HOTBAR, 4, 0))]),
        &mut out,
    );
    assert!(matches!(
        out.as_slice(),
        [GamePacket::ItemStackResponse(responses)] if responses.len() == 1
            && matches!(responses[0].outcome, StackOutcome::Accepted(_))
    ));
    assert_eq!(session.inventory().held().map(|item| item.count), Some(64));
}

fn stone_session() -> Player {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    session.handle(
        GamePacket::ItemStackRequest(vec![pick(-1, 1, slot(HOTBAR, 0, 0))]),
        &mut out,
    );
    session
}

fn use_item(action: i32, position: [i32; 3], face: u8, network_id: i32) -> GamePacket {
    GamePacket::InventoryTransaction(InventoryTransaction::UseItem(UseItem {
        action,
        trigger: 1,
        position,
        face,
        hotbar_slot: 0,
        hand: 0,
        held: HeldItem {
            network_id,
            count: 64,
            metadata: 0,
            block_runtime_id: STONE,
            stack_id: 2,
        },
        player_position: [0.5, 65.62, 0.5],
        clicked_position: [0.5, 1.0, 0.5],
        block_runtime_id: STONE_HASH,
        prediction: 1,
    }))
}

fn input(position: [f32; 3], block_actions: Vec<BlockAction>) -> GamePacket {
    GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
        flags: 0,
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        position,
        tick: 1,
        use_item: None,
        stack_request: None,
        block_actions,
    }))
}

fn updates(out: &[GamePacket]) -> Vec<([i32; 3], u32)> {
    out.iter()
        .filter_map(|packet| match packet {
            GamePacket::UpdateBlock(update) => {
                assert_eq!((update.flags, update.layer), (UPDATE_BLOCK_NETWORK, 0));
                Some((update.position, update.block))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn places_the_held_block_against_a_clicked_face() {
    let mut session = stone_session();
    let mut out = Vec::new();
    session.handle(use_item(0, [2, 63, -1], 1, 1), &mut out);
    assert_eq!(
        updates(&out),
        [([2, 64, -1], STONE_HASH), ([2, 63, -1], STONE_HASH)]
    );
    assert_eq!(session.block([2, 64, -1]), STONE_HASH);

    out.clear();
    session.handle(use_item(0, [2, 64, -1], 5, 1), &mut out);
    assert_eq!(
        updates(&out),
        [([3, 64, -1], STONE_HASH), ([2, 64, -1], STONE_HASH)]
    );
}

#[test]
fn reverts_placements_the_server_does_not_allow() {
    let cases = [
        (use_item(0, [0, 63, 0], 1, 1), [0, 64, 0], [0, 63, 0]),
        (use_item(0, [5, 70, 5], 1, 1), [5, 71, 5], [5, 70, 5]),
        (use_item(0, [20, 63, 0], 1, 1), [20, 64, 0], [20, 63, 0]),
        (use_item(0, [2, 63, 2], 1, 3), [2, 64, 2], [2, 63, 2]),
        (use_item(0, [2, 63, 2], 5, 1), [3, 63, 2], [2, 63, 2]),
    ];
    for (packet, target, clicked) in cases {
        let mut session = stone_session();
        let before = session.block(target);
        let mut out = Vec::new();
        session.handle(packet, &mut out);
        assert_eq!(
            updates(&out),
            [(target, before), (clicked, session.block(clicked))]
        );
        assert_eq!(session.block(target), before);
    }

    let mut empty_hand = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    empty_hand.handle(use_item(0, [2, 63, 2], 1, 0), &mut out);
    assert_eq!(updates(&out).len(), 2);
    assert_eq!(empty_hand.block([2, 64, 2]), air());

    let mut bad_face = stone_session();
    out.clear();
    bad_face.handle(use_item(0, [2, 63, 2], 6, 1), &mut out);
    assert!(out.is_empty());
}

#[test]
fn breaks_blocks_from_block_actions_and_use_item() {
    let mut session = stone_session();
    let mut out = Vec::new();
    let start = BlockAction {
        action: 0,
        position: [1, 63, 1],
        face: 1,
    };
    let predict = BlockAction {
        action: 26,
        ..start
    };
    session.handle(input([0.5, 65.62, 0.5], vec![start, predict]), &mut out);
    assert_eq!(updates(&out), [([1, 63, 1], air())]);
    assert_eq!(session.block([1, 63, 1]), air());

    out.clear();
    session.handle(use_item(2, [-3, 63, 2], 1, 1), &mut out);
    assert_eq!(updates(&out), [([-3, 63, 2], air())]);

    out.clear();
    let far = BlockAction {
        action: 0,
        position: [30, 63, 0],
        face: 1,
    };
    session.handle(input([0.5, 65.62, 0.5], vec![far]), &mut out);
    assert_eq!(updates(&out), [([30, 63, 0], STONE_HASH)]);
    assert_eq!(session.block([30, 63, 0]), STONE_HASH);
}

#[test]
fn follows_the_player_position_from_auth_input() {
    let mut session = stone_session();
    let mut out = Vec::new();
    session.handle(input([12.5, 65.62, 0.5], Vec::new()), &mut out);
    session.handle(input([25.5, 65.62, 0.5], Vec::new()), &mut out);
    let [x, y, z] = session.position();
    assert!((x - 25.5).abs() < 1e-4 && (y - 64.0).abs() < 1e-4 && (z - 0.5).abs() < 1e-4);

    session.handle(input([f32::NAN, 0.0, 0.0], Vec::new()), &mut out);
    assert!((session.position()[0] - 25.5).abs() < 1e-4);

    let far = BlockAction {
        action: 0,
        position: [30, 63, 0],
        face: 1,
    };
    session.handle(input([25.5, 65.62, 0.5], vec![far]), &mut out);
    assert_eq!(session.block([30, 63, 0]), air());
}

#[test]
fn answers_stack_requests_embedded_in_auth_input() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    session.handle(
        GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
            flags: 0,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            position: [0.5, 65.62, 0.5],
            tick: 1,
            use_item: None,
            stack_request: Some(pick(-1, 1, slot(HOTBAR, 0, 0))),
            block_actions: Vec::new(),
        })),
        &mut out,
    );
    assert!(matches!(
        out.as_slice(),
        [GamePacket::ItemStackResponse(responses)] if responses.len() == 1
            && matches!(responses[0].outcome, StackOutcome::Accepted(_))
    ));
    assert_eq!(session.inventory().held().map(|item| item.count), Some(64));
}

#[test]
fn unsupported_actions_are_rejected_but_still_answered() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    let craft = request(-3, vec![StackAction::Unsupported(12)]);
    session.handle(
        GamePacket::ItemStackRequest(vec![craft, pick(-5, 1, slot(HOTBAR, 0, 0))]),
        &mut out,
    );
    let [GamePacket::ItemStackResponse(responses)] = out.as_slice() else {
        unreachable!("expected one response packet, got {out:?}");
    };
    let outcomes: Vec<(i32, bool)> = responses
        .iter()
        .map(|response| {
            (
                response.request_id,
                matches!(response.outcome, StackOutcome::Accepted(_)),
            )
        })
        .collect();
    assert_eq!(outcomes, [(-3, false), (-5, true)]);
}

#[test]
fn mine_block_checks_the_held_stack() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));
    let mine = |stack_id: i32, hotbar_slot: i32| {
        request(
            -3,
            vec![StackAction::MineBlock {
                hotbar_slot,
                predicted_durability: 0,
                stack_id,
            }],
        )
    };
    assert_eq!(accepted(&mut inventory, &mine(2, 0)), []);
    assert_eq!(
        inventory.handle(&mine(9, 0)).outcome,
        StackOutcome::Rejected
    );
    assert_eq!(
        inventory.handle(&mine(2, 9)).outcome,
        StackOutcome::Rejected
    );
    assert_eq!(
        inventory.handle(&mine(0, 1)).outcome,
        StackOutcome::Accepted(Vec::new())
    );
}

#[test]
fn request_id_references_only_cover_slots_changed_by_that_request() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick(-1, 1, slot(HOTBAR, 0, 0)));
    let before = inventory.instances();
    let forged = request(
        -5,
        vec![
            StackAction::Take {
                count: 1,
                source: slot(HOTBAR, 0, 2),
                destination: slot(CURSOR, 0, 0),
            },
            StackAction::Place {
                count: 1,
                source: slot(CURSOR, 0, -5),
                destination: slot(HOTBAR, 1, -5),
            },
        ],
    );
    assert_eq!(inventory.handle(&forged).outcome, StackOutcome::Rejected);
    assert_eq!(inventory.instances(), before);
}

#[test]
fn survival_players_cannot_use_creative_actions_or_edit_blocks() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Survival);
    assert_eq!(
        inventory.handle(&pick(-1, 1, slot(HOTBAR, 0, 0))).outcome,
        StackOutcome::Rejected
    );
    let destroy = request(
        -3,
        vec![StackAction::Destroy {
            count: 1,
            source: slot(CURSOR, 0, 0),
        }],
    );
    assert_eq!(inventory.handle(&destroy).outcome, StackOutcome::Rejected);

    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Survival);
    let mut out = Vec::new();
    let start = BlockAction {
        action: 0,
        position: [1, 63, 1],
        face: 1,
    };
    session.handle(input([0.5, 65.62, 0.5], vec![start]), &mut out);
    assert_eq!(updates(&out), [([1, 63, 1], STONE_HASH)]);
    assert_eq!(session.block([1, 63, 1]), STONE_HASH);
}

fn chunk_packets(out: &[GamePacket]) -> Vec<[i32; 2]> {
    out.iter()
        .filter_map(|packet| match packet {
            GamePacket::LevelChunk(chunk) => Some([chunk.x, chunk.z]),
            _ => None,
        })
        .collect()
}

fn circle(center: [i32; 2], radius: i32) -> Vec<[i32; 2]> {
    let mut chunks: Vec<[i32; 2]> = (-radius..=radius)
        .flat_map(|dx| (-radius..=radius).map(move |dz| [center[0] + dx, center[1] + dz]))
        .filter(|[x, z]| (x - center[0]).pow(2) + (z - center[1]).pow(2) <= radius * radius)
        .collect();
    chunks.sort_unstable();
    chunks
}

fn walk(session: &mut Player, from: f32, to: f32) -> Vec<[i32; 2]> {
    let mut streamed = Vec::new();
    let mut x = from;
    while (x - to).abs() > f32::EPSILON {
        x = if to > x {
            (x + 10.0).min(to)
        } else {
            (x - 10.0).max(to)
        };
        let mut out = Vec::new();
        session.handle(input([x, 65.62, 0.5], Vec::new()), &mut out);
        session.tick(&mut out);
        assert!(
            !out.iter()
                .any(|packet| matches!(packet, GamePacket::MovePlayer(_)))
        );
        streamed.extend(chunk_packets(&out));
    }
    streamed
}

fn drain(session: &mut Player, x: f32) -> Vec<[i32; 2]> {
    let mut streamed = Vec::new();
    for _ in 0..100 {
        let mut out = Vec::new();
        session.handle(input([x, 65.62, 0.5], Vec::new()), &mut out);
        session.tick(&mut out);
        let batch = chunk_packets(&out);
        assert!(batch.len() <= CHUNKS_PER_TICK);
        streamed.extend(batch);
    }
    streamed
}

#[test]
fn streams_chunks_nearest_first_as_the_player_moves() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    session.handle(input([0.5, 65.62, 0.5], Vec::new()), &mut out);
    session.tick(&mut out);
    assert!(chunk_packets(&out).is_empty());
    assert!(session.chunks().is_sent([4, 0]));

    let mut streamed = walk(&mut session, 0.5, 150.5);
    out.clear();
    session.handle(input([160.5, 65.62, 0.5], Vec::new()), &mut out);
    session.tick(&mut out);
    assert!(matches!(
        out.first(),
        Some(GamePacket::NetworkChunkPublisherUpdate(update))
            if update.position == [160, 64, 0] && update.radius == 64
    ));
    let mut last = chunk_packets(&out);
    last.extend(drain(&mut session, 160.5));
    let distances: Vec<i32> = last.iter().map(|[x, z]| (x - 10).pow(2) + z * z).collect();
    assert!(distances.windows(2).all(|pair| pair[0] <= pair[1]));
    streamed.extend(last);

    let mut unique = streamed.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), streamed.len());
    assert!(
        circle([10, 0], 4)
            .iter()
            .all(|chunk| session.chunks().is_sent(*chunk))
    );
    assert!(!session.chunks().is_sent([0, 0]));

    let mut back = walk(&mut session, 160.5, 0.5);
    back.extend(drain(&mut session, 0.5));
    assert!(back.contains(&[0, 0]));
    assert!(session.chunks().is_sent([0, 0]));
}

#[test]
fn spawn_sends_only_the_inner_circle_and_queues_the_rest() {
    let session = Player::new(
        PlaySettings {
            runtime_id: 1,
            game_mode: GameMode::Creative,
            position: [0.5, 64.0, 0.5],
            chunk_radius: 8,
            max_chunk_radius: 8,
        },
        &catalog(),
        world(),
    );
    assert!(session.chunks().is_sent([4, 0]));
    assert!(!session.chunks().is_sent([5, 0]));
    assert_eq!(
        session.chunks().pending().len(),
        circle([0, 0], 8).len() - circle([0, 0], 4).len()
    );
}

#[test]
fn changes_the_chunk_radius_after_spawn() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    session.handle(
        GamePacket::RequestChunkRadius(RequestChunkRadius {
            radius: 20,
            max_radius: 6,
        }),
        &mut out,
    );
    assert!(matches!(
        out.as_slice(),
        [
            GamePacket::ChunkRadiusUpdated(updated),
            GamePacket::NetworkChunkPublisherUpdate(publisher),
        ] if updated.radius == 6 && publisher.radius == 96
    ));
    assert_eq!(
        session.chunks().pending().len(),
        circle([0, 0], 6).len() - circle([0, 0], 4).len()
    );

    let mut streamed = Vec::new();
    for _ in 0..100 {
        out.clear();
        session.handle(input([0.5, 65.62, 0.5], Vec::new()), &mut out);
        assert!(chunk_packets(&out).is_empty());
        session.tick(&mut out);
        streamed.extend(chunk_packets(&out));
    }
    assert!(streamed.iter().all(|[x, z]| x * x + z * z > 16));
    assert_eq!(session.chunks().pending().len(), 0);
}

#[test]
fn chunk_views_at_the_coordinate_limit_do_not_overflow() {
    let mut view = ChunkView::new([i32::MAX, i32::MIN], 2, 2);
    assert!(view.is_sent([i32::MAX, i32::MIN]));
    assert!(view.is_sent([i32::MAX - 2, i32::MIN]));
    assert!(view.move_to([i32::MAX - 1, i32::MIN + 1]));
    let mut sent = Vec::new();
    while !view.pending().is_empty() {
        sent.extend(view.next_batch(usize::MAX, |_| true));
    }
    assert!(!sent.is_empty());
    assert!(
        sent.iter()
            .all(|[x, z]| *x >= i32::MAX - 3 && *z <= i32::MIN + 3)
    );
}

#[test]
fn stacks_follow_the_item_maximum_size() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    assert_eq!(
        inventory.handle(&pick(-1, 3, slot(HOTBAR, 0, 0))).outcome,
        StackOutcome::Rejected
    );
    accepted(&mut inventory, &pick_count(-1, 3, 16, slot(HOTBAR, 0, 0)));
    accepted(&mut inventory, &pick_count(-3, 4, 1, slot(HOTBAR, 1, 0)));
    assert_eq!(inventory.slot(0).map(|item| item.count), Some(16));
    assert_eq!(inventory.slot(1).map(|item| item.count), Some(1));
    let overfill = request(
        -5,
        vec![
            StackAction::CraftCreative {
                creative_id: 3,
                crafts: 1,
            },
            StackAction::Take {
                count: 1,
                source: slot(CREATED, 50, 0),
                destination: slot(HOTBAR, 0, 2),
            },
        ],
    );
    assert_eq!(inventory.handle(&overfill).outcome, StackOutcome::Rejected);
    assert_eq!(inventory.slot(0).map(|item| item.count), Some(16));
}

#[test]
fn reverts_moves_longer_than_the_safety_limit() {
    let mut session = stone_session();
    let mut out = Vec::new();
    session.handle(input([40.5, 65.62, 0.5], Vec::new()), &mut out);
    let [GamePacket::MovePlayer(reset)] = out.as_slice() else {
        unreachable!("expected a reset, got {out:?}");
    };
    assert_eq!(reset.mode, MOVE_MODE_RESET);
    assert_eq!(reset.runtime_id, 1);
    assert!((reset.position[0] - 0.5).abs() < 1e-4 && (reset.position[1] - 65.62).abs() < 1e-4);
    assert!(session.is_resyncing());

    out.clear();
    session.handle(input([5.5, 65.62, 0.5], Vec::new()), &mut out);
    assert!(session.is_resyncing());
    assert!((session.position()[0] - 0.5).abs() < 1e-4);
    assert!(out.is_empty());

    session.handle(input([1.0, 65.62, 0.5], Vec::new()), &mut out);
    assert!(!session.is_resyncing());
    assert!((session.position()[0] - 1.0).abs() < 1e-4);

    session.handle(input([f32::INFINITY, 65.62, 0.5], Vec::new()), &mut out);
    assert!(!session.is_resyncing());
    assert!((session.position()[0] - 1.0).abs() < 1e-4);
    assert!((MAX_MOVE_DISTANCE - 15.0).abs() < f32::EPSILON);
}

fn flight(flags: u128) -> GamePacket {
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

fn abilities(out: &[GamePacket]) -> Vec<u32> {
    out.iter()
        .filter_map(|packet| match packet {
            GamePacket::UpdateAbilities(update) => update.layers.first().map(|layer| layer.values),
            _ => None,
        })
        .collect()
}

#[test]
fn starts_with_gravity_abilities_and_movement_speed() {
    let mut out = Vec::new();
    session_at([0.5, 64.0, 0.5], GameMode::Creative).start(&mut out);
    let Some(GamePacket::SetActorData(data)) = out.first() else {
        unreachable!("expected actor data first, got {out:?}");
    };
    assert_eq!(data.runtime_id, 1);
    assert_eq!(
        data.metadata.0.get(&METADATA_FLAGS),
        Some(&MetadataValue::Long(
            (1 << ACTOR_FLAG_HAS_GRAVITY) | (1 << ACTOR_FLAG_CLIMB) | (1 << ACTOR_FLAG_BREATHING)
        ))
    );
    let creative = abilities(&out);
    assert_eq!(creative.len(), 1);
    assert_ne!(creative[0] & ABILITY_MAY_FLY, 0);
    assert_eq!(creative[0] & ABILITY_FLYING, 0);
    assert!(out.iter().any(|packet| matches!(
        packet,
        GamePacket::UpdateAttributes(update)
            if update.attributes.len() == 3
                && update.attributes[0].name == "minecraft:movement"
                && (update.attributes[0].value - 0.1).abs() < f32::EPSILON
    )));

    out.clear();
    session_at([0.5, 64.0, 0.5], GameMode::Survival).start(&mut out);
    let survival = abilities(&out);
    assert_eq!(
        survival[0] & (ABILITY_MAY_FLY | ABILITY_BUILD | ABILITY_INVULNERABLE),
        ABILITY_BUILD
    );
}

#[test]
fn tracks_flight_and_corrects_flight_that_is_not_allowed() {
    let mut creative = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    creative.handle(flight(1 << INPUT_START_FLYING), &mut out);
    assert!(creative.is_flying());
    assert!(abilities(&out).is_empty());
    creative.handle(flight(1 << INPUT_STOP_FLYING), &mut out);
    assert!(!creative.is_flying());

    let mut survival = session_at([0.5, 64.0, 0.5], GameMode::Survival);
    out.clear();
    survival.handle(flight(1 << INPUT_START_FLYING), &mut out);
    assert!(!survival.is_flying());
    let corrected = abilities(&out);
    assert_eq!(corrected.len(), 1);
    assert_eq!(corrected[0] & (ABILITY_MAY_FLY | ABILITY_FLYING), 0);
}

fn click_from(player_eye: [f32; 3]) -> GamePacket {
    let mut packet = use_item(0, [1, 63, 0], 1, 1);
    if let GamePacket::InventoryTransaction(transaction) = &mut packet
        && let InventoryTransaction::UseItem(use_item) = transaction
    {
        use_item.player_position = player_eye;
    }
    packet
}

fn placed_against_body(server_feet: [f32; 3], player_eye: [f32; 3]) -> bool {
    let mut session = session_at(server_feet, GameMode::Creative);
    let mut out = Vec::new();
    session.handle(
        GamePacket::ItemStackRequest(vec![pick(-1, 1, slot(HOTBAR, 0, 0))]),
        &mut out,
    );
    session.handle(click_from(player_eye), &mut out);
    session.block([1, 64, 0]) == STONE_HASH
}

#[test]
fn accepts_blocks_the_client_placed_clear_of_its_own_position() {
    assert!(placed_against_body([1.1, 64.0, 0.5], [0.5, 65.62, 0.5]));
    assert!(placed_against_body([0.7, 64.0, 0.5], [0.7, 65.62, 0.5]));
}

#[test]
fn rejects_blocks_inside_the_player_by_both_positions() {
    assert!(!placed_against_body([1.1, 64.0, 0.5], [1.2, 65.62, 0.5]));
    assert!(!placed_against_body([1.1, 64.0, 0.5], [-0.5, 65.62, 0.5]));
    assert!(!placed_against_body(
        [1.1, 64.0, 0.5],
        [f32::NAN, 65.62, 0.5]
    ));
    assert!(!placed_against_body(
        [1.1, 64.0, 0.5],
        [f32::INFINITY, 65.62, 0.5]
    ));
}

fn bit(flag: u32) -> u128 {
    1_u128 << flag
}

#[test]
fn tracks_pose_from_input_flags() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    assert_eq!(session.pose(), Pose::default());
    session.handle(
        flight(
            bit(INPUT_START_SNEAKING)
                | bit(INPUT_START_SPRINTING)
                | bit(INPUT_START_SWIMMING)
                | bit(INPUT_START_GLIDING)
                | bit(INPUT_START_CRAWLING),
        ),
        &mut out,
    );
    assert_eq!(
        session.pose(),
        Pose {
            sneaking: true,
            sprinting: true,
            swimming: true,
            gliding: false,
            crawling: true,
            using_item: false,
            burning: false,
        }
    );
    session.handle(flight(0), &mut out);
    assert!(session.pose().sneaking && session.pose().sprinting);
    session.handle(
        flight(
            bit(INPUT_STOP_SNEAKING)
                | bit(INPUT_STOP_SPRINTING)
                | bit(INPUT_STOP_SWIMMING)
                | bit(INPUT_STOP_GLIDING)
                | bit(INPUT_STOP_CRAWLING),
        ),
        &mut out,
    );
    assert_eq!(session.pose(), Pose::default());
}

#[test]
fn stands_up_when_sneaking_stops_while_the_key_is_still_reported() {
    const SNEAKING_KEY: u32 = 8;
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    session.handle(
        flight(bit(SNEAKING_KEY) | bit(INPUT_START_SNEAKING)),
        &mut out,
    );
    assert!(session.pose().sneaking);
    session.handle(
        flight(bit(SNEAKING_KEY) | bit(INPUT_STOP_SNEAKING)),
        &mut out,
    );
    assert!(!session.pose().sneaking);
    session.handle(flight(bit(SNEAKING_KEY)), &mut out);
    assert!(!session.pose().sneaking);
}

#[test]
fn reports_arm_swings_once_per_packet() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut out = Vec::new();
    assert!(
        session
            .handle(flight(bit(INPUT_MISSED_SWING)), &mut out)
            .swung
    );
    assert!(!session.handle(flight(0), &mut out).swung);
    let outcome = session.handle(
        input(
            [0.5, 65.62, 0.5],
            vec![BlockAction {
                action: BLOCK_ACTION_START_BREAK,
                position: [3, 63, 3],
                face: 1,
            }],
        ),
        &mut out,
    );
    assert!(outcome.swung);
    assert_eq!(outcome.changed, vec![[3, 63, 3]]);
    assert_eq!(outcome.effects.len(), 1);
}

fn equipment_catalog() -> SpawnCatalog {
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
    SpawnCatalog {
        creative: Arc::new(CreativeContent {
            groups: Vec::new(),
            items: vec![
                item(1, 101),
                item(2, 102),
                item(3, 103),
                item(4, 104),
                item(5, 105),
            ],
            shield_runtime_id: 103,
        }),
        stack_sizes: Arc::new(ItemStackSizes::new(BTreeMap::from([
            (101, 1),
            (102, 1),
            (103, 1),
        ]))),
        equipment: Arc::new(EquipmentSlots::new(BTreeMap::from([
            (101, EquipmentSlot::Head),
            (102, EquipmentSlot::Feet),
            (103, EquipmentSlot::Offhand),
            (104, EquipmentSlot::Head),
        ]))),
        blocks: blocks(),
        ..SpawnCatalog::default()
    }
}

fn equipment_inventory() -> PlayerInventory {
    PlayerInventory::new(&equipment_catalog(), GameMode::Creative)
}

fn snapshot(inventory: &PlayerInventory) -> Vec<ItemInstance> {
    let mut items = inventory.instances();
    items.extend(inventory.armour());
    items.push(inventory.offhand());
    items
}

fn worn(inventory: &PlayerInventory) -> [i32; 4] {
    inventory.armour().map(|item| item.stack.network_id)
}

#[test]
fn equipment_only_enters_its_own_slot() {
    let mut inventory = equipment_inventory();
    let helmet = accepted(&mut inventory, &pick_count(-1, 1, 1, slot(ARMOUR, 0, 0)));
    assert_eq!(helmet[0].container, ARMOUR);
    assert_eq!(helmet[0].slots, [info(0, 1, 2)]);
    let shield = accepted(&mut inventory, &pick_count(-3, 3, 1, slot(OFFHAND, 1, 0)));
    assert_eq!(shield[0].container, OFFHAND);
    assert_eq!(shield[0].slots, [info(1, 1, 4)]);
    assert_eq!(worn(&inventory), [101, 0, 0, 0]);
    assert_eq!(inventory.offhand().stack.network_id, 103);

    let before = snapshot(&inventory);
    for (creative_id, destination) in [
        (1, slot(ARMOUR, 3, 0)),
        (2, slot(ARMOUR, 1, 0)),
        (5, slot(ARMOUR, 2, 0)),
        (3, slot(ARMOUR, 1, 0)),
        (2, slot(ARMOUR, 4, 0)),
        (3, slot(OFFHAND, 2, 0)),
    ] {
        let response = inventory.handle(&pick_count(-5, creative_id, 1, destination));
        assert_eq!(response.outcome, StackOutcome::Rejected);
        assert_eq!(snapshot(&inventory), before);
    }
}

#[test]
fn offhand_rejects_items_that_do_not_allow_it() {
    let mut inventory = equipment_inventory();
    for creative_id in [1, 2, 4, 5] {
        let response = inventory.handle(&pick_count(-1, creative_id, 1, slot(OFFHAND, 1, 0)));
        assert_eq!(response.outcome, StackOutcome::Rejected);
    }
    assert_eq!(inventory.offhand(), ItemInstance::empty());
}

#[test]
fn armour_slots_hold_a_single_item() {
    let mut inventory = equipment_inventory();
    let both = pick_count(-1, 4, 2, slot(ARMOUR, 0, 0));
    assert_eq!(inventory.handle(&both).outcome, StackOutcome::Rejected);
    accepted(&mut inventory, &pick_count(-1, 4, 1, slot(ARMOUR, 0, 0)));
    let id = inventory.armour()[0].stack_id;
    let second = pick_count(-3, 4, 1, slot(ARMOUR, 0, id));
    assert_eq!(inventory.handle(&second).outcome, StackOutcome::Rejected);
    assert_eq!(inventory.armour()[0].stack.count, 1);
}

#[test]
fn swaps_check_both_sides_of_an_equipment_slot() {
    let mut inventory = equipment_inventory();
    accepted(&mut inventory, &pick_count(-1, 1, 1, slot(ARMOUR, 0, 0)));
    accepted(&mut inventory, &pick_count(-3, 2, 1, slot(HOTBAR, 0, 0)));
    accepted(&mut inventory, &pick_count(-5, 4, 1, slot(HOTBAR, 1, 0)));
    let helmet = inventory.armour()[0].stack_id;
    let ids: Vec<i32> = inventory
        .instances()
        .iter()
        .map(|item| item.stack_id)
        .collect();
    let before = snapshot(&inventory);
    let swap = |source, destination| {
        request(
            -7,
            vec![StackAction::Swap {
                source,
                destination,
            }],
        )
    };
    for wrong in [
        swap(slot(HOTBAR, 0, ids[0]), slot(ARMOUR, 0, helmet)),
        swap(slot(ARMOUR, 0, helmet), slot(HOTBAR, 0, ids[0])),
    ] {
        assert_eq!(inventory.handle(&wrong).outcome, StackOutcome::Rejected);
        assert_eq!(snapshot(&inventory), before);
    }
    accepted(
        &mut inventory,
        &swap(slot(HOTBAR, 1, ids[1]), slot(ARMOUR, 0, helmet)),
    );
    assert_eq!(worn(&inventory), [104, 0, 0, 0]);
    assert_eq!(inventory.slot(1).map(|item| item.network_id), Some(101));
}

fn contents(out: &[GamePacket], window: u32) -> Vec<&InventoryContent> {
    out.iter()
        .filter_map(|packet| match packet {
            GamePacket::InventoryContent(content) if content.window == window => {
                Some(content.as_ref())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn right_click_wears_the_held_armour_and_swaps_it() {
    let mut player = Player::new(
        PlaySettings {
            runtime_id: 1,
            game_mode: GameMode::Creative,
            position: [0.5, 64.0, 0.5],
            chunk_radius: 4,
            max_chunk_radius: 8,
        },
        &equipment_catalog(),
        world(),
    );
    let mut out = Vec::new();
    let give = |player: &mut Player, id: i32, creative_id: u32| {
        let picked = pick_count(id, creative_id, 1, slot(HOTBAR, 0, 0));
        player.handle(GamePacket::ItemStackRequest(vec![picked]), &mut Vec::new());
    };
    give(&mut player, -1, 1);
    let first = player.inventory().instances()[0].clone();
    player.handle(use_item(USE_ITEM_CLICK_AIR, [0, 0, 0], 0, 102), &mut out);
    assert_eq!(worn(player.inventory()), [0; 4]);

    out.clear();
    player.handle(use_item(USE_ITEM_CLICK_AIR, [0, 0, 0], 0, 101), &mut out);
    assert_eq!(player.inventory().armour()[0], first);
    assert_eq!(player.inventory().held(), None);
    let armour = contents(&out, WINDOW_ARMOUR);
    assert_eq!(armour.len(), 2);
    assert_eq!(armour[0].items, vec![ItemInstance::empty(); 4]);
    assert_eq!(armour[1].items[0], first);
    assert_eq!(contents(&out, WINDOW_INVENTORY).len(), 1);

    give(&mut player, -3, 1);
    let second = player.inventory().instances()[0].clone();
    assert_ne!(second.stack_id, first.stack_id);
    player.handle(use_item(USE_ITEM_CLICK_AIR, [0, 0, 0], 0, 101), &mut out);
    assert_eq!(player.inventory().armour()[0], second);
    assert_eq!(player.inventory().instances()[0], first);

    out.clear();
    let take_off = request(
        -5,
        vec![StackAction::Take {
            count: 1,
            source: slot(ARMOUR, 0, second.stack_id),
            destination: slot(HOTBAR, 1, 0),
        }],
    );
    player.handle(GamePacket::ItemStackRequest(vec![take_off]), &mut out);
    assert_eq!(worn(player.inventory()), [0; 4]);
    assert_eq!(player.inventory().instances()[1], second);
}

#[test]
fn a_new_view_fills_in_less_than_a_second_and_a_walk_sends_few_chunks() {
    for radius in [4, 8, 12] {
        let mut view = ChunkView::new([0, 0], radius, -1);
        let mut ticks = 0;
        while !view.pending().is_empty() {
            assert!(view.next_batch(usize::MAX, |_| true).len() <= MAX_CHUNKS_PER_TICK);
            ticks += 1;
        }
        assert!(ticks < 20, "{radius}: {ticks}");
        for step in 1..=3 {
            assert!(view.move_to([step, 0]));
            while !view.pending().is_empty() {
                assert!(view.next_batch(usize::MAX, |_| true).len() <= CHUNKS_PER_TICK + 2);
            }
        }
    }
}

#[test]
fn a_client_cannot_ask_for_the_whole_view_again_and_again() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut sent = 0;
    let mut radius = 0;
    for _ in 0..200 {
        let mut out = Vec::new();
        for radius in [1, 8] {
            let request = RequestChunkRadius {
                radius,
                max_radius: 8,
            };
            session.handle(GamePacket::RequestChunkRadius(request), &mut out);
        }
        session.tick(&mut out);
        sent += chunk_packets(&out).len();
        let answers = out.iter().filter_map(|packet| match packet {
            GamePacket::ChunkRadiusUpdated(updated) => Some(updated.radius),
            _ => None,
        });
        radius = answers.last().unwrap_or(radius);
    }
    assert!(sent <= circle([0, 0], 8).len() * 11, "{sent}");
    assert_eq!(radius, 8);
}

#[test]
fn a_view_never_sends_more_chunks_than_it_is_allowed() {
    let mut view = ChunkView::new([0, 0], 8, -1);
    assert!(view.next_batch(0, |_| true).is_empty());
    assert_eq!(view.next_batch(1, |_| true), [[0, 0]]);
    assert_eq!(view.next_batch(3, |_| true).len(), 3);
}

#[test]
fn chunks_that_are_not_loaded_wait_without_blocking_the_others() {
    let mut view = ChunkView::new([0, 0], 2, 0);
    let total = view.pending().len();
    let sent = view.next_batch(usize::MAX, |chunk| chunk != [1, 0] && chunk != [0, 1]);
    assert_eq!(sent.len(), CHUNKS_PER_TICK);
    assert_eq!(view.pending().len(), total - CHUNKS_PER_TICK);
    assert!(view.pending().starts_with(&[[0, 1], [1, 0]]));
    assert!(!view.is_sent([1, 0]));
    assert!(view.next_batch(usize::MAX, |_| false).is_empty());
}

fn windows(session: &mut Player) -> Vec<(u32, Vec<ItemInstance>)> {
    let mut out = Vec::new();
    session
        .session
        .resend_inventory(&session.containers, &mut out);
    out.into_iter()
        .filter_map(|packet| match packet {
            GamePacket::InventoryContent(content) => Some((content.window, content.items)),
            _ => None,
        })
        .collect()
}

fn hold_on_cursor(session: &mut Player, request_id: i32, creative_id: u32, count: u8) {
    let picked = pick_count(request_id, creative_id, count, slot(CURSOR, 0, 0));
    session.handle(GamePacket::ItemStackRequest(vec![picked]), &mut Vec::new());
    assert!(session.inventory().cursor().is_some());
}

#[test]
fn resends_the_inventory_once_after_rejected_requests() {
    let mut session = stone_session();
    hold_on_cursor(&mut session, -3, 2, 5);
    assert!(windows(&mut session).is_empty());

    let stale = take(-5, slot(HOTBAR, 0, 99), slot(HOTBAR, 1, 0));
    let packet = GamePacket::ItemStackRequest(vec![stale.clone(), stale.clone()]);
    session.handle(packet, &mut Vec::new());
    let GamePacket::PlayerAuthInput(mut embedded) = input([0.5, 65.62, 0.5], Vec::new()) else {
        unreachable!("input builds an auth input");
    };
    embedded.stack_request = Some(stale);
    session.handle(GamePacket::PlayerAuthInput(embedded), &mut Vec::new());

    let sent = windows(&mut session);
    let sizes: Vec<(u32, usize)> = sent.iter().map(|(id, items)| (*id, items.len())).collect();
    assert_eq!(
        sizes,
        [
            (WINDOW_INVENTORY, INVENTORY_SLOTS),
            (WINDOW_ARMOUR, 4),
            (WINDOW_ARMOUR, 4),
            (WINDOW_INTERFACE, INTERFACE_SLOTS),
            (WINDOW_OFFHAND, 1),
        ]
    );
    assert_eq!(sent[0].1, session.inventory().instances());
    let cursor = &sent[3].1[0];
    assert_eq!((cursor.stack.network_id, cursor.stack.count), (3, 5));
    assert_ne!(cursor.stack_id, 0);
    assert!(
        sent[3].1[1..]
            .iter()
            .all(|item| *item == ItemInstance::empty())
    );
    assert!(windows(&mut session).is_empty());
}

fn close(window: u8) -> GamePacket {
    GamePacket::ContainerClose(ContainerClose {
        window,
        container_type: 0xff,
        server_side: false,
    })
}

#[test]
fn closing_the_inventory_returns_the_cursor_item() {
    for window in [0, 0xff] {
        let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
        let picked = pick_count(-1, 1, 60, slot(HOTBAR, 3, 0));
        session.handle(GamePacket::ItemStackRequest(vec![picked]), &mut Vec::new());
        hold_on_cursor(&mut session, -3, 1, 10);
        session.handle(close(window), &mut Vec::new());
        assert_eq!(session.inventory().cursor(), None);
        let count = |index| session.inventory().slot(index).map(|item| item.count);
        assert_eq!((count(3), count(0), count(1)), (Some(64), Some(6), None));
        assert_eq!(windows(&mut session).len(), 5);
        session.handle(close(window), &mut Vec::new());
        assert!(windows(&mut session).is_empty());
    }
}

#[test]
fn closing_another_window_keeps_the_cursor_item() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    hold_on_cursor(&mut session, -1, 1, 10);
    session.handle(close(7), &mut Vec::new());
    assert!(session.inventory().cursor().is_some());
}

#[test]
fn the_inventory_opens_again_after_the_client_could_not_show_it() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let open = GamePacket::Interact(Interact {
        action: 6,
        target_runtime_id: 1,
        position: None,
    });
    session.handle(open.clone(), &mut Vec::new());
    session.handle(close(0xff), &mut Vec::new());
    let mut out = Vec::new();
    session.handle(open, &mut out);
    assert!(matches!(out.as_slice(), [GamePacket::ContainerOpen(_)]));
}

#[test]
fn a_cursor_item_without_room_is_not_lost() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    for index in 0..36 {
        let picked = pick(-1 - 2 * i32::from(index), 1, slot(12, index, 0));
        accepted(&mut inventory, &picked);
    }
    accepted(&mut inventory, &pick_count(-101, 2, 7, slot(CURSOR, 0, 0)));
    let before = inventory.instances();
    assert!(inventory.return_cursor());
    assert_eq!(inventory.instances(), before);
    assert_eq!(inventory.cursor().map(|item| item.count), Some(7));
}

#[test]
fn a_returned_cursor_item_follows_the_maximum_stack_size() {
    let mut inventory = PlayerInventory::new(&catalog(), GameMode::Creative);
    accepted(&mut inventory, &pick_count(-1, 3, 12, slot(HOTBAR, 0, 0)));
    accepted(&mut inventory, &pick_count(-3, 3, 9, slot(CURSOR, 0, 0)));
    assert!(inventory.return_cursor());
    let count = |index| inventory.slot(index).map(|item| item.count);
    assert_eq!((count(0), count(1), count(2)), (Some(16), Some(5), None));
    let items = inventory.instances();
    assert_ne!(items[0].stack_id, items[1].stack_id);
    let stale = take(-5, slot(HOTBAR, 0, -1), slot(HOTBAR, 5, 0));
    assert_eq!(inventory.handle(&stale).outcome, StackOutcome::Rejected);
}

#[test]
fn endless_stack_requests_are_refused_until_time_passes() {
    let mut session = session_at([0.5, 64.0, 0.5], GameMode::Creative);
    let mut accepted = |count: usize| {
        let requests = vec![request(-1, Vec::new()); count];
        let mut out = Vec::new();
        session.handle(GamePacket::ItemStackRequest(requests), &mut out);
        let responses = out.into_iter().find_map(|packet| match packet {
            GamePacket::ItemStackResponse(responses) => Some(responses),
            _ => None,
        });
        let responses = responses.unwrap_or_default();
        assert_eq!(responses.len(), count);
        let accepted = responses.into_iter();
        let accepted = accepted
            .filter(|response| matches!(response.outcome, StackOutcome::Accepted(_)))
            .count();
        session.tick(&mut Vec::new());
        accepted
    };
    assert_eq!(accepted(200), 128);
    assert_eq!(accepted(200), 8);
}
