use std::collections::{BTreeMap, BTreeSet};

use xo_config::{ServerConfig, WorldName};

use crate::error::LaunchError;
use crate::installed::InstalledModule;

pub const PROGRAM_NAME: &str = "xo-with-modules";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Program {
    pub manifest: String,
    pub source: String,
}

impl Program {
    pub fn new(modules: &[InstalledModule], config: &ServerConfig) -> Result<Self, LaunchError> {
        let mut crates: BTreeMap<String, &InstalledModule> = BTreeMap::new();
        for module in modules {
            if let Some(first) = crates.insert(crate_name(&module.name), module) {
                return Err(LaunchError::RepeatedModule {
                    name: module.name.clone(),
                    first: first.folder.clone(),
                    second: module.folder.clone(),
                });
            }
        }
        let main_name = WorldName::main();
        let mut placed = BTreeSet::new();
        let mut in_main = Vec::new();
        let mut others = String::new();
        let main_world = (&main_name, &config.modules);
        let other_worlds = config
            .worlds
            .iter()
            .map(|world| (&world.name, &world.modules));
        for (world, names) in std::iter::once(main_world).chain(other_worlds) {
            let mut chosen = Vec::new();
            for name in names {
                let key = crate_name(name);
                if crates.get(&key).is_none_or(|module| module.name != *name) {
                    return Err(LaunchError::UnknownModule {
                        module: name.clone(),
                        world: world.to_string(),
                        installed: names_of(modules),
                    });
                }
                placed.insert(key.clone());
                chosen.push(key);
            }
            if world.is_main() {
                in_main = chosen;
            } else if !chosen.is_empty() {
                let chosen = installation(&chosen);
                others.push_str(&format!("\n        .with(\"{world}\", {chosen})"));
            }
        }
        in_main.extend(crates.keys().filter(|key| !placed.contains(*key)).cloned());
        let in_main = installation(&in_main);
        let dependencies: String = crates
            .iter()
            .map(|(key, InstalledModule { name, folder })| {
                format!("{key} = {{ package = \"{name}\", path = \"../../modules/{folder}\" }}\n")
            })
            .collect();
        Ok(Self {
            manifest: format!(
                r#"[package]
name = "{PROGRAM_NAME}"
version = "0.0.1"
edition = "2024"

[workspace]

[dependencies]
tokio = {{ version = "1", features = ["macros", "rt-multi-thread"] }}
xo-server = {{ path = "../../crates/server" }}
{dependencies}"#
            ),
            source: format!(
                r"#![forbid(unsafe_code)]

use std::process::ExitCode;

use xo_server::api::{{Modules, Worlds}};

#[tokio::main]
async fn main() -> ExitCode {{
    let worlds = Worlds::new({in_main}){others};
    xo_server::run(worlds).await
}}
"
            ),
        })
    }
}

fn crate_name(module: &str) -> String {
    format!("module_{}", module.replace('-', "_").to_lowercase())
}

fn installation(crates: &[String]) -> String {
    let modules = crates.iter().map(|key| format!(".with({key}::module)"));
    format!("Modules::default(){}", modules.collect::<String>())
}

fn names_of(modules: &[InstalledModule]) -> String {
    if modules.is_empty() {
        return "none".to_owned();
    }
    let names: Vec<&str> = modules.iter().map(|module| module.name.as_str()).collect();
    names.join(", ")
}
