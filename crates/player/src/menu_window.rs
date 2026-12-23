use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{
    BlockActorData, BlockPalette, CONTAINER_BARREL, CONTAINER_LEVEL_ENTITY, CONTAINER_TYPE_CHEST,
    ContainerClose, ContainerOpen, GamePacket, ItemInstance, NetworkStackLatency, SlotRef,
    StackAction, StackRequest, UPDATE_BLOCK_NETWORK, UpdateBlock,
};
use xo_world::{MAX_Y, MIN_Y, World};

use crate::chest_menu::{ChestContent, Rows};
use crate::session::block_updates;

const CHEST: &str = "minecraft:chest";
const DEPTH: i32 = 4;
const LAST_IN_CHUNK: i32 = 15;
const FIRST_STACK_ID: i32 = 0x7000_0000;
const ANSWER_PATIENCE_TICKS: u8 = 10;
const TICKS_BETWEEN_ATTEMPTS: u8 = 10;
const MAX_ATTEMPTS: u8 = 20;
const PROBE_TIMESTAMP: u64 = 1_000;

#[derive(Debug)]
pub(crate) struct MenuWindow {
    pub(crate) id: u32,
    pub(crate) window: u8,
    title: String,
    rows: Rows,
    items: Vec<ItemInstance>,
    blocks: Vec<[i32; 3]>,
    opens_in: Option<u8>,
    attempts: u8,
}

impl MenuWindow {
    pub(crate) fn place(
        id: u32,
        window: u8,
        content: ChestContent,
        feet: [i32; 3],
        palette: &BlockPalette,
        out: &mut Vec<GamePacket>,
    ) -> Option<Self> {
        let chest = palette.default_state(CHEST)?;
        let blocks = hidden_place(feet, content.rows)?;
        for (index, position) in blocks.iter().copied().enumerate() {
            let partner = blocks.iter().copied().find(|other| *other != position);
            out.push(GamePacket::UpdateBlock(UpdateBlock {
                position,
                block: chest,
                flags: UPDATE_BLOCK_NETWORK,
                layer: 0,
            }));
            out.push(GamePacket::BlockActorData(BlockActorData {
                position,
                data: chest_data(position, &content.title, partner, index == 0),
            }));
        }
        out.push(GamePacket::NetworkStackLatency(NetworkStackLatency {
            timestamp: PROBE_TIMESTAMP,
            needs_response: true,
        }));
        Some(Self {
            id,
            window,
            items: instances(&content),
            title: content.title,
            rows: content.rows,
            blocks,
            opens_in: Some(ANSWER_PATIENCE_TICKS),
            attempts: 0,
        })
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn items(&self) -> &[ItemInstance] {
        &self.items
    }

    pub(crate) fn is_open(&self) -> bool {
        self.opens_in.is_none()
    }

    pub(crate) fn looks_like(&self, content: &ChestContent) -> bool {
        self.title == content.title && self.rows == content.rows
    }

    pub(crate) fn refill(&mut self, id: u32, content: &ChestContent) {
        self.id = id;
        self.items = instances(content);
    }

    pub(crate) fn client_is_ready(&mut self) {
        if self.opens_in.is_some() && self.attempts == 0 {
            self.opens_in = Some(0);
        }
    }

    pub(crate) fn pass_tick(&mut self) {
        self.opens_in = self.opens_in.map(|ticks| ticks.saturating_sub(1));
    }

    pub(crate) fn open_if_due(&mut self) -> Option<GamePacket> {
        self.opens_in.take_if(|ticks| *ticks == 0)?;
        self.attempts += 1;
        Some(GamePacket::ContainerOpen(ContainerOpen {
            window: self.window,
            container_type: CONTAINER_TYPE_CHEST,
            position: self.blocks.first().copied()?,
            entity_unique_id: -1,
        }))
    }

    pub(crate) fn try_again(&mut self) -> bool {
        let may_retry = self.attempts < MAX_ATTEMPTS;
        if may_retry {
            self.opens_in = Some(TICKS_BETWEEN_ATTEMPTS);
        }
        may_retry
    }

    pub(crate) fn close(&self) -> GamePacket {
        GamePacket::ContainerClose(ContainerClose {
            window: self.window,
            container_type: CONTAINER_TYPE_CHEST,
            server_side: true,
        })
    }

    pub(crate) fn restore(&self, world: &World, out: &mut Vec<GamePacket>) {
        let updates = self.blocks.iter().map(|block| block_updates(world, *block));
        out.extend(updates.flatten());
    }
}

pub(crate) fn clicked_slot(request: &StackRequest) -> Option<usize> {
    request.actions.iter().find_map(|action| {
        let [source, destination] = match action {
            StackAction::Take {
                source,
                destination,
                ..
            }
            | StackAction::Place {
                source,
                destination,
                ..
            }
            | StackAction::Swap {
                source,
                destination,
            } => [Some(source), Some(destination)],
            StackAction::Drop { source, .. }
            | StackAction::Destroy { source, .. }
            | StackAction::Consume { source, .. } => [Some(source), None],
            _ => [None, None],
        };
        let is_menu =
            |slot: &&SlotRef| matches!(slot.container, CONTAINER_LEVEL_ENTITY | CONTAINER_BARREL);
        let clicked = source.filter(is_menu).or(destination.filter(is_menu))?;
        Some(usize::from(clicked.slot))
    })
}

fn hidden_place([x, y, z]: [i32; 3], rows: Rows) -> Option<Vec<[i32; 3]>> {
    let below = y.checked_sub(DEPTH).filter(|below| *below >= MIN_Y);
    let y = below.or(y.checked_add(DEPTH))?.clamp(MIN_Y, MAX_Y);
    let beside = if x & LAST_IN_CHUNK == LAST_IN_CHUNK {
        x - 1
    } else {
        x + 1
    };
    Some(match rows {
        Rows::Three => vec![[x, y, z]],
        Rows::Six => vec![[x, y, z], [beside, y, z]],
    })
}

fn chest_data(
    [x, y, z]: [i32; 3],
    title: &str,
    partner: Option<[i32; 3]>,
    is_lead: bool,
) -> NbtTag {
    let mut data = BTreeMap::from([
        ("id".to_owned(), NbtTag::String("Chest".to_owned())),
        ("x".to_owned(), NbtTag::Int(x)),
        ("y".to_owned(), NbtTag::Int(y)),
        ("z".to_owned(), NbtTag::Int(z)),
        ("CustomName".to_owned(), NbtTag::String(title.to_owned())),
    ]);
    if let Some([x, _, z]) = partner {
        data.insert("pairx".to_owned(), NbtTag::Int(x));
        data.insert("pairz".to_owned(), NbtTag::Int(z));
        data.insert("pairlead".to_owned(), NbtTag::Byte(is_lead.into()));
    }
    NbtTag::Compound(data)
}

fn instances(content: &ChestContent) -> Vec<ItemInstance> {
    (0..content.rows.slots())
        .zip(FIRST_STACK_ID..)
        .map(|(slot, stack_id)| {
            let stack = content.items.get(&slot).cloned();
            stack.map_or(ItemInstance::empty(), |stack| ItemInstance {
                stack,
                stack_id,
            })
        })
        .collect()
}
