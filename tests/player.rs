use std::sync::Arc;

use xo_player::{INVENTORY_SLOTS, PlaySession, PlayerInventory};
use xo_protocol::{
    BlockAction, ContainerClose, ContainerSlots, CreativeContent, CreativeItem, GamePacket,
    HeldItem, Interact, InventoryTransaction, ItemStack, MobEquipment, PlayerAuthInput, SlotInfo,
    SlotRef, StackAction, StackOutcome, StackRequest, UPDATE_BLOCK_NETWORK, UseItem,
};
use xo_world::World;

const STONE: i32 = -2_144_268_767;
const STONE_HASH: u32 = 0x8031_0e21;
const AIR_HASH: u32 = 0x1234_5678;
const HOTBAR: u8 = 28;
const CURSOR: u8 = 59;
const CREATED: u8 = 60;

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
        items: vec![item(1, 1, STONE), item(2, 3, 77)],
        shield_runtime_id: 358,
    })
}

fn world() -> World {
    World::flat(AIR_HASH, STONE_HASH)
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
    request(
        id,
        vec![
            StackAction::CraftCreative {
                creative_id,
                crafts: 1,
            },
            StackAction::CraftResultsDeprecated,
            StackAction::Take {
                count: 64,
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
    }
}

#[test]
fn picks_a_full_stack_from_the_creative_inventory() {
    let mut inventory = PlayerInventory::new(creative());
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
    let mut inventory = PlayerInventory::new(creative());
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
    let mut inventory = PlayerInventory::new(creative());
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
    let mut inventory = PlayerInventory::new(creative());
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

#[test]
fn swaps_and_destroys_stacks() {
    let mut inventory = PlayerInventory::new(creative());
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
    let mut session = PlaySession::new(1, [0.5, 65.62, -2.5], creative(), world());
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
    let mut session = PlaySession::new(1, [0.0, 64.0, 0.0], creative(), world());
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

fn stone_session() -> PlaySession {
    let mut session = PlaySession::new(1, [0.5, 64.0, 0.5], creative(), world());
    let mut out = Vec::new();
    session.handle(
        GamePacket::ItemStackRequest(vec![pick(-1, 1, slot(HOTBAR, 0, 0))]),
        &mut out,
    );
    session
}

fn use_item(action: i32, position: [i32; 3], face: u8, network_id: i32) -> GamePacket {
    GamePacket::InventoryTransaction(InventoryTransaction {
        use_item: Some(UseItem {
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
        }),
    })
}

fn input(position: [f32; 3], block_actions: Vec<BlockAction>) -> GamePacket {
    GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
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
    assert_eq!(updates(&out), [([2, 64, -1], STONE_HASH)]);
    assert_eq!(session.world().block([2, 64, -1]), STONE_HASH);

    out.clear();
    session.handle(use_item(0, [2, 64, -1], 5, 1), &mut out);
    assert_eq!(updates(&out), [([3, 64, -1], STONE_HASH)]);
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
        let before = session.world().block(target);
        let mut out = Vec::new();
        session.handle(packet, &mut out);
        assert_eq!(
            updates(&out),
            [(target, before), (clicked, session.world().block(clicked))]
        );
        assert_eq!(session.world().block(target), before);
    }

    let mut empty_hand = PlaySession::new(1, [0.5, 64.0, 0.5], creative(), world());
    let mut out = Vec::new();
    empty_hand.handle(use_item(0, [2, 63, 2], 1, 0), &mut out);
    assert_eq!(updates(&out).len(), 2);
    assert_eq!(empty_hand.world().block([2, 64, 2]), AIR_HASH);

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
    assert_eq!(updates(&out), [([1, 63, 1], AIR_HASH)]);
    assert_eq!(session.world().block([1, 63, 1]), AIR_HASH);

    out.clear();
    session.handle(use_item(2, [-3, 63, 2], 1, 1), &mut out);
    assert_eq!(updates(&out), [([-3, 63, 2], AIR_HASH)]);

    out.clear();
    let far = BlockAction {
        action: 0,
        position: [30, 63, 0],
        face: 1,
    };
    session.handle(input([0.5, 65.62, 0.5], vec![far]), &mut out);
    assert_eq!(updates(&out), [([30, 63, 0], STONE_HASH)]);
    assert_eq!(session.world().block([30, 63, 0]), STONE_HASH);
}

#[test]
fn follows_the_player_position_from_auth_input() {
    let mut session = stone_session();
    let mut out = Vec::new();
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
    assert_eq!(session.world().block([30, 63, 0]), AIR_HASH);
}

#[test]
fn answers_stack_requests_embedded_in_auth_input() {
    let mut session = PlaySession::new(1, [0.5, 64.0, 0.5], creative(), world());
    let mut out = Vec::new();
    session.handle(
        GamePacket::PlayerAuthInput(Box::new(PlayerAuthInput {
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
