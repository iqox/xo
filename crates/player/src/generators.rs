use std::collections::BTreeMap;
use std::sync::Arc;

use xo_config::GENERATOR_CHARACTERS;
use xo_protocol::BlockPalette;
use xo_world::Generator;

use crate::level::{full_name, with_block_property};
use crate::setup::SetupError;

pub const FLAT_GENERATOR: &str = "flat";
const AIR: &str = "minecraft:air";

type Create =
    Box<dyn FnOnce(&GeneratorBlocks<'_>) -> Result<Arc<dyn Generator>, SetupError> + Send>;

pub struct GeneratorBlocks<'a> {
    palette: &'a BlockPalette,
    air: u32,
}

impl GeneratorBlocks<'_> {
    #[must_use]
    pub fn air(&self) -> u32 {
        self.air
    }

    pub fn block(&self, name: &str) -> Result<u32, SetupError> {
        let block = self.palette.default_state(&full_name(name));
        block.ok_or_else(|| format!("the block {name} does not exist").into())
    }

    #[must_use]
    pub fn with_property(&self, block: u32, name: &str, value: i32) -> Option<u32> {
        with_block_property(self.palette, block, name, value)
    }
}

#[derive(Default)]
pub struct GeneratorPlans(BTreeMap<&'static str, Create>);

impl GeneratorPlans {
    pub(crate) fn add<G: Generator>(
        &mut self,
        name: &'static str,
        create: impl FnOnce(&GeneratorBlocks<'_>) -> Result<G, SetupError> + Send + 'static,
    ) -> Result<(), SetupError> {
        let is_plain = |sign: char| matches!(sign, 'a'..='z' | '0'..='9' | '-' | '_');
        if !GENERATOR_CHARACTERS.contains(&name.len()) || !name.chars().all(is_plain) {
            return Err(format!(
                "\"{name}\" is not a generator name, which has from 1 to 32 lowercase letters, digits, `-`, or `_`"
            )
            .into());
        }
        if name == FLAT_GENERATOR || self.0.contains_key(name) {
            return Err(format!("there is already a generator named \"{name}\"").into());
        }
        let create: Create = Box::new(|blocks| Ok(Arc::new(create(blocks)?)));
        self.0.insert(name, create);
        Ok(())
    }

    pub fn create(self, palette: &BlockPalette) -> Result<Generators, SetupError> {
        let air = palette
            .default_state(AIR)
            .ok_or("the block air does not exist")?;
        let blocks = GeneratorBlocks { palette, air };
        let created = self.0.into_iter().map(|(name, create)| {
            let generator = create(&blocks)
                .map_err(|err| format!("the generator \"{name}\" did not start: {err}"))?;
            Ok((name, generator))
        });
        Ok(Generators(created.collect::<Result<_, SetupError>>()?))
    }
}

#[derive(Clone, Default)]
pub struct Generators(BTreeMap<&'static str, Arc<dyn Generator>>);

impl Generators {
    pub fn find(&self, name: &str) -> Result<Arc<dyn Generator>, SetupError> {
        self.0.get(name).cloned().ok_or_else(|| {
            let known: Vec<&str> = [FLAT_GENERATOR]
                .into_iter()
                .chain(self.0.keys().copied())
                .collect();
            format!(
                "no module brings the generator \"{name}\", there are only: {}",
                known.join(", ")
            )
            .into()
        })
    }
}
