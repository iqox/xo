use std::fmt;

use xo_command::CommandSetError;

use crate::level::Level;
use crate::module::Module;

type Install = Box<dyn Fn(&mut Level) -> Result<(), CommandSetError> + Send + Sync>;

#[derive(Default)]
pub struct Modules {
    installs: Vec<Install>,
}

impl Modules {
    #[must_use]
    pub fn with<M: Module>(mut self, create: impl Fn() -> M + Send + Sync + 'static) -> Self {
        self.installs
            .push(Box::new(move |level| level.install(create())));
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
