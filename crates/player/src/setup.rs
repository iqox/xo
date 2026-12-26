use std::collections::BTreeSet;
use std::error::Error;

use bytes::Bytes;
use serde::de::DeserializeOwned;
use xo_pack::{Pack, PackSet};
use xo_protocol::SpawnCatalog;
use xo_world::Generator;

use crate::custom::{CustomContent, CustomItem};
use crate::custom_block::CustomBlock;
use crate::data::{Ledger, LedgerError};
use crate::generators::{GeneratorBlocks, GeneratorPlans};
use crate::hall::{Hall, HallPlan, MAX_HALLS};
use crate::options::OptionPlans;
use crate::recipe::Recipe;

pub type SetupError = Box<dyn Error + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Feature {
    Combat,
    Projectiles,
    Hunger,
    Hazards,
    Meals,
    Experience,
    Crafting,
    Furnaces,
    Enchanting,
    Anvils,
    Liquids,
    Gravity,
    Plants,
    Beds,
    Frames,
    Paintings,
}

impl Feature {
    pub const ALL: [Self; 16] = [
        Self::Combat,
        Self::Projectiles,
        Self::Hunger,
        Self::Hazards,
        Self::Meals,
        Self::Experience,
        Self::Crafting,
        Self::Furnaces,
        Self::Enchanting,
        Self::Anvils,
        Self::Liquids,
        Self::Gravity,
        Self::Plants,
        Self::Beds,
        Self::Frames,
        Self::Paintings,
    ];
}

#[derive(Default)]
pub struct Setup {
    turned_off: BTreeSet<Feature>,
    ledger: Option<Box<dyn Ledger>>,
    halls: Vec<HallPlan>,
    packs: Vec<Pack>,
    are_packs_required: bool,
    content: CustomContent,
    recipes: Vec<Recipe>,
    generators: GeneratorPlans,
    options: OptionPlans,
}

impl Setup {
    pub fn turn_off(&mut self, feature: Feature) {
        self.turned_off.insert(feature);
    }

    #[must_use]
    pub fn is_off(&self, feature: Feature) -> bool {
        self.turned_off.contains(&feature)
    }

    pub fn options<T: DeserializeOwned + Send + Sync + 'static>(
        &mut self,
        name: &'static str,
        defaults: &'static str,
    ) -> Result<(), SetupError> {
        self.options.add::<T>(name, defaults)
    }

    pub fn options_from<T: Send + Sync + 'static>(
        &mut self,
        read: impl Fn() -> Result<T, SetupError> + Send + Sync + 'static,
    ) -> Result<(), SetupError> {
        self.options.add_source(read)
    }

    #[must_use]
    pub fn option_names(&self) -> Vec<&'static str> {
        self.options.file_names()
    }

    pub fn take_options(&mut self) -> OptionPlans {
        std::mem::take(&mut self.options)
    }

    pub fn keep_data_in(
        &mut self,
        connect: impl FnOnce() -> Result<Box<dyn Ledger>, LedgerError>,
    ) -> Result<(), SetupError> {
        if self.ledger.is_some() {
            return Err("another module already chose where to keep the data".into());
        }
        self.ledger = Some(connect()?);
        Ok(())
    }

    pub fn hall<H: Hall>(
        &mut self,
        create: impl Fn() -> H + Send + 'static,
    ) -> Result<(), SetupError> {
        let plan = HallPlan::new(create);
        if self.halls.iter().any(|known| known.kind == plan.kind) {
            return Err(format!("the hall {} is already open", plan.name).into());
        }
        if self.halls.len() == MAX_HALLS {
            return Err(format!("no more than {MAX_HALLS} halls can be open").into());
        }
        self.halls.push(plan);
        Ok(())
    }

    pub fn pack(&mut self, archive: &'static [u8]) -> Result<(), SetupError> {
        let pack = Pack::read(Bytes::from_static(archive));
        let pack = pack.map_err(|err| format!("its resource pack was not accepted: {err}"))?;
        self.packs.push(pack);
        Ok(())
    }

    pub fn add_pack(&mut self, pack: Pack) {
        self.packs.push(pack);
    }

    pub fn try_with(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<(), SetupError>,
    ) -> Result<(), SetupError> {
        let turned_off = self.turned_off.clone();
        let packs = self.packs.len();
        let are_packs_required = self.are_packs_required;
        let content = self.content.clone();
        if let Err(err) = work(self) {
            self.turned_off = turned_off;
            self.packs.truncate(packs);
            self.are_packs_required = are_packs_required;
            self.content = content;
            return Err(err);
        }
        Ok(())
    }

    pub fn item(&mut self, item: CustomItem) -> Result<(), SetupError> {
        self.content.add_item(item)
    }

    pub fn block(&mut self, block: CustomBlock) -> Result<(), SetupError> {
        self.content.add_block(block)
    }

    pub fn generator<G: Generator>(
        &mut self,
        name: &'static str,
        create: impl FnOnce(&GeneratorBlocks<'_>) -> Result<G, SetupError> + Send + 'static,
    ) -> Result<(), SetupError> {
        self.generators.add(name, create)
    }

    pub fn take_generators(&mut self) -> GeneratorPlans {
        std::mem::take(&mut self.generators)
    }

    pub fn complete(&self, catalog: &mut SpawnCatalog) -> Result<(), SetupError> {
        self.content.complete(catalog)
    }

    pub fn apply_packs(&mut self, catalog: &mut SpawnCatalog) -> Result<(), SetupError> {
        if self.packs.is_empty() {
            return Ok(());
        }
        let packs = PackSet::new(self.take_packs(), self.are_packs_required)?;
        catalog.packs = std::sync::Arc::clone(packs.offer());
        Ok(())
    }

    pub fn require_packs(&mut self) {
        self.are_packs_required = true;
    }

    pub fn take_packs(&mut self) -> Vec<Pack> {
        std::mem::take(&mut self.packs)
    }

    #[must_use]
    pub fn are_packs_required(&self) -> bool {
        self.are_packs_required
    }

    pub fn recipes(&mut self, recipes: Vec<Recipe>) {
        self.recipes.extend(recipes);
    }

    pub fn take_recipes(&mut self) -> Vec<Recipe> {
        std::mem::take(&mut self.recipes)
    }

    pub fn take_halls(&mut self) -> Vec<HallPlan> {
        std::mem::take(&mut self.halls)
    }

    pub fn take_ledger(&mut self) -> Option<Box<dyn Ledger>> {
        self.ledger.take()
    }
}

pub fn read_pack(archive: &[u8]) -> Result<Pack, String> {
    Pack::read(Bytes::copy_from_slice(archive)).map_err(|err| err.to_string())
}
