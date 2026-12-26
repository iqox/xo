use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};

use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtTag};
use xo_protocol::{BlockPalette, SUB_CHUNKS_PER_COLUMN};
use xo_world::{
    BLOCK_STATE_VERSION, BlockUpgrades, CHUNK_VERSION, Column, DiskError, DiskRecord,
    MAX_UNKNOWN_STATE_BYTES, MAX_Y, MIN_Y, OLDEST_CHUNK_VERSION, World, WorldError, column_prefix,
    visible_block_data,
};

static PALETTE: LazyLock<BlockPalette> =
    LazyLock::new(|| xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap_or_default());

static UPGRADES: LazyLock<BlockUpgrades> =
    LazyLock::new(|| BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT).unwrap_or_default());

const HERE: [i32; 2] = [-3, 70_000];

fn block(name: &str) -> u32 {
    PALETTE.default_state(name).unwrap_or_default()
}

fn air() -> u32 {
    block("minecraft:air")
}

fn every_state() -> Vec<u32> {
    let mut reader = Reader::new(xo_vanilla::BLOCK_STATES_NBT);
    let mut hashes = Vec::new();
    while let Ok((_, state)) = xo_nbt::decode(&mut reader, NbtEncoding::NetworkLittleEndian) {
        let name = state.get("name").and_then(NbtTag::as_str);
        let states = state.get("states").and_then(NbtTag::as_compound);
        if let (Some(name), Some(states)) = (name, states) {
            hashes.extend(PALETTE.hash(name, states));
        }
    }
    hashes
}

fn save(column: &Column) -> Vec<DiskRecord> {
    column.to_disk(HERE, &PALETTE).unwrap_or_default()
}

fn load(records: &[DiskRecord]) -> Result<Option<Column>, DiskError> {
    let stored = records
        .iter()
        .filter_map(|record| Some((record.key.as_slice(), record.value.as_deref()?)));
    Column::from_disk(HERE, air(), &PALETTE, &UPGRADES, stored)
}

fn positions() -> impl Iterator<Item = [i32; 3]> {
    (MIN_Y..=MAX_Y).flat_map(|y| (0..256).map(move |slot| [slot >> 4, y, slot & 15]))
}

fn suffix(record: &DiskRecord) -> &[u8] {
    record.key.get(8..).unwrap_or_default()
}

fn one_stone() -> Vec<DiskRecord> {
    let mut column = Column::empty(air());
    column.set([1, 2, 3], block("minecraft:stone"));
    save(&column)
}

fn with_sub_chunk(edit: impl FnOnce(&mut Vec<u8>)) -> Result<Option<Column>, DiskError> {
    let mut records = one_stone();
    for record in &mut records {
        if suffix(record) == [0x2f, 0]
            && let Some(value) = &mut record.value
        {
            let mut bytes = value.to_vec();
            edit(&mut bytes);
            *value = bytes.into();
            break;
        }
    }
    load(&records)
}

#[test]
fn every_block_state_survives_the_disk() {
    let blocks = every_state();
    assert_eq!(blocks.len(), PALETTE.len());
    let mut column = Column::empty(air());
    for (position, block) in positions().zip(&blocks) {
        column.set(position, *block);
    }
    let loaded = load(&save(&column));
    let Ok(Some(loaded)) = loaded else {
        unreachable!("{loaded:?}")
    };
    for position in positions() {
        assert_eq!(loaded.block(position), column.block(position));
    }
    assert_eq!(loaded.packet(0, 0), column.packet(0, 0));
}

