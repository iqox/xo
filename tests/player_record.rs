use std::collections::BTreeMap;
use std::sync::LazyLock;

use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_config::WorldName;
use xo_nbt::{NbtEncoding, NbtTag};
use xo_player::{
    ARMOUR_SLOTS, AccountKey, ActiveEffect, Effect, Experience, Home, Hunger, INVENTORY_SLOTS,
    InventoryItems, PlaySession, PlaySettings, PlayerInventory, PlayerProfile, PlayerRecord,
    RecordError,
};
use xo_protocol::{GameMode, ItemStack, Skin, SpawnCatalog};

static CATALOG: LazyLock<SpawnCatalog> = LazyLock::new(|| xo_vanilla::load().unwrap_or_default());

fn stack(name: &str, count: u16) -> ItemStack {
    let id = CATALOG
        .items
        .iter()
        .find(|entry| entry.name == format!("minecraft:{name}"))
        .map(|entry| i32::from(entry.runtime_id));
    let found = CATALOG
        .creative
        .items
        .iter()
        .find(|item| Some(item.item.network_id) == id);
    let Some(found) = found else {
        unreachable!("{name} must be in the creative inventory");
    };
    let mut stack = found.item.clone();
    stack.count = count;
    stack
}

fn record() -> PlayerRecord {
    let mut record = PlayerRecord {
        world: WorldName::parse("arena").ok(),
        position: [-12.25, 71.5, 30_000.5],
        rotation: [-12.0, 270.5, 269.0],
        items: InventoryItems::default(),
        set_aside: Vec::new(),
        game_mode: None,
        health: None,
        max_health: None,
        absorption: None,
        hunger: None,
        experience: None,
        effects: Vec::new(),
        home: WorldName::parse("arena").ok().map(|world| Home {
            world,
            position: [8.5, 70.0, -3.5],
            bed: Some([-3, 70, 5]),
        }),
    };
    record.items.slots[0] = Some(stack("oak_planks", 13));
    record.items.slots[35] = Some(stack("ender_pearl", 16));
    record.items.armour = ["helmet", "chestplate", "leggings", "boots"]
        .map(|piece| Some(stack(&format!("diamond_{piece}"), 1)));
    record.items.offhand = Some(stack("shield", 1));
    record.items.cursor = Some(stack("stone", 64));
    record.items.held_slot = 8;
    record
}

fn save(record: &PlayerRecord) -> Vec<u8> {
    match record.to_disk(&CATALOG) {
        Ok(bytes) => bytes,
        Err(err) => unreachable!("{err}"),
    }
}

fn load(bytes: &[u8]) -> Result<PlayerRecord, RecordError> {
    PlayerRecord::from_disk(bytes, &CATALOG)
}

fn edited(edit: impl FnOnce(&mut NbtTag)) -> Result<PlayerRecord, RecordError> {
    let bytes = save(&record());
    let Ok((_, mut root)) = xo_nbt::decode(&mut Reader::new(&bytes), NbtEncoding::LittleEndian)
    else {
        unreachable!("the record must be NBT");
    };
    edit(&mut root);
    let mut out = BytesMut::new();
    let encoding = NbtEncoding::LittleEndian;
    assert!(xo_nbt::encode(&mut Writer::new(&mut out), encoding, "", &root).is_ok());
    load(&out)
}

fn set(tag: &mut NbtTag, path: &[&str], value: NbtTag) {
    let Some((key, rest)) = path.split_first() else {
        *tag = value;
        return;
    };
    match tag {
        NbtTag::Compound(fields) => {
            let field = fields.entry((*key).to_owned()).or_insert(NbtTag::Byte(0));
            set(field, rest, value);
        }
        NbtTag::List(items) => {
            let index: usize = key.parse().unwrap_or_default();
            set(&mut items[index], rest, value);
        }
        _ => unreachable!("{path:?}"),
    }
}

fn with(path: &[&str], value: NbtTag) -> Result<PlayerRecord, RecordError> {
    edited(|root| set(root, path, value))
}

fn text(value: &str) -> NbtTag {
    NbtTag::String(value.to_owned())
}

#[test]
fn a_player_survives_the_disk() {
    for record in [record(), PlayerRecord::default()] {
        assert_eq!(load(&save(&record)), Ok(record));
    }
}

#[test]
fn every_creative_item_survives_the_disk() {
    let mut seen = 0;
    for items in CATALOG.creative.items.chunks(INVENTORY_SLOTS) {
        let mut record = PlayerRecord::default();
        for (slot, item) in record.items.slots.iter_mut().zip(items) {
            *slot = Some(item.item.clone());
            seen += 1;
        }
        assert_eq!(load(&save(&record)), Ok(record));
    }
    assert!(seen > 2_000);
}

