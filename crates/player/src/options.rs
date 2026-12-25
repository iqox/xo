use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use toml::Table;

use crate::setup::SetupError;

pub const MAX_OPTIONS_NAME_BYTES: usize = 64;

type Shared = Arc<dyn Any + Send + Sync>;

struct Plan {
    kind: TypeId,
    name: &'static str,
    defaults: &'static str,
    read: fn(&str, &str) -> Result<Shared, SetupError>,
}

#[derive(Default)]
pub struct OptionPlans(Vec<Plan>);

impl OptionPlans {
    pub(crate) fn add<T: DeserializeOwned + Send + Sync + 'static>(
        &mut self,
        name: &'static str,
        defaults: &'static str,
    ) -> Result<(), SetupError> {
        let is_plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        let is_allowed = (1..=MAX_OPTIONS_NAME_BYTES).contains(&name.len())
            && name
                .bytes()
                .all(|byte| is_plain(byte) || matches!(byte, b'-' | b'_'));
        if !is_allowed {
            return Err(format!("`{name}` cannot be the name of a file of options").into());
        }
        let kind = TypeId::of::<T>();
        if self.0.iter().any(|plan| plan.name == name) {
            return Err(format!("another module already has the options `{name}`").into());
        }
        if self.0.iter().any(|plan| plan.kind == kind) {
            return Err(format!("the type of the options `{name}` is already in use").into());
        }
        read::<T>(defaults, defaults).map_err(|err| format!("the options `{name}`: {err}"))?;
        self.0.push(Plan {
            kind,
            name,
            defaults,
            read: read::<T>,
        });
        Ok(())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn read<E: fmt::Display>(
        &self,
        mut written: impl FnMut(&str, &str) -> Result<String, E>,
    ) -> Result<ModuleOptions, SetupError> {
        let mut options = BTreeMap::new();
        for plan in &self.0 {
            let failed = |err: String| format!("the options `{}`: {err}", plan.name);
            let written =
                written(plan.name, plan.defaults).map_err(|err| failed(err.to_string()))?;
            let read = (plan.read)(plan.defaults, &written);
            options.insert(plan.kind, read.map_err(|err| failed(err.to_string()))?);
        }
        Ok(ModuleOptions(Arc::new(options)))
    }
}

#[derive(Clone, Default)]
pub struct ModuleOptions(Arc<BTreeMap<TypeId, Shared>>);

impl ModuleOptions {
    pub(crate) fn get<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        let shared = self.0.get(&TypeId::of::<T>())?;
        Arc::clone(shared).downcast().ok()
    }
}

impl fmt::Debug for ModuleOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ModuleOptions")
            .field("count", &self.0.len())
            .finish()
    }
}

fn read<T: DeserializeOwned + Send + Sync + 'static>(
    defaults: &str,
    written: &str,
) -> Result<Shared, SetupError> {
    let mut options: Table = toml::from_str(written)?;
    for (name, value) in toml::from_str::<Table>(defaults)? {
        options.entry(name).or_insert(value);
    }
    Ok(Arc::new(options.try_into::<T>()?))
}