#[test]
fn records_use_the_bedrock_keys_and_layout() {
    let mut column = Column::empty(air());
    for slot in 0..256 {
        for y in 0..16 {
            column.set([slot >> 4, y, slot & 15], block("minecraft:stone"));
        }
    }
    let records = save(&column);
    assert_eq!(records.len(), 6 + SUB_CHUNKS_PER_COLUMN);
    for empty in [0x31, 0x32, 0x33] {
        let is_removed = |record: &DiskRecord| suffix(record) == [empty] && record.value.is_none();
        assert!(records.iter().any(is_removed));
    }
    let prefix = [0xfd, 0xff, 0xff, 0xff, 0x70, 0x11, 0x01, 0x00];
    assert_eq!(column_prefix(HERE), prefix);
    assert!(records.iter().all(|record| record.key.starts_with(&prefix)));
    let value = |key: &[u8]| {
        records
            .iter()
            .find(|record| suffix(record) == key)
            .and_then(|record| record.value.as_deref())
    };
    assert_eq!(value(&[0x2c]), Some([CHUNK_VERSION].as_slice()));
    assert_eq!(value(&[0x36]), Some([2, 0, 0, 0].as_slice()));
    let mut biomes = vec![0; 512];
    biomes.extend([0, 1, 0, 0, 0]);
    biomes.extend([0xff; 23]);
    assert_eq!(value(&[0x2b]), Some(biomes.as_slice()));
    assert_eq!(value(&[0x2f, 0xfc]), None);

    let mut expected = vec![9, 1, 0, 1 << 1];
    expected.extend([0xff; 512]);
    expected.extend([2, 0, 0, 0]);
    for (length, name) in [(13, "minecraft:air"), (15, "minecraft:stone")] {
        expected.extend([10, 0, 0, 8, 4, 0]);
        expected.extend(b"name");
        expected.extend([length, 0]);
        expected.extend(name.as_bytes());
        expected.extend([10, 6, 0]);
        expected.extend(b"states");
        expected.extend([0, 3, 7, 0]);
        expected.extend(b"version");
        expected.extend([0x21, 0x3c, 0x15, 0x01, 0]);
    }
    assert_eq!(value(&[0x2f, 0]), Some(expected.as_slice()));
}

#[test]
fn a_column_that_was_never_stored_is_none() {
    assert!(matches!(load(&[]), Ok(None)));
    let mut other = one_stone();
    for record in &mut other {
        record.key[0] ^= 1;
    }
    assert!(matches!(load(&other), Ok(None)));
}

#[test]
fn emptied_sub_chunks_are_removed_from_the_disk() {
    let mut column = Column::empty(air());
    column.set([1, 2, 3], block("minecraft:stone"));
    column.set([1, 2, 3], air());
    let records = save(&column);
    let removed = records.iter().filter(|record| record.value.is_none());
    assert_eq!(removed.count(), 3 + SUB_CHUNKS_PER_COLUMN);
    assert!(matches!(load(&records), Ok(Some(_))));
}

#[test]
fn blocks_without_a_state_are_not_written() {
    let mut column = Column::empty(air());
    column.set([0, 0, 0], 12_345);
    assert_eq!(
        column.to_disk(HERE, &PALETTE),
        Err(DiskError::UnknownBlock(12_345))
    );
    column.set([0, 0, 0], block("minecraft:stone"));
    assert!(column.to_disk(HERE, &PALETTE).is_ok());
}

fn unknown() -> u32 {
    block("minecraft:unknown")
}

fn rename(records: &mut [DiskRecord], old: &str, new: &str) {
    assert_eq!(old.len(), new.len());
    for value in records
        .iter_mut()
        .filter_map(|record| record.value.as_mut())
    {
        let mut bytes = value.to_vec();
        for at in 0..bytes.len().saturating_sub(old.len()) {
            if bytes[at..].starts_with(old.as_bytes()) {
                bytes[at..at + new.len()].copy_from_slice(new.as_bytes());
            }
        }
        *value = bytes.into();
    }
}

fn expect_column(records: &[DiskRecord]) -> Column {
    let loaded = load(records);
    let Ok(Some(column)) = loaded else {
        unreachable!("{loaded:?}")
    };
    column
}

