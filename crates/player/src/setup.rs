use std::error::Error;

use crate::data::{Ledger, LedgerError};
use crate::hall::{Hall, HallPlan, MAX_HALLS};

pub type SetupError = Box<dyn Error + Send + Sync>;

#[derive(Default)]
pub struct Setup {
    ledger: Option<Box<dyn Ledger>>,
    halls: Vec<HallPlan>,
}

impl Setup {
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

    pub fn take_halls(&mut self) -> Vec<HallPlan> {
        std::mem::take(&mut self.halls)
    }

    pub fn take_ledger(&mut self) -> Option<Box<dyn Ledger>> {
        self.ledger.take()
    }
}
