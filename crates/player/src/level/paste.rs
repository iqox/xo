use super::Level;
use super::control::{Control, EditError};
use crate::container::new_block_data;
use crate::fact::News;
use crate::module::Module;
use crate::structure::{Structure, StructureBuilder, StructureError, placed_from};
use crate::zone::Zone;

const BLOCKS_PER_TICK: usize = 8_192;

struct Paste {
    structure: Structure,
    blocks: Vec<u32>,
    corner: [i32; 3],
    zone: Zone,
    next: usize,
}

impl<M: Module> Control<'_, M> {
    pub fn capture(&self, zone: Zone) -> Result<Structure, EditError> {
        self.level.check_loaded(zone)?;
        let (low, high) = (zone.min(), zone.max());
        let size = std::array::from_fn(|axis| high[axis] - low[axis] + 1);
        let world = &self.level.world;
        let named = |block| {
            let state = self.level.catalog.blocks.state(block)?;
            Some((state.name.as_str(), &state.states))
        };
        let mut builder = StructureBuilder::new(low, size);
        for position in builder.positions() {
            let covered = world.second_layer(position);
            let covered = covered.filter(|block| *block != world.air());
            let data = world.block_data(position).map(|data| &**data);
            builder.add([world.block(position), covered], named, data);
        }
        Ok(builder.finish())
    }

    pub fn paste(
        &mut self,
        structure: Structure,
        corner: [i32; 3],
        then: impl FnOnce(&mut M, &mut Control<'_, M>, Result<(), EditError>) + Send + 'static,
    ) -> Result<(), StructureError> {
        let mut paste = self.level.prepare_paste(structure, corner)?;
        let result = self.level.paste_next(&mut paste);
        self.after(1, move |module, control| {
            control.finish_paste(module, paste, result, then);
        });
        Ok(())
    }

    fn finish_paste(
        &mut self,
        module: &mut M,
        mut paste: Paste,
        result: Result<bool, EditError>,
        then: impl FnOnce(&mut M, &mut Control<'_, M>, Result<(), EditError>) + Send + 'static,
    ) {
        let result = match result {
            Ok(false) => self.level.paste_next(&mut paste),
            done => done,
        };
        if result == Ok(false) {
            self.after(1, move |module, control| {
                control.finish_paste(module, paste, Ok(false), then);
            });
            return;
        }
        self.level.release(paste.zone);
        then(module, self, result.map(drop));
    }
}

impl Level {
    fn prepare_paste(
        &mut self,
        structure: Structure,
        corner: [i32; 3],
    ) -> Result<Paste, StructureError> {
        let size = structure.size();
        if size.iter().any(|side| *side <= 0) {
            return Err(StructureError::Invalid("size"));
        }
        let opposite: [Option<i32>; 3] =
            std::array::from_fn(|axis| corner[axis].checked_add(size[axis] - 1));
        let [Some(x), Some(y), Some(z)] = opposite else {
            return Err(StructureError::Invalid("place"));
        };
        let zone = Zone::between(corner, [x, y, z]);
        self.check_editable(zone)?;
        let blocks = structure.palette.iter().map(|block| {
            let palette = &self.catalog.blocks;
            self.upgrades
                .resolve(palette, &block.name, &block.states, block.version)
                .map(|resolved| resolved.block)
                .map_err(StructureError::UnknownBlock)
        });
        let blocks = blocks.collect::<Result<Vec<u32>, StructureError>>()?;
        self.keep(zone)?;
        Ok(Paste {
            structure,
            blocks,
            corner,
            zone,
            next: 0,
        })
    }

    fn paste_next(&mut self, paste: &mut Paste) -> Result<bool, EditError> {
        let count = paste.structure.layers[0].len();
        if paste.next >= count {
            return Ok(true);
        }
        let budget = BLOCKS_PER_TICK.saturating_sub(self.pasted_this_tick);
        if budget == 0 {
            return Ok(false);
        }
        let end = count.min(paste.next + budget);
        let mut result = Ok(());
        while paste.next < end && result.is_ok() {
            result = self.paste_block(paste, paste.next);
            paste.next += 1;
            self.pasted_this_tick += 1;
        }
        self.show_containers();
        let is_over = paste.next == count || result.is_err();
        if is_over && !self.answers_an_edit {
            self.facts.push_back(News::Edited(paste.zone));
        }
        result.map(|()| is_over)
    }

    fn paste_block(&mut self, paste: &Paste, index: usize) -> Result<(), EditError> {
        let named = |layer: &[i32]| {
            let place = usize::try_from(*layer.get(index)?).ok()?;
            paste.blocks.get(place).copied()
        };
        let [first, second] = &paste.structure.layers;
        let Some(block) = named(first) else {
            return Ok(());
        };
        let [x, y, z] = paste.structure.position_of(index);
        let [east, up, south] = paste.corner;
        let position = [east + x, up + y, south + z];
        let air = self.world.air();
        let covered = named(second).filter(|covered| *covered != air && block != air);
        let state = self.catalog.blocks.state(block);
        let name = &state.ok_or(EditError::UnknownBlock(block))?.name;
        let data = paste.structure.data.get(&index);
        let data = data.map(|data| placed_from(data.clone(), paste.corner));
        let data = data.or_else(|| new_block_data(name));
        let is_same = self.world.block(position) == Some(block)
            && self.world.second_layer(position).unwrap_or(air) == covered.unwrap_or(air)
            && self.world.block_data(position).is_none();
        if is_same && data.is_none() {
            return Ok(());
        }
        self.put_block(position, block, data)?;
        if let Some(covered) = covered {
            self.world.set_second_layer(position, covered)?;
        }
        Ok(())
    }
}
