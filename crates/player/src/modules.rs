use std::any::type_name;
use std::fmt;

use xo_command::CommandSetError;

use crate::level::Level;
use crate::module::Module;
use crate::setup::{Setup, SetupError};

type Install = Box<dyn Fn(&mut Level) -> Result<(), CommandSetError> + Send + Sync>;
type Prepare = fn(&mut Setup) -> Result<(), SetupError>;

#[derive(Default)]
pub struct Modules {
    installs: Vec<Install>,
    preparations: Vec<(&'static str, Prepare)>,
}

impl Modules {
    #[must_use]
    pub fn with<M: Module>(mut self, create: impl Fn() -> M + Send + Sync + 'static) -> Self {
        self.installs
            .push(Box::new(move |level| level.install(create())));
        self.preparations.push((type_name::<M>(), M::prepare));
        self
    }

    pub fn prepare(&self) -> Result<Setup, SetupError> {
        let mut setup = Setup::default();
        for (name, prepare) in &self.preparations {
            prepare(&mut setup).map_err(|err| format!("the module {name} did not start: {err}"))?;
        }
        Ok(setup)
    }

    pub fn install_in(&self, level: &mut Level) -> Result<(), CommandSetError> {
        self.installs.iter().try_for_each(|install| install(level))
    }
}

impl fmt::Debug for Modules {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Modules")
            .field("count", &self.installs.len())
            .finish()
    }
}
