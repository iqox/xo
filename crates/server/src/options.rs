use std::io;
use std::path::Path;

use xo_player::{ModuleOptions, OptionPlans};

use crate::{MAX_CONFIG_BYTES, read_settings, write_defaults};

pub(crate) const OPTIONS_FOLDER: &str = "config";

pub(crate) fn read_options(plans: &OptionPlans) -> Result<ModuleOptions, io::Error> {
    if plans.is_empty() {
        return Ok(ModuleOptions::default());
    }
    let folder = Path::new(OPTIONS_FOLDER);
    std::fs::create_dir_all(folder)?;
    let options = plans.read(|name, defaults| {
        let path = folder.join(format!("{name}.toml"));
        write_defaults(&path, defaults)?;
        read_settings(&path, MAX_CONFIG_BYTES)
    });
    options.map_err(io::Error::other)
}
