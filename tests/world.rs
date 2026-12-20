use std::collections::BTreeSet;

use bytes::Bytes;
use xo_protocol::LevelChunk;
use xo_world::{MAX_Y, MIN_Y, World, WorldError};

const AIR: u32 = 0x1234_5678;
const STONE: u32 = 0x8031_0e21;
const GRASS: u32 = 0x0abc_def0;

fn floor(block: u32) -> Vec<u32> {
    let mut layers = vec![AIR; 127];
    layers.push(block);
    layers
}

fn world() -> Flat {
    Flat(World::flat(AIR, &floor(STONE)))
}

struct Flat(World);

impl Flat {
    fn load(&mut self, position: [i32; 2]) {
        self.0.load(position, self.0.generate(position));
    }

    fn set(&mut self, position: [i32; 3], block: u32) -> Result<(), WorldError> {
        self.load([position[0] >> 4, position[2] >> 4]);
        self.0.set(position, block)
    }

    fn block(&mut self, position: [i32; 3]) -> u32 {
        self.load([position[0] >> 4, position[2] >> 4]);
        self.0.block(position).unwrap_or_default()
    }

    fn column(&mut self, x: i32, z: i32) -> LevelChunk {
        self.load([x, z]);
        self.0.packet([x, z]).unwrap_or(LevelChunk {
            x,
            z,
            sub_chunk_count: u32::MAX,
            payload: Bytes::new(),
        })
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl Cursor<'_> {
    fn byte(&mut self) -> u8 {
        let value = self.bytes.get(self.offset).copied().unwrap_or(0);
        self.offset += 1;
        value
    }

    fn word(&mut self) -> u32 {
        u32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()])
    }

    fn var_i32(&mut self) -> u32 {
        let mut raw = 0_u32;
        for shift in (0..35).step_by(7) {
            let byte = self.byte();
            raw |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
        }
        (raw >> 1) ^ (raw & 1).wrapping_neg()
    }
}

fn decode_column(bytes: &[u8], count: u32) -> (Vec<Vec<u32>>, usize) {
    let mut cursor = Cursor { bytes, offset: 0 };
    let mut sub_chunks = Vec::new();
    for index in 0..count {
        assert_eq!(cursor.byte(), 9);
        assert_eq!(cursor.byte(), 1);
        assert_eq!(i32::from(cursor.byte() as i8), (MIN_Y >> 4) + index as i32);
        let header = cursor.byte();
        assert_eq!(header & 1, 1);
        let bits = u32::from(header >> 1);
        if bits == 0 {
            sub_chunks.push(vec![cursor.var_i32(); 4096]);
            continue;
        }
        let per_word = 32 / bits;
        let words: Vec<u32> = (0..4096_u32.div_ceil(per_word))
            .map(|_| cursor.word())
            .collect();
        let palette: Vec<u32> = (0..cursor.var_i32()).map(|_| cursor.var_i32()).collect();
        let mask = (1_u32 << bits) - 1;
        sub_chunks.push(
            (0..4096_u32)
                .map(|slot| {
                    let word = words[(slot / per_word) as usize];
                    let index = (word >> ((slot % per_word) * bits)) & mask;
                    palette[index as usize]
                })
                .collect(),
        );
    }
    let mut biomes = vec![1_u8, 2];
    biomes.extend([0xff; 23]);
    biomes.push(0);
    assert_eq!(&bytes[cursor.offset..], biomes.as_slice());
    (sub_chunks, cursor.offset)
}

fn assert_column_matches(world: &mut Flat, x: i32, z: i32) -> u32 {
    let chunk = world.column(x, z);
    assert_eq!((chunk.x, chunk.z), (x, z));
    let (sub_chunks, _) = decode_column(&chunk.payload, chunk.sub_chunk_count);
    for (index, blocks) in sub_chunks.iter().enumerate() {
        for (slot, block) in blocks.iter().enumerate() {
            let slot = slot as i32;
            let position = [
                (x << 4) + (slot >> 8),
                MIN_Y + 16 * index as i32 + (slot & 0xf),
                (z << 4) + ((slot >> 4) & 0xf),
            ];
            assert_eq!(*block, world.block(position), "{position:?}");
        }
    }
    let top = MIN_Y + 16 * chunk.sub_chunk_count as i32;
    for y in top..top + 16 {
        assert_eq!(world.block([x << 4, y, z << 4]), AIR);
    }
    chunk.sub_chunk_count
}

#[test]
fn generates_the_same_layers_everywhere() {
    let mut world = Flat(World::flat(AIR, &[1, 2, 2, 3]));
    for [x, z] in [[0, 0], [-1, 15], [160_000, -320_016], [i32::MIN, i32::MAX]] {
        for (y, expected) in (MIN_Y..).zip([1, 2, 2, 3, AIR]) {
            assert_eq!(world.block([x, y, z]), expected, "{x} {y} {z}");
        }
    }
    assert_eq!(assert_column_matches(&mut world, 3, -5), 1);
}

