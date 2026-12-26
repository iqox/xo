use std::collections::BTreeMap;

use xo_nbt::NbtTag;
use xo_protocol::{
    BlockPalette, BlockState, SOUND_BERRIES_PICKED, SOUND_BUTTON_PRESS, SOUND_BUTTON_RELEASE,
    SOUND_DOOR_CLOSE, SOUND_DOOR_OPEN, SOUND_FENCE_GATE_CLOSE, SOUND_FENCE_GATE_OPEN,
    SOUND_POWER_OFF, SOUND_POWER_ON, SOUND_TRAPDOOR_CLOSE, SOUND_TRAPDOOR_OPEN,
};

use crate::placement::{CARDINAL_DIRECTION, Direction, UPPER_HALF, integer, is_door, text};
use crate::support::is_set;

pub const WOODEN_BUTTON_TICKS: u64 = 30;
pub const STONE_BUTTON_TICKS: u64 = 20;

const OPEN: &str = "open_bit";
const PRESSED: &str = "button_pressed_bit";
const NO_SOUND_DATA: i32 = -1;
const GROWTH: &str = "growth";
const FIRST_BERRIES: i32 = 2;
const PICKED_BUSH: i32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UsedBlock {
    pub block: u32,
    pub sound: &'static str,
    pub data: i32,
}

#[must_use]
pub fn used_block(palette: &BlockPalette, block: u32, yaw: f32) -> Option<UsedBlock> {
    let state = palette.state(block)?;
    let name = state.name.strip_prefix("minecraft:")?;
    if name.ends_with("_button") {
        return with_pressed(palette, state, true);
    }
    if is_berry_bush(name) {
        return picked(palette, state);
    }
    let (opening, closing) = match name {
        "iron_door" | "iron_trapdoor" => return None,
        "lever" => (SOUND_POWER_ON, SOUND_POWER_OFF),
        _ if is_door(name) => (SOUND_DOOR_OPEN, SOUND_DOOR_CLOSE),
        _ if name.ends_with("trapdoor") => (SOUND_TRAPDOOR_OPEN, SOUND_TRAPDOOR_CLOSE),
        _ if name.ends_with("fence_gate") => (SOUND_FENCE_GATE_OPEN, SOUND_FENCE_GATE_CLOSE),
        _ => return None,
    };
    let opens = !is_set(&state.states, OPEN);
    let mut states = with_open(&state.states, opens);
    if opens && name.ends_with("fence_gate") {
        turn_away(&mut states, yaw);
    }
    let block = palette.hash(&state.name, &states)?;
    Some(UsedBlock {
        block,
        sound: if opens { opening } else { closing },
        data: if name == "lever" {
            NO_SOUND_DATA
        } else {
            block.cast_signed()
        },
    })
}

pub(crate) fn is_berry_bush(name: &str) -> bool {
    name.trim_start_matches("minecraft:") == "sweet_berry_bush"
}

fn picked(palette: &BlockPalette, bush: &BlockState) -> Option<UsedBlock> {
    let mut states = bush.states.clone();
    let growth = states.get_mut(GROWTH)?;
    if integer(growth)? < FIRST_BERRIES {
        return None;
    }
    *growth = NbtTag::Int(PICKED_BUSH);
    Some(UsedBlock {
        block: palette.hash(&bush.name, &states)?,
        sound: SOUND_BERRIES_PICKED,
        data: NO_SOUND_DATA,
    })
}

pub(crate) fn pressed_ticks(palette: &BlockPalette, block: u32) -> Option<u64> {
    let state = palette.state(block)?;
    let is_pressed = state.name.ends_with("_button") && is_set(&state.states, PRESSED);
    is_pressed.then_some(match state.name.as_str() {
        "minecraft:stone_button" | "minecraft:polished_blackstone_button" => STONE_BUTTON_TICKS,
        _ => WOODEN_BUTTON_TICKS,
    })
}

pub(crate) fn released_button(palette: &BlockPalette, block: u32) -> Option<UsedBlock> {
    pressed_ticks(palette, block)?;
    with_pressed(palette, palette.state(block)?, false)
}

fn with_pressed(
    palette: &BlockPalette,
    button: &BlockState,
    is_pressed: bool,
) -> Option<UsedBlock> {
    let mut states = button.states.clone();
    states.insert(PRESSED.to_owned(), NbtTag::Byte(i8::from(is_pressed)));
    let block = palette.hash(&button.name, &states)?;
    Some(UsedBlock {
        block,
        sound: if is_pressed {
            SOUND_BUTTON_PRESS
        } else {
            SOUND_BUTTON_RELEASE
        },
        data: block.cast_signed(),
    })
}

pub(crate) fn is_other_half(palette: &BlockPalette, door: u32, other: u32, is_above: bool) -> bool {
    let is_upper = |block| {
        palette
            .state(block)
            .filter(|state| is_door(&state.name))
            .map(|state| is_set(&state.states, UPPER_HALF))
    };
    is_upper(door) == Some(!is_above) && is_upper(other) == Some(is_above)
}

pub(crate) fn opened_like(palette: &BlockPalette, half: u32, used: u32) -> Option<u32> {
    let half = palette.state(half)?;
    let used = palette.state(used)?;
    if half.name != used.name || !is_door(&half.name) {
        return None;
    }
    let states = with_open(&half.states, is_set(&used.states, OPEN));
    palette.hash(&half.name, &states)
}

fn with_open(states: &BTreeMap<String, NbtTag>, is_open: bool) -> BTreeMap<String, NbtTag> {
    let mut states = states.clone();
    states.insert(OPEN.to_owned(), NbtTag::Byte(i8::from(is_open)));
    states
}

fn turn_away(gate: &mut BTreeMap<String, NbtTag>, yaw: f32) {
    let facing = Direction::from_yaw(yaw);
    let faces_player =
        gate.get(CARDINAL_DIRECTION).and_then(NbtTag::as_str) == Some(facing.opposite().name());
    if faces_player {
        gate.insert(CARDINAL_DIRECTION.to_owned(), text(facing.name()));
    }
}