#[test]
fn items_are_stored_by_name() {
    let mut renumbered = CATALOG.clone();
    let mut items = renumbered.items.to_vec();
    for entry in &mut items {
        entry.runtime_id = entry.runtime_id.wrapping_add(1_000);
    }
    renumbered.items = items.into();
    let mut plain = record();
    plain.items.armour = Default::default();
    plain.items.offhand = None;
    let Ok(loaded) = PlayerRecord::from_disk(&save(&plain), &renumbered) else {
        unreachable!("the items must keep their names");
    };
    let id = |record: &PlayerRecord| record.items.slots[0].as_ref().map(|item| item.network_id);
    assert_eq!(id(&loaded), id(&plain).map(|id| id + 1_000));
}

#[test]
fn damaged_players_are_refused() {
    let field = |name| Err(RecordError::InvalidField(name));
    assert_eq!(
        with(&["FormatVersion"], NbtTag::Int(3)),
        Err(RecordError::UnsupportedVersion(3))
    );
    assert_eq!(with(&["Pos", "1"], NbtTag::Float(f32::NAN)), field("Pos"));
    assert_eq!(
        with(&["Rotation"], NbtTag::List(Vec::new())),
        field("Rotation")
    );
    for slot in [-1, 9] {
        let held = with(&["SelectedInventorySlot"], NbtTag::Byte(slot));
        assert_eq!(held, field("SelectedInventorySlot"));
    }
    for slot in [-1, 0, 36] {
        assert_eq!(
            with(&["Inventory", "1", "Slot"], NbtTag::Byte(slot)),
            Err(RecordError::InvalidSlot {
                list: "Inventory",
                slot,
            })
        );
    }
    for count in [-1, 0, 256, 65_552] {
        assert_eq!(
            with(&["Inventory", "1", "Count"], NbtTag::Int(count)),
            Err(RecordError::InvalidCount {
                name: "minecraft:ender_pearl".to_owned(),
                count,
            })
        );
    }
    assert_eq!(
        with(&["Inventory", "0", "Block"], NbtTag::Int(1)),
        field("Block")
    );
    assert_eq!(with(&["SetAside"], NbtTag::Int(1)), field("SetAside"));
    let damaged = NbtTag::List(vec![NbtTag::Int(1)]);
    assert_eq!(with(&["SetAside"], damaged), field("Name"));
    let mut bytes = save(&record());
    for length in 0..bytes.len() {
        assert!(load(&bytes[..length]).is_err(), "{length}");
    }
    bytes.push(0);
    assert_eq!(load(&bytes), Err(RecordError::TrailingBytes(1)));
}

#[test]
fn what_cannot_be_named_is_not_saved() {
    let mut record = PlayerRecord::default();
    let mut unknown = stack("stone", 1);
    unknown.network_id = i32::MAX;
    record.items.slots[0] = Some(unknown);
    assert_eq!(
        record.to_disk(&CATALOG),
        Err(RecordError::UnknownItemId(i32::MAX))
    );
    let mut unknown = stack("stone", 1);
    unknown.block_runtime_id = 1;
    record.items.slots[0] = Some(unknown);
    assert_eq!(record.to_disk(&CATALOG), Err(RecordError::UnknownBlock(1)));
}

#[test]
fn an_inventory_is_rebuilt_from_its_items() {
    let items = record().items;
    let inventory = PlayerInventory::with_items(&CATALOG, GameMode::Creative, items.clone());
    assert_eq!(inventory.held_slot(), 8);
    assert_eq!(inventory.cursor(), items.cursor.as_ref());
    let mut ids: Vec<i32> = inventory
        .instances()
        .iter()
        .chain(&inventory.armour())
        .chain([&inventory.offhand(), &inventory.cursor_instance()])
        .map(|item| item.stack_id)
        .filter(|id| *id != 0)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 4 + ARMOUR_SLOTS);

    let mut settled = items;
    settled.slots[1] = settled.cursor.take();
    assert_eq!(inventory.items(), settled);
    assert!(inventory.cursor().is_some());
}

#[test]
fn the_cursor_is_kept_apart_when_the_inventory_is_full() {
    let mut items = record().items;
    items.slots = std::array::from_fn(|_| Some(stack("oak_planks", 64)));
    let inventory = PlayerInventory::with_items(&CATALOG, GameMode::Creative, items.clone());
    assert_eq!(inventory.items(), items);
}

