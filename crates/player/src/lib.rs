#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod chunks;
mod inventory;
mod level;
mod placement;
mod session;

pub use chunks::{CHUNKS_PER_INPUT, ChunkView};
pub use inventory::{CREATED_OUTPUT_SLOT, HOTBAR_SLOTS, INVENTORY_SLOTS, PlayerInventory};
pub use level::{
    LOW_POSE_HEIGHT, Level, LevelEvent, LevelSettings, PlayerId, PlayerProfile, SNEAKING_HEIGHT,
};
pub use placement::{
    REPLACEABLE_BLOCKS, completed_slab, is_replaceable, merged_slab, oriented_block,
};
pub use session::{
    ARMOUR_SLOTS, MAX_AIR_SUPPLY, MAX_CLICK_DRIFT, MAX_MOVE_DISTANCE, OFFHAND_SLOTS, PlayOutcome,
    PlaySession, PlaySettings, Pose, RESYNC_DISTANCE, WINDOW_ARMOUR, WINDOW_INVENTORY,
    WINDOW_OFFHAND, block_update,
};
