use std::sync::LazyLock;

use xo_binary::Reader;
use xo_nbt::{NbtEncoding, NbtTag};
use xo_protocol::{BlockPalette, SUB_CHUNKS_PER_COLUMN};
use xo_world::{
    BLOCK_STATE_VERSION, BlockUpgrades, CHUNK_VERSION, Column, DiskError, DiskRecord, MAX_Y, MIN_Y,
    OLDEST_CHUNK_VERSION, column_prefix,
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
    assert_eq!(records.len(), 3 + SUB_CHUNKS_PER_COLUMN);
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
    assert_eq!(removed.count(), SUB_CHUNKS_PER_COLUMN);
    assert!(matches!(load(&records), Ok(Some(_))));
}

#[test]
fn unknown_blocks_are_refused_instead_of_replaced() {
    let mut column = Column::empty(air());
    column.set([0, 0, 0], 12_345);
    assert_eq!(
        column.to_disk(HERE, &PALETTE),
        Err(DiskError::UnknownBlock(12_345))
    );
    column.set([0, 0, 0], block("minecraft:stone"));
    assert!(column.to_disk(HERE, &PALETTE).is_ok());

    let renamed = with_sub_chunk(|bytes| {
        if let Some(at) = bytes.windows(5).position(|name| name == b"stone") {
            bytes[at] = b'x';
        }
    });
    assert_eq!(
        renamed.err(),
        Some(DiskError::UnknownState("minecraft:xtone".to_owned()))
    );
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
    assert_eq!(
        rename(BLOCK_STATE_VERSION).err(),
        Some(DiskError::UnknownState("minecraft:grass".to_owned()))
    );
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