#[test]
fn unknown_blocks_are_shown_as_unknown_and_kept_as_they_were() {
    let mut column = Column::empty(air());
    column.set([1, 2, 3], block("minecraft:stone"));
    column.set([1, 3, 3], block("minecraft:oak_log"));
    column.set([1, 4, 3], block("minecraft:dirt"));
    let mut records = save(&column);
    rename(&mut records, "minecraft:stone", "minecraft:xtone");
    rename(&mut records, "minecraft:oak_log", "somebodys:oak_log");

    let mut column = expect_column(&records);
    assert_eq!(unknown(), 0xffff_fffe);
    assert_eq!(column.block([1, 2, 3]), unknown());
    assert_eq!(column.block([1, 3, 3]), unknown());
    assert_eq!(column.block([1, 4, 3]), block("minecraft:dirt"));
    let names: Vec<&str> = column.unknown_blocks().into_iter().collect();
    assert_eq!(names, ["minecraft:xtone", "somebodys:oak_log"]);
    assert_eq!(save(&column), records);

    for (index, block) in every_state().into_iter().take(300).enumerate() {
        let slot = i32::try_from(index).unwrap_or_default();
        column.set([slot >> 4 & 15, 8 + (slot >> 8), slot & 15], block);
    }
    assert!(!column.set([1, 3, 3], unknown()));
    assert!(column.set([1, 2, 3], air()));
    let column = expect_column(&save(&column));
    assert_eq!(column.block([1, 2, 3]), air());
    let names: Vec<&str> = column.unknown_blocks().into_iter().collect();
    assert_eq!(names, ["somebodys:oak_log"]);

    let mut records = save(&column);
    rename(&mut records, "somebodys:oak_log", "minecraft:oak_log");
    assert_eq!(
        expect_column(&records).block([1, 3, 3]),
        block("minecraft:oak_log")
    );
}

#[test]
fn an_unknown_block_under_another_is_kept_when_it_comes_out() {
    let mut records = waterlogged();
    rename(&mut records, "minecraft:water", "minecraft:mater");
    let mut column = expect_column(&records);
    assert_eq!(column.second_layer([1, 2, 3]), Some(unknown()));
    assert_eq!(save(&column), records);
    assert!(column.set([1, 2, 3], air()));
    assert_eq!(column.drain([4, 5, 6]), Some(unknown()));
    assert_eq!(column.block([1, 2, 3]), unknown());
    let column = expect_column(&save(&column));
    assert!(column.unknown_blocks().contains("minecraft:mater"));
}

