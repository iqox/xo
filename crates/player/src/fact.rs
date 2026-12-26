use xo_protocol::{GameMode, ItemStack};

use crate::attempt::{BlockBreak, BlockPlacement, ChatLine};
use crate::combat::{Damage, Death};
use crate::display::Touch;
use crate::level::{PlayerId, PlayerProfile};
use crate::note::Note;
use crate::projectile::Impact;
use crate::station::{Craftwork, Station};
use crate::zone::Zone;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Click {
    pub block: Option<[i32; 3]>,
    pub face: u8,
    pub is_answered: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fact {
    Joined,
    Left(Box<PlayerProfile>),
    Said(ChatLine),
    Moved([f32; 3]),
    Jumped,
    Landed(f32),
    Sneaked(bool),
    Sprinted(bool),
    Flew(bool),
    Held(u8),
    ChangedMode(GameMode),
    Clicked(Click),
    ClickedPlayer(PlayerId),
    Touched(u64, Touch),
    Swung,
    Emoted(String),
    Broke(BlockBreak),
    Placed(BlockPlacement),
    Dropped(ItemStack),
    Consumed(ItemStack),
    Released(ItemStack, u8),
    PickedUp(ItemStack),
    Collected([i32; 3], ItemStack),
    Laid(Station),
    Crafted(Craftwork),
    Opened([i32; 3]),
    Closed([i32; 3]),
    Used([i32; 3]),
    Applied(Click),
    WroteSign([i32; 3]),
    Answered(u32, Option<String>),
    MenuClicked(u32, usize),
    MenuClosed(u32),
    Hurt(Damage),
    Died(Box<Death>),
    Respawned,
    CameraReturned,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum News {
    Of(PlayerId, Fact),
    Edited(Zone),
    CopyFailed { name: String, reason: String },
    Heard(Note),
    Landed(Impact),
}