#[test]
fn layers_stop_at_the_world_height() {
    let mut world = Flat(World::flat(AIR, &[STONE; 400]));
    assert_eq!(world.block([0, MAX_Y, 0]), STONE);
    assert_eq!(world.block([0, MAX_Y + 1, 0]), AIR);
    let mut empty = Flat(World::flat(AIR, &[]));
    assert_eq!(empty.column(0, 0).sub_chunk_count, 0);
}

#[test]
fn generated_columns_share_their_packet_until_one_is_edited() {
    let mut world = world();
    let first = world.column(0, 0);
    let second = world.column(7, -7);
    assert_eq!((second.x, second.z), (7, -7));
    assert_eq!(first.payload.as_ptr(), second.payload.as_ptr());
    assert_eq!(world.set([0, 63, 0], GRASS), Ok(()));
    assert_ne!(world.column(0, 0).payload, second.payload);
    assert_eq!(world.block([7 * 16, 63, -7 * 16]), STONE);
    assert_eq!(world.column(8, 8).payload, second.payload);
}

#[test]
fn encodes_columns_that_decode_back_to_the_world() {
    let mut world = world();
    assert_eq!(assert_column_matches(&mut world, 0, 0), 8);
    assert_eq!(assert_column_matches(&mut world, -1, 1), 8);
    assert_eq!(assert_column_matches(&mut world, 5, 5), 8);
    assert_eq!(assert_column_matches(&mut world, -40, 77), 8);

    assert_eq!(world.set([5, 100, 5], 7), Ok(()));
    assert_eq!(world.set([0, MIN_Y, 0], 8), Ok(()));
    for (offset, block) in (0..300).zip(1_000_u32..) {
        assert_eq!(world.set([offset % 16, 120, offset / 16], block), Ok(()));
    }
    for (offset, block) in (0..20).zip(5_000_u32..) {
        assert_eq!(world.set([offset, -10, 3], block), Ok(()));
    }
    assert_eq!(assert_column_matches(&mut world, 0, 0), 12);
    assert_eq!(assert_column_matches(&mut world, 1, 0), 8);
}

#[test]
fn removing_the_floor_leaves_only_biomes() {
    let mut world = world();
    for x in 144..160 {
        for z in -144..-128 {
            assert_eq!(world.set([x, 63, z], AIR), Ok(()));
        }
    }
    let chunk = world.column(9, -9);
    assert_eq!(chunk.sub_chunk_count, 0);
    let mut expected = vec![1_u8, 2];
    expected.extend([0xff; 23]);
    expected.push(0);
    assert_eq!(chunk.payload.as_ref(), expected.as_slice());
}

#[test]
fn restoring_a_generated_block_forgets_the_edit() {
    let mut world = world();
    assert_eq!(world.set([100, 80, 100], STONE), Ok(()));
    assert_eq!(world.column(6, 6).sub_chunk_count, 10);
    assert_eq!(world.set([100, 80, 100], AIR), Ok(()));
    assert_eq!(world.column(6, 6).sub_chunk_count, 8);
    assert_eq!(world.set([0, 63, 0], AIR), Ok(()));
    assert_eq!(world.block([0, 63, 0]), AIR);
    assert_eq!(world.set([0, 63, 0], STONE), Ok(()));
    assert_eq!(world.block([0, 63, 0]), STONE);
}

#[test]
fn rejects_blocks_outside_the_world_and_keeps_no_edit_limit() {
    let mut world = world();
    assert_eq!(
        world.set([0, 320, 0], STONE),
        Err(WorldError::OutOfBounds([0, 320, 0]))
    );
    assert_eq!(
        world.set([0, -65, 0], STONE),
        Err(WorldError::OutOfBounds([0, -65, 0]))
    );
    for index in 0..131_072_i32 {
        let position = [index & 15, MIN_Y + (index >> 8) % 384, (index >> 4) & 15];
        assert_eq!(world.set(position, 10 + index.unsigned_abs() % 12), Ok(()));
    }
    assert_eq!(assert_column_matches(&mut world, 0, 0), 24);
}

#[test]
fn columns_beyond_the_coordinate_range_are_empty() {
    let mut world = world();
    for [x, z] in [[i32::MAX, 0], [0, i32::MIN], [134_217_728, 134_217_728]] {
        assert_eq!(world.column(x, z).sub_chunk_count, 0);
    }
    assert_eq!(world.column(134_217_727, -134_217_728).sub_chunk_count, 8);
}

