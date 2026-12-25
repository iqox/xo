use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{ItemStack, SpawnCatalog};

use crate::record::{
    BLOCK, COUNT, DAMAGE, NAME, RecordError, SLOT, TAG, created_block, current_item, stored_block,
    write_stack,
};

const ITEMS: &str = "Items";
const WAS_PICKED_UP: &str = "WasPickedUp";
const ADVENTURE_RULES: [&str; 2] = ["CanDestroy", "CanPlaceOn"];

pub(crate) enum StoredStack {
    Empty,
    Known(ItemStack),
    Unknown,
}

pub(crate) fn stored_items(data: &NbtTag) -> &[NbtTag] {
    data.get(ITEMS).and_then(NbtTag::as_list).unwrap_or(&[])
}

pub(crate) fn known_items(data: &NbtTag, catalog: &SpawnCatalog) -> Option<Vec<ItemStack>> {
    let stacks =
        stored_items(data)
            .iter()
            .filter_map(|stored| match read_stored(stored, catalog) {
                StoredStack::Empty => None,
                StoredStack::Known(stack) => Some(Some(stack)),
                StoredStack::Unknown => Some(None),
            });
    stacks.collect()
}

pub(crate) fn slot_of(stored: &NbtTag) -> Option<usize> {
    let slot = stored.get(SLOT).and_then(NbtTag::as_i8)?;
    usize::try_from(slot).ok()
}

pub(crate) fn read_stored(stored: &NbtTag, catalog: &SpawnCatalog) -> StoredStack {
    if stored.get(COUNT).and_then(NbtTag::as_i8) == Some(0) {
        return StoredStack::Empty;
    }
    known_stack(stored, catalog).map_or(StoredStack::Unknown, StoredStack::Known)
}

pub(crate) fn item_with_data(name: &str, data: i16, catalog: &SpawnCatalog) -> Option<ItemStack> {
    let entry = catalog.items.iter().find(|entry| entry.name == name)?;
    let metadata = u32::try_from(data).ok()?;
    let created = catalog.creative.items.iter().map(|created| &created.item);
    let mut same = created
        .filter(|item| item.network_id == i32::from(entry.runtime_id) && item.metadata == metadata);
    same.next().cloned()
}

pub(crate) fn item_named(name: &str, catalog: &SpawnCatalog) -> Option<ItemStack> {
    let (network_id, metadata) = current_item(name, 0, catalog)?;
    let metadata = u32::try_from(metadata).ok()?;
    let created = || {
        let items = catalog.creative.items.iter().map(|created| &created.item);
        items.filter(|item| item.network_id == network_id)
    };
    created()
        .find(|item| item.metadata == metadata)
        .or_else(|| created().next())
        .cloned()
}

fn known_stack(stored: &NbtTag, catalog: &SpawnCatalog) -> Option<ItemStack> {
    if ADVENTURE_RULES
        .iter()
        .any(|rule| stored.get(rule).is_some())
    {
        return None;
    }
    let name = stored.get(NAME).and_then(NbtTag::as_str)?;
    let metadata = stored.get(DAMAGE).and_then(NbtTag::as_i16).unwrap_or(0);
    let (network_id, metadata) = current_item(name, i32::from(metadata), catalog)?;
    let count = u16::try_from(stored.get(COUNT).and_then(NbtTag::as_i8)?).ok()?;
    if count > u16::from(catalog.stack_sizes.max(network_id)) {
        return None;
    }
    let metadata = u32::try_from(metadata).ok()?;
    let block_runtime_id = created_block(network_id, metadata, catalog)
        .or_else(|| {
            let (name, states) = stored_block(stored.get(BLOCK)?).ok()?;
            Some(catalog.blocks.hash(name, states)?.cast_signed())
        })
        .unwrap_or(0);
    Some(ItemStack {
        network_id,
        count,
        metadata,
        block_runtime_id,
        nbt: stored.get(TAG).cloned().map(Arc::new),
    })
}

pub(crate) fn with_stored(
    data: &NbtTag,
    slot: usize,
    stack: Option<&ItemStack>,
    catalog: &SpawnCatalog,
) -> Result<NbtTag, RecordError> {
    let NbtTag::Compound(mut fields) = data.clone() else {
        return Err(RecordError::InvalidField(ITEMS));
    };
    let mut items: Vec<NbtTag> = stored_items(data)
        .iter()
        .filter(|stored| slot_of(stored) != Some(slot))
        .cloned()
        .collect();
    if let Some(stack) = stack {
        items.push(write_stored(slot, stack, catalog)?);
    }
    fields.insert(ITEMS.to_owned(), NbtTag::List(items));
    Ok(NbtTag::Compound(fields))
}

pub(crate) fn write_item(stack: &ItemStack, catalog: &SpawnCatalog) -> Result<NbtTag, RecordError> {
    let NbtTag::Compound(mut fields) = write_stored(0, stack, catalog)? else {
        return Err(RecordError::InvalidField(ITEMS));
    };
    fields.remove(SLOT);
    Ok(NbtTag::Compound(fields))
}

fn write_stored(
    slot: usize,
    stack: &ItemStack,
    catalog: &SpawnCatalog,
) -> Result<NbtTag, RecordError> {
    let slot = i8::try_from(slot).map_err(|_| RecordError::InvalidField(SLOT))?;
    let count = i8::try_from(stack.count).map_err(|_| RecordError::InvalidField(COUNT))?;
    let damage = i16::try_from(stack.metadata).map_err(|_| RecordError::InvalidField(DAMAGE))?;
    let NbtTag::Compound(mut fields) = write_stack(slot, stack, catalog)? else {
        return Err(RecordError::InvalidField(ITEMS));
    };
    fields.extend([
        (COUNT.to_owned(), NbtTag::Byte(count)),
        (DAMAGE.to_owned(), NbtTag::Short(damage)),
        (WAS_PICKED_UP.to_owned(), NbtTag::Byte(0)),
    ]);
    Ok(NbtTag::Compound(fields))
}
