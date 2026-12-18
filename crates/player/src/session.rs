use std::sync::Arc;

use xo_protocol::{
    CONTAINER_TYPE_INVENTORY, ContainerClose, ContainerOpen, CreativeContent, GamePacket,
    INTERACT_OPEN_INVENTORY, InventoryContent, ItemInstance,
};

use crate::inventory::PlayerInventory;

pub const WINDOW_INVENTORY: u32 = 0;
pub const WINDOW_OFFHAND: u32 = 119;
pub const WINDOW_ARMOUR: u32 = 120;
pub const OFFHAND_SLOTS: usize = 1;
pub const ARMOUR_SLOTS: usize = 4;

#[derive(Debug)]
pub struct PlaySession {
    runtime_id: u64,
    position: [f32; 3],
    inventory: PlayerInventory,
    inventory_open: bool,
}

impl PlaySession {
    #[must_use]
    pub fn new(runtime_id: u64, position: [f32; 3], creative: Arc<CreativeContent>) -> Self {
        Self {
            runtime_id,
            position,
            inventory: PlayerInventory::new(creative),
            inventory_open: false,
        }
    }

    #[must_use]
    pub fn inventory(&self) -> &PlayerInventory {
        &self.inventory
    }

    #[must_use]
    pub fn is_inventory_open(&self) -> bool {
        self.inventory_open
    }

    pub fn start(&self, out: &mut Vec<GamePacket>) {
        let shield_runtime_id = self.inventory.shield_runtime_id();
        out.push(GamePacket::InventoryContent(Box::new(InventoryContent {
            window: WINDOW_INVENTORY,
            items: self.inventory.instances(),
            shield_runtime_id,
        })));
        for (window, slots) in [
            (WINDOW_OFFHAND, OFFHAND_SLOTS),
            (WINDOW_ARMOUR, ARMOUR_SLOTS),
        ] {
            out.push(GamePacket::InventoryContent(Box::new(InventoryContent {
                window,
                items: vec![ItemInstance::empty(); slots],
                shield_runtime_id,
            })));
        }
    }

    pub fn handle(&mut self, packet: GamePacket, out: &mut Vec<GamePacket>) {
        match packet {
            GamePacket::Interact(interact)
                if interact.action == INTERACT_OPEN_INVENTORY && !self.inventory_open =>
            {
                self.inventory_open = true;
                out.push(GamePacket::ContainerOpen(ContainerOpen {
                    window: 0,
                    container_type: CONTAINER_TYPE_INVENTORY,
                    position: self.block_position(),
                    entity_unique_id: -1,
                }));
            }
            GamePacket::ContainerClose(close) => {
                if close.window == 0 {
                    self.inventory_open = false;
                }
                out.push(GamePacket::ContainerClose(ContainerClose {
                    window: close.window,
                    container_type: close.container_type,
                    server_side: false,
                }));
            }
            GamePacket::MobEquipment(equipment)
                if equipment.runtime_id == self.runtime_id && equipment.window == 0 =>
            {
                self.inventory.select(equipment.hotbar_slot);
            }
            GamePacket::ItemStackRequest(requests) => {
                let responses = requests
                    .iter()
                    .map(|request| self.inventory.handle(request))
                    .collect();
                out.push(GamePacket::ItemStackResponse(responses));
            }
            _ => {}
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn block_position(&self) -> [i32; 3] {
        self.position
            .map(|axis| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
    }
}