#[test]
fn every_palette_width_reads_back_what_was_written() {
    for kinds in [1, 2, 3, 4, 5, 8, 9, 16, 17, 32, 33, 64, 65, 256, 257, 4_096] {
        let mut world = world();
        for slot in 0..4_096_i32 {
            let position = [slot >> 8, slot & 15, (slot >> 4) & 15];
            let block = 100 + slot.unsigned_abs() % kinds;
            assert_eq!(world.set(position, block), Ok(()));
        }
        for slot in 0..4_096_i32 {
            let position = [slot >> 8, slot & 15, (slot >> 4) & 15];
            assert_eq!(world.block(position), 100 + slot.unsigned_abs() % kinds);
        }
        assert_eq!(assert_column_matches(&mut world, 0, 0), 8);
    }
}

#[test]
fn replacing_one_block_many_times_does_not_grow_the_column() {
    let mut world = world();
    assert_eq!(world.set([0, 0, 0], 1_000), Ok(()));
    let size = world.column(0, 0).payload.len();
    for block in 1_001..20_000 {
        assert_eq!(world.set([0, 0, 0], block), Ok(()));
    }
    assert!(world.column(0, 0).payload.len() <= size + 8);
    assert_eq!(assert_column_matches(&mut world, 0, 0), 8);
}

#[test]
fn a_column_packet_is_reused_until_a_block_changes() {
    let mut world = world();
    assert_eq!(world.set([1, 64, 1], STONE), Ok(()));
    let first = world.column(0, 0);
    assert_eq!(first.payload.as_ptr(), world.column(0, 0).payload.as_ptr());
    assert_eq!(world.set([1, 64, 1], STONE), Ok(()));
    assert_eq!(first.payload.as_ptr(), world.column(0, 0).payload.as_ptr());
    assert_eq!(world.set([1, 64, 1], GRASS), Ok(()));
    assert_ne!(first, world.column(0, 0));
}

#[test]
fn only_loaded_columns_can_be_read_or_changed() {
    let mut world = World::flat(AIR, &floor(STONE));
    assert_eq!(world.block([0, 63, 0]), None);
    assert_eq!(world.packet([0, 0]), None);
    assert_eq!(
        world.set([17, 63, -1], AIR),
        Err(WorldError::NotLoaded([1, -1]))
    );
    world.load([0, 0], world.generate([0, 0]));
    assert!(world.is_loaded([0, 0]));
    assert_eq!(world.block([0, 63, 0]), Some(STONE));
    assert_eq!(world.block([0, 1_000, 0]), Some(AIR));
    assert_eq!(world.set([0, 63, 0], GRASS), Ok(()));
    world.load([0, 0], world.generate([0, 0]));
    assert_eq!(world.block([0, 63, 0]), Some(GRASS));
}

#[test]
fn unloading_keeps_used_and_edited_columns() {
    let mut world = World::flat(AIR, &floor(STONE));
    for x in 0..10 {
        world.load([x, 0], world.generate([x, 0]));
    }
    assert_eq!(world.set([16, 63, 0], AIR), Ok(()));
    assert_eq!(world.set([32, 63, 0], STONE), Ok(()));
    world.unload_unused(&BTreeSet::from([[5, 0], [70, 0]]));
    assert_eq!(world.loaded_columns(), 2);
    assert!(world.is_loaded([1, 0]) && world.is_loaded([5, 0]));
}

#[test]
fn a_column_is_unsaved_until_its_latest_revision_is_saved() {
    let mut world = World::flat(AIR, &floor(STONE));
    world.load([0, 0], world.generate([0, 0]));
    world.load([1, 0], world.generate([1, 0]));
    assert!(world.unsaved_columns().is_empty());
    assert_eq!(world.set([0, 63, 0], STONE), Ok(()));
    assert!(world.unsaved_columns().is_empty());

    assert_eq!(world.set([0, 64, 0], STONE), Ok(()));
    let unsaved = world.unsaved_columns();
    assert_eq!(unsaved.len(), 1);
    assert_eq!(world.set([0, 64, 0], GRASS), Ok(()));
    assert_eq!(unsaved[0].column.block([0, 64, 0]), STONE);
    world.mark_saved(&[unsaved[0].saved()]);
    world.unload_unused(&BTreeSet::new());
    assert!(world.is_loaded([0, 0]) && !world.is_loaded([1, 0]));

    let unsaved = world.unsaved_columns();
    assert_eq!(unsaved[0].column.block([0, 64, 0]), GRASS);
    world.mark_saved(&[unsaved[0].saved()]);
    assert!(world.unsaved_columns().is_empty());
    world.unload_unused(&BTreeSet::new());
    assert_eq!(world.loaded_columns(), 0);
}

#[test]
fn protected_columns_are_shown_but_never_changed() {
    let mut world = World::flat(AIR, &floor(STONE));
    world.load([0, 0], world.generate([0, 0]).protect());
    assert_eq!(
        world.set([0, 63, 0], AIR),
        Err(WorldError::Protected([0, 0]))
    );
    assert_eq!(world.block([0, 63, 0]), Some(STONE));
    assert!(world.packet([0, 0]).is_some());
    assert!(world.unsaved_columns().is_empty());
}
