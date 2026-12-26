use std::collections::BTreeMap;

use crate::error::LaunchError;
use crate::installed::InstalledModule;

pub const PROGRAM_NAME: &str = "xo-with-modules";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Program {
    pub manifest: String,
    pub source: String,
}

impl Program {
    pub fn new(modules: &[InstalledModule]) -> Result<Self, LaunchError> {
        let mut known: BTreeMap<String, &InstalledModule> = BTreeMap::new();
        let mut dependencies = String::new();
        let mut installs = String::new();
        for module in modules {
            let InstalledModule { name, folder } = module;
            let key = crate_name(name);
            dependencies.push_str(&format!(
                "{key} = {{ package = \"{name}\", path = \"../../modules/{folder}\" }}\n"
            ));
            installs.push_str(&format!("\n        .with({key}::module)"));
            if let Some(first) = known.insert(key, module) {
                return Err(LaunchError::RepeatedModule {
                    name: name.clone(),
                    first: first.folder.clone(),
                    second: folder.clone(),
                });
            }
        }
        Ok(Self {
            manifest: format!(
                r#"[package]
name = "{PROGRAM_NAME}"
version = "0.0.1"
edition = "2024"

[workspace]

[dependencies]
tokio = {{ version = "1", features = ["macros", "process", "rt-multi-thread"] }}
xo-server = {{ path = "../../crates/server" }}
{dependencies}"#
            ),
            source: format!(
                r"#![forbid(unsafe_code)]

use std::process::ExitCode;

use xo_server::api::Modules;

#[tokio::main]
async fn main() -> ExitCode {{
    let modules = Modules::default(){installs};
    xo_server::run(modules).await
}}
"
            ),
        })
    }
}

fn crate_name(module: &str) -> String {
    format!("module_{}", module.replace('-', "_").to_lowercase())
}
