use xo_nbt::NbtTag;
use xo_protocol::{BlockPalette, ItemStack, SpawnCatalog};

use crate::stored_item::{StoredStack, read_stored};

const FRAMES: [(&str, &str); 2] = [
    ("minecraft:frame", "ItemFrame"),
    ("minecraft:glow_frame", "GlowItemFrame"),
];
const ITEM: &str = "Item";
const NAME: &str = "Name";
const COUNT: &str = "Count";
const ROTATION: &str = "ItemRotation";
const MAP_BIT: &str = "item_frame_map_bit";
const MAP: &str = "minecraft:filled_map";
const AIR: &str = "minecraft:air";
const EIGHTH: f32 = 45.0;

pub(crate) fn is_frame(name: &str) -> bool {
    FRAMES.iter().any(|(frame, _)| *frame == name)
}

pub(crate) fn frame_data(name: &str) -> Option<NbtTag> {
    let (_, id) = FRAMES.iter().find(|(frame, _)| *frame == name)?;
    let id = NbtTag::String((*id).to_owned());
    Some(NbtTag::Compound([("id".to_owned(), id)].into()))
}

pub(crate) fn framed(data: &NbtTag) -> Option<&NbtTag> {
    data.get(ITEM).filter(|item| {
        let name = item.get(NAME).and_then(NbtTag::as_str);
        let is_there = item.as_compound().is_some_and(|fields| !fields.is_empty());
        is_there
            && !matches!(name, Some("" | AIR))
            && item.get(COUNT).and_then(NbtTag::as_i8) != Some(0)
    })
}

pub(crate) fn framed_stack(
    data: &NbtTag,
    catalog: &SpawnCatalog,
) -> Result<Option<ItemStack>, UnknownItem> {
    match framed(data).map(|item| read_stored(item, catalog)) {
        None | Some(StoredStack::Empty) => Ok(None),
        Some(StoredStack::Known(stack)) => Ok(Some(stack)),
        Some(StoredStack::Unknown) => Err(UnknownItem),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct UnknownItem;

pub(crate) fn with_framed(data: &NbtTag, item: Option<NbtTag>) -> Option<NbtTag> {
    let mut fields = data.as_compound()?.clone();
    fields.remove(ITEM);
    fields.remove(ROTATION);
    if let Some(item) = item {
        fields.insert(ITEM.to_owned(), item);
        fields.insert(ROTATION.to_owned(), NbtTag::Float(0.0));
        fields.insert("ItemDropChance".to_owned(), NbtTag::Float(1.0));
    }
    Some(NbtTag::Compound(fields))
}

pub(crate) fn turned(data: &NbtTag) -> Option<NbtTag> {
    let eighths = match data.get(ROTATION) {
        Some(NbtTag::Float(degrees)) if degrees.is_finite() => {
            (degrees / EIGHTH).round().rem_euclid(8.0)
        }
        Some(NbtTag::Byte(eighths)) => f32::from(eighths.rem_euclid(8)),
        _ => 0.0,
    };
    let mut fields = data.as_compound()?.clone();
    let next = (eighths + 1.0).rem_euclid(8.0) * EIGHTH;
    fields.insert(ROTATION.to_owned(), NbtTag::Float(next));
    Some(NbtTag::Compound(fields))
}

pub(crate) fn showing(palette: &BlockPalette, frame: u32, item: Option<&NbtTag>) -> Option<u32> {
    let state = palette.state(frame)?;
    let name = item
        .and_then(|item| item.get(NAME))
        .and_then(NbtTag::as_str);
    let mut states = state.states.clone();
    let is_map = i8::from(name == Some(MAP));
    states.insert(MAP_BIT.to_owned(), NbtTag::Byte(is_map));
    palette.hash(&state.name, &states)
}
