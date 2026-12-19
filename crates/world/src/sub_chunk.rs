use xo_binary::Writer;

pub(crate) const BLOCKS_PER_SUB_CHUNK: usize = 4_096;

pub(crate) const SUB_CHUNK_VERSION: u8 = 9;
const NETWORK_FLAG: u8 = 1;
const INDEX_WIDTHS: [u32; 9] = [0, 1, 2, 3, 4, 5, 6, 8, 16];

#[derive(Clone, Debug)]
struct PaletteEntry {
    block: u32,
    uses: usize,
}

#[derive(Clone, Debug)]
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
                block,
                uses: BLOCKS_PER_SUB_CHUNK,
            }],
            words: Vec::new(),
        }
    }

    pub(crate) fn from_indices(width: u32, palette: Vec<u32>, words: Vec<u32>) -> Option<Self> {
        let palette = palette
            .into_iter()
            .map(|block| PaletteEntry { block, uses: 0 })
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
        Some(sub_chunk)
    }

    pub(crate) fn width(&self) -> u32 {
        self.width
    }

    pub(crate) fn words(&self) -> &[u32] {
        &self.words
    }

    pub(crate) fn palette(&self, unused: u32) -> impl ExactSizeIterator<Item = u32> {
        self.palette.iter().map(
            move |entry| {
                if entry.uses == 0 { unused } else { entry.block }
            },
        )
    }

    pub(crate) fn block(&self, slot: usize) -> u32 {
        self.palette[self.index(slot)].block
    }

    pub(crate) fn set(&mut self, slot: usize, block: u32) {
        let previous = self.index(slot);
        if self.palette[previous].block == block {
            return;
        }
        self.palette[previous].uses -= 1;
        let index = self.index_of(block);
        self.palette[index].uses += 1;
        self.set_index(slot, index);
    }

    pub(crate) fn is_filled_with(&self, block: u32) -> bool {
        self.palette
            .iter()
            .all(|entry| entry.uses == 0 || entry.block == block)
    }

    pub(crate) fn write(&self, writer: &mut Writer<'_>, index: i8) {
        writer.write_u8(SUB_CHUNK_VERSION);
        writer.write_u8(1);
        writer.write_u8(u8::from_ne_bytes(index.to_ne_bytes()));
        writer.write_u8((u8::try_from(self.width).unwrap_or(0) << 1) | NETWORK_FLAG);
        for word in &self.words {
            writer.write_u32_le(*word);
        }
        if self.width != 0 {
            writer.write_var_i32(i32::try_from(self.palette.len()).unwrap_or(i32::MAX));
        }
        for entry in &self.palette {
            writer.write_var_i32(entry.block.cast_signed());
        }
    }

    fn index_of(&mut self, block: u32) -> usize {
        if let Some(index) = self.palette.iter().position(|entry| entry.block == block) {
            return index;
        }
        let entry = PaletteEntry { block, uses: 0 };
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

    fn index(&self, slot: usize) -> usize {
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