#[test]
fn endless_unknown_states_are_refused() {
    let state = |length: usize| {
        let name = format!("minecraft:{}", "x".repeat(length));
        let root = NbtTag::Compound(
            [
                ("name".to_owned(), NbtTag::String(name)),
                ("states".to_owned(), NbtTag::Compound([].into())),
            ]
            .into(),
        );
        let mut bytes = BytesMut::new();
        let mut writer = Writer::new(&mut bytes);
        assert!(xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", &root).is_ok());
        bytes
    };
    let with_states = |count: usize| {
        with_sub_chunk(|bytes| {
            *bytes = vec![9, 1, 0, 8 << 1];
            bytes.extend([0; 4_096]);
            bytes.extend(i32::try_from(count).unwrap_or_default().to_le_bytes());
            for _ in 0..count {
                bytes.extend(state(10_000));
            }
        })
    };
    let fitting = MAX_UNKNOWN_STATE_BYTES / state(10_000).len();
    assert!(matches!(with_states(fitting), Ok(Some(_))));
    assert_eq!(
        with_states(fitting + 1).err(),
        Some(DiskError::TooManyUnknownStates)
    );
}

#[test]
fn a_palette_with_leftovers_is_read() {
    let state = |name: &str| {
        let root = NbtTag::Compound(
            [
                ("name".to_owned(), NbtTag::String(name.to_owned())),
                ("states".to_owned(), NbtTag::Compound([].into())),
            ]
            .into(),
        );
        let mut bytes = BytesMut::new();
        let mut writer = Writer::new(&mut bytes);
        assert!(xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", &root).is_ok());
        bytes
    };
    let column = with_sub_chunk(|bytes| {
        *bytes = vec![9, 1, 0, 16 << 1];
        bytes.extend([0; 2]);
        bytes.extend(4_099_u16.to_le_bytes().repeat(4_095));
        bytes.extend(4_100_i32.to_le_bytes());
        for _ in 0..4_099 {
            bytes.extend(state("minecraft:glass"));
        }
        bytes.extend(state("minecraft:bookshelf"));
    });
    let Ok(Some(mut column)) = column else {
        unreachable!("{column:?}");
    };
    let [glass, shelf] = ["minecraft:glass", "minecraft:bookshelf"].map(block);
    assert_eq!(column.block([0, 0, 0]), glass);
    assert_eq!(column.block([15, 15, 15]), shelf);
    column.set([1, 0, 0], air());
    assert_eq!(column.block([1, 0, 0]), air());
    assert_eq!(column.block([2, 0, 0]), shelf);
}

#[test]
fn damaged_sub_chunks_are_errors() {
    assert!(with_sub_chunk(|_| {}).is_ok());
    let error = |edit: fn(&mut Vec<u8>)| with_sub_chunk(edit).err();
    assert_eq!(
        error(|bytes| bytes[0] = 8),
        Some(DiskError::UnsupportedSubChunkVersion(8))
    );
    assert_eq!(
        error(|bytes| bytes[1] = 3),
        Some(DiskError::UnsupportedLayers(3))
    );
    assert_eq!(
        error(|bytes| bytes[2] = 1),
        Some(DiskError::InvalidSubChunkIndex(0))
    );
    for header in [3, 7 << 1, 9 << 1, 0xfe] {
        let found = with_sub_chunk(|bytes| bytes[3] = header).err();
        assert_eq!(found, Some(DiskError::UnsupportedPalette(header)));
    }
    let length = 4 + 512;
    for count in [0, 3, 0xff] {
        let found = with_sub_chunk(|bytes| bytes[length] = count).err();
        assert_eq!(
            found,
            Some(DiskError::InvalidPaletteLength(i32::from(count)))
        );
    }
    assert_eq!(
        error(|bytes| bytes.push(0)),
        Some(DiskError::TrailingBytes(1))
    );
    let mut size = 0;
    assert!(with_sub_chunk(|bytes| size = bytes.len()).is_ok());
    for end in 0..size {
        assert!(with_sub_chunk(|bytes| bytes.truncate(end)).is_err());
    }
}

fn waterlogged() -> Vec<DiskRecord> {
    let mut first = Column::empty(air());
    first.set([1, 2, 3], block("minecraft:oak_fence"));
    let mut second = Column::empty(air());
    second.set([1, 2, 3], block("minecraft:water"));
    second.set([4, 5, 6], block("minecraft:water"));
    let mut records = save(&first);
    for (record, other) in records.iter_mut().zip(save(&second)) {
        if suffix(record) == [0x2f, 0]
            && let (Some(value), Some(other)) = (&mut record.value, other.value)
        {
            let mut layers = value.to_vec();
            layers[1] = 2;
            layers.extend(&other[3..]);
            *value = layers.into();
        }
    }
    records
}

#[test]
fn a_second_layer_survives_the_disk_and_reaches_the_client() {
    let records = waterlogged();
    let Ok(Some(column)) = load(&records) else {
        unreachable!("the column is valid");
    };
    assert_eq!(column.block([1, 2, 3]), block("minecraft:oak_fence"));
    assert_eq!(
        column.second_layer([1, 2, 3]),
        Some(block("minecraft:water"))
    );
    assert_eq!(column.block([4, 5, 6]), air());
    assert_eq!(
        column.second_layer([4, 5, 6]),
        Some(block("minecraft:water"))
    );
    assert_eq!(column.second_layer([1, 3, 3]), Some(air()));
    assert_eq!(column.second_layer([1, 18, 3]), None);
    assert_eq!(column.second_layer([1, -65, 3]), None);
    assert_eq!(save(&column), records);

    let packet = column.packet(0, 0);
    assert_eq!(packet.sub_chunk_count, 5);
    let single = 1 + 1 + 1 + 1 + 5;
    let last = &packet.payload[4 * single..];
    assert_eq!(&last[..4], [9, 2, 0, 1 << 1 | 1]);
    let layer = 1 + 512 + 1 + 5 + 5;
    assert_eq!(last[3 + layer], 1 << 1 | 1);
    assert_eq!(last.len(), 3 + 2 * layer + 1 + 1 + 23 + 1);
}

#[test]
fn breaking_a_waterlogged_block_leaves_the_water() {
    let Ok(Some(mut column)) = load(&waterlogged()) else {
        unreachable!("the column is valid");
    };
    let at = [1, 2, 3];
    assert!(column.set(at, block("minecraft:birch_fence")));
    assert_eq!(column.second_layer(at), Some(block("minecraft:water")));
    assert!(column.set(at, air()));
    assert_eq!(column.block(at), block("minecraft:water"));
    assert_eq!(column.second_layer(at), Some(air()));
    assert!(column.set(at, air()));
    assert_eq!(column.block(at), air());
    assert_eq!(column.drain(at), None);
    assert_eq!(column.drain([4, 5, 6]), Some(block("minecraft:water")));
    assert!(
        save(&column)
            .iter()
            .filter(|record| suffix(record)[0] == 0x2f)
            .all(|record| record.value.is_none())
    );
}

#[test]
fn a_sub_chunk_without_layers_is_air() {
    let loaded = with_sub_chunk(|bytes| {
        bytes.truncate(3);
        bytes[1] = 0;
    });
    let Ok(Some(column)) = loaded else {
        unreachable!("{loaded:?}")
    };
    assert_eq!(column.block([1, 2, 3]), air());
}

fn with_biomes(biomes: &[u8]) -> Result<Option<Column>, DiskError> {
    let mut records = one_stone();
    for record in &mut records {
        if suffix(record) == [0x2b] {
            record.value = Some(biomes.to_vec().into());
        }
    }
    load(&records)
}

#[test]
fn biomes_survive_the_disk_and_reach_the_client() {
    let mut stored = vec![7; 512];
    stored.extend([1, 12, 0, 0, 0]);
    stored.push(1 << 1 | 1);
    stored.extend([0xaa; 512]);
    stored.extend([2, 0, 0, 0, 12, 0, 0, 0, 0xb7, 0, 0, 0]);
    stored.extend([0xff; 22]);
    let loaded = with_biomes(&[stored.as_slice(), &[0xff; 8]].concat());
    let Ok(Some(mut column)) = loaded else {
        unreachable!("{loaded:?}")
    };
    column.set([1, 2, 3], block("minecraft:dirt"));
    let biomes = save(&column)
        .into_iter()
        .find(|record| suffix(record) == [0x2b])
        .and_then(|record| record.value);
    assert_eq!(biomes.as_deref(), Some(stored.as_slice()));

    let mut sent = vec![1, 24, 1 << 1 | 1];
    sent.extend([0xaa; 512]);
    sent.extend([4, 24, 0xee, 2]);
    sent.extend([0xff; 22]);
    sent.push(0);
    assert!(column.packet(0, 0).payload.ends_with(&sent));
}

#[test]
fn damaged_biomes_are_errors() {
    let heights = vec![0; 512];
    let with = |rest: &[u8]| with_biomes(&[heights.as_slice(), rest].concat()).err();
    assert_eq!(with(&[0xff; 24]), Some(DiskError::MissingBiomes));
    assert_eq!(
        with(&[1, 0xff, 0xff, 0xff, 0xff]),
        Some(DiskError::InvalidBiome(-1))
    );
    assert_eq!(with(&[14]), Some(DiskError::UnsupportedPalette(14)));
    let valid = [[1, 1, 0, 0, 0].as_slice(), &[0xff; 23]].concat();
    assert_eq!(with(&valid), None);
    for end in 0..valid.len() {
        assert!(with(&valid[..end]).is_some());
    }
}

#[test]
fn blocks_outside_the_palette_are_errors() {
    let mut column = Column::empty(air());
    column.set([0, 0, 0], block("minecraft:stone"));
    column.set([1, 0, 0], block("minecraft:dirt"));
    let mut records = save(&column);
    for record in &mut records {
        if suffix(record) == [0x2f, 0]
            && let Some(value) = &mut record.value
        {
            let mut bytes = value.to_vec();
            bytes[4] |= 3;
            *value = bytes.into();
        }
    }
    assert_eq!(load(&records).err(), Some(DiskError::InvalidPaletteIndex));
}

#[test]
fn blocks_stored_by_an_older_game_are_upgraded() {
    let mut column = Column::empty(air());
    column.set([1, 2, 3], block("minecraft:grass_block"));
    let mut records = save(&column);
    let replace = |bytes: &mut Vec<u8>, old: &[u8], new: &[u8]| {
        let at = bytes.windows(old.len()).position(|part| part == old);
        let Some(at) = at else {
            unreachable!("the record has {old:?}");
        };
        bytes.splice(at..at + old.len(), new.iter().copied());
    };
    let mut rename = |version: i32| {
        for record in &mut records {
            if suffix(record) == [0x2f, 0]
                && let Some(value) = &mut record.value
            {
                let mut bytes = save(&column)
                    .into_iter()
                    .find(|record| suffix(record) == [0x2f, 0])
                    .and_then(|record| record.value)
                    .unwrap_or_default()
                    .to_vec();
                replace(
                    &mut bytes,
                    b"\x15\0minecraft:grass_block",
                    b"\x0f\0minecraft:grass",
                );
                for _ in 0..2 {
                    replace(
                        &mut bytes,
                        &BLOCK_STATE_VERSION.to_le_bytes(),
                        &version.to_le_bytes(),
                    );
                }
                *value = bytes.into();
            }
        }
        load(&records)
    };
    let old = rename(1 << 24 | 18 << 16 | 10 << 8 | 1);
    let Ok(Some(old)) = old else {
        unreachable!("{old:?}")
    };
    assert_eq!(old.block([1, 2, 3]), block("minecraft:grass_block"));
    let Ok(Some(current)) = rename(BLOCK_STATE_VERSION) else {
        unreachable!("an unknown block does not stop the column");
    };
    assert_eq!(current.block([1, 2, 3]), unknown());
    assert!(current.unknown_blocks().contains("minecraft:grass"));
}

#[test]
fn versions_are_checked() {
    let mut records = one_stone();
    for version in OLDEST_CHUNK_VERSION..=CHUNK_VERSION {
        records[0].value = Some(vec![version].into());
        assert!(matches!(load(&records), Ok(Some(_))));
    }
    for version in [OLDEST_CHUNK_VERSION - 1, CHUNK_VERSION + 1] {
        records[0].value = Some(vec![version].into());
        assert_eq!(
            load(&records).err(),
            Some(DiskError::UnsupportedChunkVersion(vec![version]))
        );
    }
    records[0].key[8] = 0x76;
    records[0].value = Some(vec![10].into());
    assert!(load(&records).is_err());
    records.remove(0);
    assert_eq!(load(&records).err(), Some(DiskError::MissingVersion));
}

fn data(id: &str, position: [i32; 3], fields: &[(&str, NbtTag)]) -> NbtTag {
    let [x, y, z] = position.map(NbtTag::Int);
    let fixed = [
        ("id", NbtTag::String(id.to_owned())),
        ("x", x),
        ("y", y),
        ("z", z),
    ];
    let fields = fixed.into_iter().chain(fields.iter().cloned());
    NbtTag::Compound(
        fields
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn data_record(stored: &[NbtTag]) -> DiskRecord {
    let mut bytes = BytesMut::new();
    for data in stored {
        let mut writer = Writer::new(&mut bytes);
        assert!(xo_nbt::encode(&mut writer, NbtEncoding::LittleEndian, "", data).is_ok());
    }
    DiskRecord {
        key: [&column_prefix(HERE)[..], &[0x31]].concat(),
        value: Some(bytes.freeze()),
    }
}

fn stored_data(column: &Column) -> Vec<NbtTag> {
    let records = save(column);
    let record = records.iter().find(|record| suffix(record) == [0x31]);
    let bytes = record.and_then(|record| record.value.clone());
    let bytes = bytes.unwrap_or_default();
    let mut reader = Reader::new(&bytes);
    let mut found = Vec::new();
    while let Ok((_, data)) = xo_nbt::decode(&mut reader, NbtEncoding::LittleEndian) {
        found.push(data);
    }
    found
}

#[test]
fn block_data_survives_whatever_its_type() {
    let [x, z] = HERE.map(|axis| axis << 4);
    let stone = [x + 1, 2, z + 3];
    let seed = ("LootTableSeed", NbtTag::Int(7));
    let chest = data("Chest", stone, &[seed]);
    let repeated = data("Chest", stone, &[]);
    let outside = data("Sign", [0, 2, 0], &[]);
    let in_air = data("Sign", [x, 2, z], &[]);
    let mut records = one_stone();
    records.retain(|record| suffix(record) != [0x31]);
    records.push(data_record(&[
        chest.clone(),
        repeated.clone(),
        outside.clone(),
        in_air,
    ]));
    let Ok(Some(mut column)) = load(&records) else {
        unreachable!("the column is valid");
    };
    let kept = column.block_data(stone).map(|data| (**data).clone());
    assert_eq!(kept, Some(chest.clone()));
    assert_eq!(column.block_data([x, 2, z]), None);
    assert_eq!(
        stored_data(&column),
        [chest, repeated.clone(), outside.clone()]
    );

    column.set([1, 2, 3], block("minecraft:dirt"));
    assert_eq!(column.block_data(stone), None);
    assert_eq!(stored_data(&column), [repeated, outside]);

    records.pop();
    let mut damaged = data_record(&[data("Chest", stone, &[])]);
    damaged.value = damaged.value.map(|value| value.slice(..value.len() - 1));
    records.push(damaged);
    assert!(load(&records).is_err());
}

#[test]
fn clients_do_not_see_what_a_closed_chest_holds() {
    let text = |value: &str| NbtTag::String(value.to_owned());
    let side = |fields: &[(&str, &str)]| {
        let fields = fields.iter();
        NbtTag::Compound(
            fields
                .map(|(name, value)| ((*name).to_owned(), text(value)))
                .collect(),
        )
    };
    let mut world = World::flat(air(), &[block("minecraft:stone")]);
    let generated = world.generate([0, 0]);
    world.load([0, 0], generated);
    let place = [5, MIN_Y, 6];
    let secret = [
        ("Items", NbtTag::List(vec![NbtTag::Compound([].into())])),
        ("LootTable", text("loot")),
        ("LootTableSeed", NbtTag::Int(5)),
    ];
    let shown = ("CustomName", text("Tools"));
    let fields = [&secret[..], std::slice::from_ref(&shown)].concat();
    let before = world.packet([0, 0]).map(|packet| packet.payload);
    assert!(
        world
            .set_block_data(place, data("Chest", [9, 9, 9], &fields))
            .is_ok()
    );
    let full = data("Chest", place, &fields);
    let visible = data("Chest", place, &[shown]);
    assert_eq!(
        world.block_data(place).map(|data| (**data).clone()),
        Some(full.clone())
    );
    assert_eq!(visible_block_data(&full), visible);
    let after = world.packet([0, 0]).map(|packet| packet.payload);
    let (Some(before), Some(after)) = (before, after) else {
        unreachable!("the column is loaded");
    };
    let Some(tail) = after.strip_prefix(&before[..]) else {
        unreachable!("the data follows the blocks");
    };
    let decoded = xo_nbt::decode(&mut Reader::new(tail), NbtEncoding::NetworkLittleEndian);
    assert_eq!(decoded.ok(), Some((String::new(), visible)));

    let sign = data(
        "Sign",
        place,
        &[("FrontText", side(&[("Text", "Hi"), ("TextOwner", "1234")]))],
    );
    let seen = data("Sign", place, &[("FrontText", side(&[("Text", "Hi")]))]);
    assert_eq!(visible_block_data(&sign), seen);
    let shelf = data("Shelf", place, &secret[..1]);
    assert_eq!(visible_block_data(&shelf), shelf);

    assert!(world.set_state(place, block("minecraft:barrel")).is_ok());
    assert!(world.block_data(place).is_some());
    assert!(world.set(place, air()).is_ok());
    assert_eq!(world.block_data(place), None);
    assert_eq!(
        world.set_block_data([99, 0, 0], sign),
        Err(WorldError::NotLoaded([6, 0]))
    );
}

fn entity(identifier: &str) -> Arc<NbtTag> {
    let identifier = NbtTag::String(identifier.to_owned());
    let fields = [("identifier".to_owned(), identifier)];
    Arc::new(NbtTag::Compound(fields.into()))
}

#[test]
fn entities_survive_the_disk_and_their_record_leaves_with_the_last_one() {
    let entities = vec![entity("minecraft:item"), entity("someone:else")];
    let mut world = World::flat(air(), &[]);
    let stored = |world: &World| {
        let records = world
            .unsaved_columns()
            .first()
            .map(|unsaved| save(&unsaved.column))
            .unwrap_or_default();
        let record = records.iter().find(|record| suffix(record) == [0x32]);
        (record.cloned(), load(&records))
    };

    assert_eq!(
        world.set_entities(HERE, entities.clone()),
        Err(WorldError::NotLoaded(HERE))
    );
    world.load(HERE, Column::empty(air()));
    assert_eq!(world.set_entities(HERE, Vec::new()), Ok(()));
    assert!(world.unsaved_columns().is_empty());

    assert_eq!(world.set_entities(HERE, entities.clone()), Ok(()));
    let (record, loaded) = stored(&world);
    assert!(record.is_some_and(|record| record.value.is_some()));
    let Ok(Some(loaded)) = loaded else {
        unreachable!("{loaded:?}")
    };
    assert_eq!(loaded.entities(), entities);

    assert_eq!(world.set_entities(HERE, Vec::new()), Ok(()));
    let (record, loaded) = stored(&world);
    assert!(record.is_some_and(|record| record.value.is_none()));
    assert!(matches!(loaded, Ok(Some(loaded)) if loaded.entities().is_empty()));
}

#[test]
fn damaged_entities_are_errors_and_protected_columns_keep_theirs() {
    let mut records = one_stone();
    for record in &mut records {
        if suffix(record) == [0x32] {
            record.value = Some(vec![10, 0].into());
        }
    }
    assert!(matches!(load(&records), Err(DiskError::Nbt(_))));

    let mut world = World::flat(air(), &[]);
    world.load(HERE, Column::empty(air()).protect());
    assert!(!world.is_editable(HERE));
    assert_eq!(
        world.set_entities(HERE, vec![entity("minecraft:item")]),
        Err(WorldError::Protected(HERE))
    );
    assert_eq!(world.entities(HERE), []);
}

#[test]
fn an_upgraded_column_keeps_the_marker_of_its_old_version() {
    const KEY_OLD_VERSION: u8 = 0x76;
    const LEGACY_VERSION: u8 = 19;
    let mut key = column_prefix(HERE).to_vec();
    key.push(KEY_OLD_VERSION);
    let marker = DiskRecord {
        key,
        value: Some(vec![LEGACY_VERSION].into()),
    };
    let mut last = one_stone();
    last.push(marker.clone());
    let mut first = one_stone();
    first.insert(0, marker.clone());
    for records in [last, first] {
        assert!(matches!(load(&records), Ok(Some(_))));
    }
    assert!(matches!(
        load(&[marker]),
        Err(DiskError::UnsupportedChunkVersion(_))
    ));
}

#[test]
fn pending_blocks_survive_the_disk_and_damage_only_forgets_them() {
    let [x, z] = HERE.map(|axis| axis * 16);
    let inside = BTreeSet::from([[x, 0, z], [x + 15, MAX_Y, z + 15]]);
    let mut world = World::flat(air(), &[]);
    world.load(HERE, Column::empty(air()));
    let mut with_strangers = inside.clone();
    with_strangers.extend([[x - 1, 0, z], [x, MAX_Y + 1, z]]);
    assert_eq!(world.set_pending(HERE, with_strangers), Ok(()));
    let saved = |world: &World| save(&world.unsaved_columns()[0].column);
    let mut records = saved(&world);
    let pending = |records: &[DiskRecord]| {
        let loaded = load(records).ok().flatten();
        loaded.map(|column| column.pending().clone())
    };
    assert_eq!(pending(&records), Some(inside));

    let index = records.iter().position(|record| suffix(record) == [0x33]);
    let index = index.unwrap();
    let healthy = records[index].value.clone().unwrap();
    for length in 0..healthy.len() {
        records[index].value = Some(healthy.slice(..length));
        assert_eq!(pending(&records), Some(BTreeSet::new()));
    }

    assert_eq!(world.set_pending(HERE, BTreeSet::new()), Ok(()));
    assert!(saved(&world)[index].value.is_none());
}
