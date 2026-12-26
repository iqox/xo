use std::any::type_name;
use std::fmt;

use xo_command::CommandSetError;

use crate::level::Level;
use crate::module::Module;
use crate::setup::{Setup, SetupError};

type Install = Box<dyn Fn(&mut Level) -> Result<(), CommandSetError> + Send + Sync>;
type Prepare = Box<dyn Fn(&mut Setup) -> Result<(), SetupError> + Send + Sync>;

#[derive(Default)]
pub struct Modules {
    installs: Vec<Install>,
    preparations: Vec<(String, Prepare)>,
}

impl Modules {
    #[must_use]
    pub fn with<M: Module>(mut self, create: impl Fn() -> M + Send + Sync + 'static) -> Self {
        self.installs
            .push(Box::new(move |level| level.install(create())));
        self.preparations
            .push((type_name::<M>().to_owned(), Box::new(M::prepare)));
        self
    }

    #[must_use]
    pub fn with_setup(
        mut self,
        name: impl Into<String>,
        prepare: impl Fn(&mut Setup) -> Result<(), SetupError> + Send + Sync + 'static,
    ) -> Self {
        self.preparations.push((name.into(), Box::new(prepare)));
        self
    }

    pub fn prepare(&self) -> Result<Setup, SetupError> {
        let mut setup = Setup::default();
        self.prepare_in(&mut setup)?;
        Ok(setup)
    }

    pub fn prepare_in(&self, setup: &mut Setup) -> Result<(), SetupError> {
        for (name, prepare) in &self.preparations {
            prepare(setup).map_err(|err| format!("the module {name} did not start: {err}"))?;
        }
        Ok(())
    }

    #[must_use]
    pub fn contains<M: Module>(&self) -> bool {
        let mut names = self.preparations.iter();
        names.any(|(name, _)| name == type_name::<M>())
    }

    #[must_use]
    pub fn followed_by(mut self, others: Self) -> Self {
        self.installs.extend(others.installs);
        self.preparations.extend(others.preparations);
        self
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