#[test]
fn accounts_are_told_apart_by_xuid_then_uuid() {
    let profile = |xuid: &str| PlayerProfile {
        name: "Steve".to_owned(),
        uuid: *b"1234567890123456",
        xuid: xuid.to_owned(),
        play_fab_id: String::new(),
        skin: std::sync::Arc::new(Skin::default()),
    };
    let online = profile("2535").account();
    let offline = profile("").account();
    assert_eq!(online, AccountKey::Xuid("2535".to_owned()));
    assert_eq!(online.to_bytes(), b"xuid:2535");
    assert_eq!(offline.to_bytes(), b"uuid:1234567890123456");
}

fn accepted(loaded: Result<PlayerRecord, RecordError>) -> PlayerRecord {
    match loaded {
        Ok(record) => record,
        Err(err) => unreachable!("{err}"),
    }
}

#[test]
fn an_item_that_cannot_be_used_is_set_aside_and_kept() {
    let unusable = [
        (["Inventory", "0", "Name"].as_slice(), text("xo:unknown")),
        (&["Inventory", "0", "Count"], NbtTag::Int(65)),
    ];
    for (path, value) in unusable {
        let loaded = accepted(with(path, value.clone()));
        assert_eq!(loaded.items.slots[0], None);
        assert_eq!(loaded.items.slots[1..], record().items.slots[1..]);
        assert_eq!(loaded.items.armour, record().items.armour);
        assert_eq!(loaded.set_aside.len(), 1);
        assert_eq!(loaded.set_aside[0].get(path[2]), Some(&value));
        assert_eq!(accepted(load(&save(&loaded))), loaded);
    }
}

#[test]
fn an_item_set_aside_returns_once_it_is_known_and_a_slot_is_free() {
    let mut without_planks = CATALOG.clone();
    let mut items = without_planks.items.to_vec();
    items.retain(|entry| entry.name != "minecraft:oak_planks");
    without_planks.items = items.into();
    let read = |bytes: &[u8]| accepted(PlayerRecord::from_disk(bytes, &without_planks));
    let mut older = read(&save(&record()));
    assert_eq!(older.set_aside.len(), 1);

    let returned = accepted(load(&save(&older)));
    assert_eq!(returned, record());

    older.items.slots.fill(Some(stack("stone", 1)));
    let mut full = accepted(load(&save(&older)));
    assert_eq!(full.set_aside.len(), 1);
    full.items.slots[20] = None;
    let returned = accepted(load(&save(&full)));
    assert_eq!(returned.items.slots[20], Some(stack("oak_planks", 13)));
    assert!(returned.set_aside.is_empty());
}

#[test]
fn equipment_that_does_not_fit_moves_to_the_inventory() {
    for list in ["Armor", "Offhand"] {
        let loaded = accepted(with(&[list, "0", "Name"], text("minecraft:diamond_boots")));
        assert_eq!(loaded.items.slots[1], Some(stack("diamond_boots", 1)));
        assert!(loaded.set_aside.is_empty());
    }
}

#[test]
fn old_names_and_blocks_are_converted() {
    let loaded = accepted(with(&["Inventory", "1", "Name"], text("minecraft:fish")));
    assert_eq!(loaded.items.slots[35], Some(stack("cod", 16)));
    let loaded = accepted(with(&["Inventory", "0", "Block", "name"], text("xo:old")));
    assert_eq!(loaded, record());
}

#[test]
fn players_of_the_first_version_are_read() {
    let loaded = edited(|root| {
        set(root, &["FormatVersion"], NbtTag::Int(1));
        if let NbtTag::Compound(fields) = root {
            fields.remove("SetAside");
        }
    });
    assert_eq!(accepted(loaded), record());
}

#[test]
fn a_session_keeps_what_was_set_aside() {
    let mut record = record();
    record.items.cursor = None;
    record.set_aside = vec![text("kept")];
    let settings = PlaySettings {
        runtime_id: 1,
        game_mode: GameMode::Survival,
        position: [0.0; 3],
        chunk_radius: 4,
        max_chunk_radius: 4,
    };
    let session = PlaySession::with_record(settings, &CATALOG, record.clone());
    record.world = None;
    assert_eq!(session.record(), record);
}

