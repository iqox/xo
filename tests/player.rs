use std::sync::Arc;

use xo_player::{INVENTORY_SLOTS, PlaySession, PlayerInventory};
use xo_protocol::{
    ContainerClose, ContainerSlots, CreativeContent, CreativeItem, GamePacket, HeldItem, Interact,
    ItemStack, MobEquipment, SlotInfo, SlotRef, StackAction, StackOutcome, StackRequest,
};

const STONE: i32 = -2_144_268_767;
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
    let mut session = PlaySession::new(1, [0.5, 65.62, -2.5], creative());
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
    let mut session = PlaySession::new(1, [0.0, 64.0, 0.0], creative());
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
