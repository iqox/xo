use std::error::Error;

use crate::data::{Ledger, LedgerError};

pub type SetupError = Box<dyn Error + Send + Sync>;

#[derive(Default)]
pub struct Setup {
    ledger: Option<Box<dyn Ledger>>,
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

    pub fn take_ledger(&mut self) -> Option<Box<dyn Ledger>> {
        self.ledger.take()
    }
}