#[test]
fn health_and_effects_come_back_and_impossible_ones_are_refused() {
    let mut kept = record();
    kept.health = Some(7.5);
    kept.max_health = Some(40.0);
    kept.absorption = Some(3.5);
    kept.effects = vec![
        ActiveEffect {
            effect: Effect::Speed,
            level: 255,
            ticks: 1_200,
        },
        ActiveEffect {
            effect: Effect::SlowFalling,
            level: 1,
            ticks: 1,
        },
    ];
    assert_eq!(load(&save(&kept)), Ok(kept));
    assert_eq!(load(&save(&record())), Ok(record()));

    for health in [0.0, -1.0, 20.5, f32::NAN, f32::INFINITY] {
        let result = edited(|root| set(root, &["Health"], NbtTag::Float(health)));
        assert_eq!(result, Err(RecordError::InvalidField("Health")));
    }
    let effect = |id: i32, ticks: i32| {
        NbtTag::Compound(
            [
                ("Id".to_owned(), NbtTag::Int(id)),
                ("Amplifier".to_owned(), NbtTag::Byte(0)),
                ("Duration".to_owned(), NbtTag::Int(ticks)),
            ]
            .into(),
        )
    };
    for (effect, count) in [
        (effect(999, 5), 1),
        (effect(1, 0), 1),
        (effect(1, -4), 1),
        (NbtTag::Int(1), 1),
        (effect(1, 5), Effect::ALL.len() + 1),
    ] {
        let list = NbtTag::List(vec![effect; count]);
        let result = edited(|root| set(root, &["ActiveEffects"], list));
        assert_eq!(result, Err(RecordError::InvalidField("ActiveEffects")));
    }
}

#[test]
fn a_player_with_very_long_books_can_come_back() {
    let mut record = record();
    let pages = NbtTag::List(vec![NbtTag::Byte(1); 40_000]);
    for slot in 0..6 {
        let stack = record.items.slots.iter().flatten().next().cloned();
        record.items.slots[slot] = stack.map(|mut stack| {
            let data = NbtTag::Compound([("pages".to_owned(), pages.clone())].into());
            stack.nbt = Some(std::sync::Arc::new(data));
            stack
        });
    }
    assert_eq!(load(&save(&record)), Ok(record));
}

#[test]
fn hunger_and_experience_survive_the_disk_and_old_players_have_none() {
    let mut fed = record();
    fed.hunger = Some(Hunger {
        food: 7,
        saturation: 1.5,
        exhaustion: 3.25,
    });
    fed.experience = Some(Experience {
        level: 24_791,
        progress: 0.5,
    });
    assert_eq!(load(&save(&fed)), Ok(fed));
    let old = load(&save(&record()));
    let old = old.map(|record| (record.hunger, record.experience));
    assert_eq!(old, Ok((None, None)));
}

#[test]
fn impossible_hunger_and_experience_are_refused() {
    let hunger = |food, saturation, exhaustion| {
        edited(|root| {
            set(root, &["Hunger"], NbtTag::Compound(BTreeMap::new()));
            set(root, &["Hunger", "Food"], NbtTag::Int(food));
            set(root, &["Hunger", "Saturation"], NbtTag::Float(saturation));
            set(root, &["Hunger", "Exhaustion"], NbtTag::Float(exhaustion));
        })
        .map(|record| record.hunger.is_some())
    };
    let experience = |level, progress| {
        edited(|root| {
            set(root, &["Experience"], NbtTag::Compound(BTreeMap::new()));
            set(root, &["Experience", "Level"], NbtTag::Int(level));
            set(root, &["Experience", "Progress"], NbtTag::Float(progress));
        })
        .map(|record| record.experience.is_some())
    };
    let wrong = |name| Err(RecordError::InvalidField(name));
    assert_eq!(hunger(20, 20.0, 40.0), Ok(true));
    assert_eq!(hunger(21, 5.0, 0.0), wrong("Food"));
    assert_eq!(hunger(-1, 0.0, 0.0), wrong("Food"));
    assert_eq!(hunger(4, 5.0, 0.0), wrong("Saturation"));
    assert_eq!(hunger(4, f32::NAN, 0.0), wrong("Saturation"));
    assert_eq!(hunger(4, 1.0, 41.0), wrong("Exhaustion"));
    assert_eq!(experience(24_791, 1.0), Ok(true));
    assert_eq!(experience(24_792, 0.0), wrong("Level"));
    assert_eq!(experience(-1, 0.0), wrong("Level"));
    assert_eq!(experience(1, 1.5), wrong("Progress"));
    let empty = with(&["Hunger"], NbtTag::Int(1)).map(|_| true);
    assert_eq!(empty, wrong("Food"));
}
