use xo_binary::Writer;

pub(crate) const BLOCKS_PER_SUB_CHUNK: usize = 4_096;

const SUB_CHUNK_VERSION: u8 = 9;
const NETWORK_FLAG: u8 = 1;
const PALETTE_BITS: [u32; 8] = [1, 2, 3, 4, 5, 6, 8, 16];

pub(crate) fn write_sub_chunk(writer: &mut Writer<'_>, index: i8, blocks: &[u32]) {
    writer.write_u8(SUB_CHUNK_VERSION);
    writer.write_u8(1);
    writer.write_u8(u8::from_ne_bytes(index.to_ne_bytes()));
    let mut palette: Vec<u32> = Vec::new();
    let mut indices: Vec<u32> = Vec::with_capacity(blocks.len());
    for block in blocks {
        let position = match palette.iter().position(|entry| entry == block) {
            Some(position) => position,
            None => {
                palette.push(*block);
                palette.len() - 1
            }
        };
        indices.push(u32::try_from(position).unwrap_or(0));
    }
    if let [single] = palette.as_slice() {
        writer.write_u8(NETWORK_FLAG);
        writer.write_var_i32(as_signed(*single));
        return;
    }
    let bits = PALETTE_BITS
        .into_iter()
        .find(|bits| palette.len() <= 1 << bits)
        .unwrap_or(16);
    let per_word = 32 / bits as usize;
    writer.write_u8((u8::try_from(bits).unwrap_or(16) << 1) | NETWORK_FLAG);
    for chunk in indices.chunks(per_word) {
        let word = chunk.iter().enumerate().fold(0_u32, |word, (slot, index)| {
            word | (index << (slot as u32 * bits))
        });
        writer.write_u32_le(word);
    }
    writer.write_var_i32(i32::try_from(palette.len()).unwrap_or(i32::MAX));
    for entry in palette {
        writer.write_var_i32(as_signed(entry));
    }
}

fn as_signed(value: u32) -> i32 {
    i32::from_ne_bytes(value.to_ne_bytes())
}
