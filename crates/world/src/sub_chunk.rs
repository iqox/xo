use std::sync::Arc;

use xo_binary::Writer;

pub(crate) const BLOCKS_PER_SUB_CHUNK: usize = 4_096;

pub(crate) const SUB_CHUNK_VERSION: u8 = 9;
const NETWORK_FLAG: u8 = 1;
const INDEX_WIDTHS: [u32; 9] = [0, 1, 2, 3, 4, 5, 6, 8, 16];

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct UnknownState {
    pub(crate) name: String,
    pub(crate) stored: Box<[u8]>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PlacedBlock {
    pub(crate) block: u32,
    pub(crate) unknown: Option<Arc<UnknownState>>,
}

impl From<u32> for PlacedBlock {
    fn from(block: u32) -> Self {
        Self {
            block,
            unknown: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PaletteEntry {
    placed: PlacedBlock,
    uses: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SubChunk {
    width: u32,
    palette: Vec<PaletteEntry>,
    words: Vec<u32>,
}

impl SubChunk {
    pub(crate) fn filled(block: u32) -> Self {
        Self {
            width: 0,
            palette: vec![PaletteEntry {
                placed: block.into(),
                uses: BLOCKS_PER_SUB_CHUNK,
            }],
            words: Vec::new(),
        }
    }

    pub(crate) fn from_indices(
        width: u32,
        palette: Vec<impl Into<PlacedBlock>>,
        words: Vec<u32>,
    ) -> Option<Self> {
        let palette = palette
            .into_iter()
            .map(|placed| PaletteEntry {
                placed: placed.into(),
                uses: 0,
            })
            .collect();
        let mut sub_chunk = Self {
            width,
            palette,
            words,
        };
        if sub_chunk.words.len() != word_count(width)? {
            return None;
        }
        for slot in 0..BLOCKS_PER_SUB_CHUNK {
            let index = sub_chunk.index(slot);
            sub_chunk.palette.get_mut(index)?.uses += 1;
        }
        if sub_chunk.palette.len() > BLOCKS_PER_SUB_CHUNK {
            sub_chunk.forget_unused();
        }
        Some(sub_chunk)
    }

    fn forget_unused(&mut self) {
        let mut kept = 0;
        let places: Vec<usize> = self
            .palette
            .iter()
            .map(|entry| {
                let place = kept;
                kept += usize::from(entry.uses != 0);
                place
            })
            .collect();
        self.palette.retain(|entry| entry.uses != 0);
        for slot in 0..BLOCKS_PER_SUB_CHUNK {
            self.set_index(slot, places[self.index(slot)]);
        }
    }

    pub(crate) fn width(&self) -> u32 {
        self.width
    }

    pub(crate) fn words(&self) -> &[u32] {
        &self.words
    }

    pub(crate) fn palette(&self) -> impl ExactSizeIterator<Item = Option<&PlacedBlock>> {
        let entries = self.palette.iter();
        entries.map(|entry| (entry.uses != 0).then_some(&entry.placed))
    }

    pub(crate) fn block(&self, slot: usize) -> u32 {
        self.placed(slot).block
    }

    pub(crate) fn placed(&self, slot: usize) -> &PlacedBlock {
        &self.palette[self.index(slot)].placed
    }

    pub(crate) fn set(&mut self, slot: usize, placed: impl Into<PlacedBlock>) {
        let placed = placed.into();
        let previous = self.index(slot);
        if self.palette[previous].placed == placed {
            return;
        }
        self.palette[previous].uses -= 1;
        let index = self.index_of(placed);
        self.palette[index].uses += 1;
        self.set_index(slot, index);
    }

    pub(crate) fn is_filled_with(&self, block: u32) -> bool {
        self.palette
            .iter()
            .all(|entry| entry.uses == 0 || entry.placed.block == block)
    }

    pub(crate) fn write(&self, writer: &mut Writer<'_>) {
        self.write_entries(writer, NETWORK_FLAG, Writer::write_var_i32);
    }

    pub(crate) fn write_biomes_disk(&self, writer: &mut Writer<'_>) {
        self.write_entries(writer, 0, Writer::write_i32_le);
    }

    fn write_entries<'a>(
        &self,
        writer: &mut Writer<'a>,
        flag: u8,
        write_int: fn(&mut Writer<'a>, i32),
    ) {
        writer.write_u8((u8::try_from(self.width).unwrap_or(0) << 1) | flag);
        for word in &self.words {
            writer.write_u32_le(*word);
        }
        if self.width != 0 {
            write_int(
                writer,
                i32::try_from(self.palette.len()).unwrap_or(i32::MAX),
            );
        }
        for entry in &self.palette {
            write_int(writer, entry.placed.block.cast_signed());
        }
    }

    fn index_of(&mut self, placed: PlacedBlock) -> usize {
        let mut entries = self.palette.iter();
        if let Some(index) = entries.position(|entry| entry.placed == placed) {
            return index;
        }
        let entry = PaletteEntry { placed, uses: 0 };
        if let Some(index) = self.palette.iter().position(|entry| entry.uses == 0) {
            self.palette[index] = entry;
            return index;
        }
        self.palette.push(entry);
        if self.palette.len() > 1 << self.width {
            self.widen();
        }
        self.palette.len() - 1
    }

    fn widen(&mut self) {
        let width = INDEX_WIDTHS
            .into_iter()
            .find(|width| self.palette.len() <= 1 << width)
            .unwrap_or(16);
        let indices: Vec<usize> = (0..BLOCKS_PER_SUB_CHUNK)
            .map(|slot| self.index(slot))
            .collect();
        self.width = width;
        self.words = vec![0; word_count(width).unwrap_or(0)];
        for (slot, index) in indices.into_iter().enumerate() {
            self.set_index(slot, index);
        }
    }

    pub(crate) fn index(&self, slot: usize) -> usize {
        if self.width == 0 {
            return 0;
        }
        let per_word = per_word(self.width);
        let word = self.words[slot / per_word] as usize;
        (word >> ((slot % per_word) * self.width as usize)) & self.mask()
    }

    fn set_index(&mut self, slot: usize, index: usize) {
        if self.width == 0 {
            return;
        }
        let per_word = per_word(self.width);
        let shift = (slot % per_word) * self.width as usize;
        let mask = self.mask();
        let word = &mut self.words[slot / per_word];
        let cleared = *word as usize & !(mask << shift);
        *word = u32::try_from(cleared | (index << shift)).unwrap_or(*word);
    }

    fn mask(&self) -> usize {
        (1 << self.width) - 1
    }
}

pub(crate) fn word_count(width: u32) -> Option<usize> {
    match width {
        0 => Some(0),
        _ if INDEX_WIDTHS.contains(&width) => Some(BLOCKS_PER_SUB_CHUNK.div_ceil(per_word(width))),
        _ => None,
    }
}

fn per_word(width: u32) -> usize {
    32 / width as usize
}
