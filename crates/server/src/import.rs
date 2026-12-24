use std::io;
use std::path::{Path, PathBuf};

use xo_config::{ServerConfig, WorldName};
use xo_world::BlockUpgrades;

const USAGE: &str = "usage: xo [import <world folder> [world name]]";

pub(crate) struct WorldToImport {
    folder: PathBuf,
    name: Option<WorldName>,
}

impl WorldToImport {
    pub(crate) fn from_arguments() -> Result<Option<Self>, io::Error> {
        let mut arguments = std::env::args_os().skip(1);
        let Some(command) = arguments.next() else {
            return Ok(None);
        };
        let usage = || io::Error::new(io::ErrorKind::InvalidInput, USAGE);
        let (Some("import"), Some(folder), name, None) = (
            command.to_str(),
            arguments.next(),
            arguments.next(),
            arguments.next(),
        ) else {
            return Err(usage());
        };
        let parse = |name: &str| WorldName::parse(name).map_err(io::Error::other);
        let name = name.map(|name| parse(name.to_str().unwrap_or_default()));
        Ok(Some(Self {
            folder: folder.into(),
            name: name.transpose()?.filter(|name| !name.is_main()),
        }))
    }

    pub(crate) fn import(&self, config: &ServerConfig) -> Result<(), io::Error> {
        let Some(name) = &self.name else {
            return import_world(&self.folder, &config.world_file);
        };
        let file = config.file_of(name);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        import_world(&self.folder, &file)
    }
}

fn import_world(world: &Path, destination: &Path) -> Result<(), io::Error> {
    let blocks =
        xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).map_err(io::Error::other)?;
    let upgrades =
        BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT).map_err(io::Error::other)?;
    tracing::info!(world = %world.display(), "importing, the original is only read");
    let report = xo_storage::import(world, destination, &blocks, &upgrades)
        .map_err(|err| io::Error::other(err.to_string()))?;
    tracing::info!(
        name = report.level.name,
        columns = report.columns,
        other_records = report.other_records,
        path = %destination.display(),
        "world imported"
    );
    if report.outdated > 0 {
        tracing::warn!(
            columns = report.outdated,
            "columns older than Minecraft 1.18 are kept but shown empty"
        );
    }
    for (block, columns) in &report.unknown_blocks {
        tracing::warn!(
            columns,
            block,
            "blocks this version does not know are kept but shown as unknown"
        );
    }
    for (reason, columns) in &report.unreadable {
        tracing::warn!(
            columns,
            reason,
            "unreadable columns are kept but shown empty"
        );
    }
    Ok(())
}
