#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod chunks;
mod inventory;
mod session;

pub use chunks::{CHUNKS_PER_INPUT, ChunkView};
pub use inventory::{
    CREATED_OUTPUT_SLOT, HOTBAR_SLOTS, INVENTORY_SLOTS, MAX_STACK_SIZE, PlayerInventory,
};
pub use session::{
    ARMOUR_SLOTS, OFFHAND_SLOTS, PlaySession, PlaySettings, WINDOW_ARMOUR, WINDOW_INVENTORY,
    WINDOW_OFFHAND,
};
