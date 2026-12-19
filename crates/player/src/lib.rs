#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod chunks;
mod inventory;
mod level;
mod placement;
mod session;

pub use chunks::{CHUNKS_PER_INPUT, ChunkView};
pub use inventory::{
    ARMOUR_SLOTS, CREATED_OUTPUT_SLOT, HOTBAR_SLOTS, INVENTORY_SLOTS, OFFHAND_PROTOCOL_SLOT,
    PlayerInventory,
};
pub use level::{
    LOW_POSE_HEIGHT, Level, LevelEvent, LevelSettings, PlayerId, PlayerProfile, SNEAKING_HEIGHT,
};
pub use placement::{
    REPLACEABLE_BLOCKS, completed_slab, is_replaceable, merged_slab, oriented_block,
};
pub use session::{
    MAX_AIR_SUPPLY, MAX_CLICK_DRIFT, MAX_MOVE_DISTANCE, PlayOutcome, PlaySession, PlaySettings,
    Pose, RESYNC_DISTANCE, WINDOW_ARMOUR, WINDOW_INVENTORY, WINDOW_OFFHAND, block_update,
};
