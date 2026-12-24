use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use xo_config::{ServerConfig, WorldConfig, WorldName};
use xo_player::{Level, LevelSettings, MAX_OTHER_WORLDS, Modules, vanilla_commands};
use xo_protocol::{GameMode, SpawnCatalog};
use xo_storage::{CACHE_BYTES, LevelData, Snapshot, Storage, StorageError};
use xo_world::{BlockUpgrades, Column, MAX_Y, MIN_Y, World};

use crate::storage::Loan;

const FOLDER: &str = "worlds";
const EXTENSION: &str = "redb";
const OTHER_WORLD_CACHE_BYTES: usize = 16 * 1024 * 1024;
const AIR_BLOCK: &str = "minecraft:air";
const FLAT_LAYERS: [&str; 4] = [
    "minecraft:bedrock",
    "minecraft:dirt",
    "minecraft:dirt",
    "minecraft:grass_block",
];
const NOON: i64 = 6_000;

#[derive(Debug, Default)]
pub struct Worlds {
    main: Modules,
    others: BTreeMap<String, Modules>,
}

impl Worlds {
    #[must_use]
    pub fn new(main: Modules) -> Self {
        Self {
            main,
            others: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn with(mut self, name: impl Into<String>, modules: Modules) -> Self {
        self.others.insert(name.into(), modules);
        self
    }
}

impl From<Modules> for Worlds {
    fn from(main: Modules) -> Self {
        Self::new(main)
    }
}

pub(crate) struct OpenWorld {
    pub(crate) level: Level,
    pub(crate) storage: WorldStorage,
}

pub(crate) enum WorldStorage {
    File(Storage),
    Copy(Arc<Snapshot>),
}

pub(crate) struct WorldOpener {
    catalog: SpawnCatalog,
    upgrades: BlockUpgrades,
    air: u32,
    worlds: Worlds,
    configured: BTreeMap<WorldName, WorldConfig>,
    main_file: PathBuf,
    game_mode: GameMode,
    max_chunk_radius: i32,
    max_players: usize,
}

impl WorldOpener {
    pub(crate) fn new(
        catalog: SpawnCatalog,
        worlds: Worlds,
        config: &ServerConfig,
    ) -> Result<Self, io::Error> {
        for name in worlds.others.keys() {
            let name = WorldName::parse(name).map_err(io::Error::other)?;
            if name.is_main() {
                let reason = "the modules of the main world are the ones given to `Worlds::new`";
                return Err(io::Error::other(reason));
            }
        }
        let configured = config.worlds.iter();
        let configured = configured.map(|world| (world.name.clone(), world.clone()));
        let upgrades =
            BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT).map_err(io::Error::other)?;
        Ok(Self {
            air: block_named(&catalog, AIR_BLOCK)?,
            catalog,
            upgrades,
            worlds,
            configured: configured.collect(),
            main_file: config.world_file.clone(),
            game_mode: config.game_mode,
            max_chunk_radius: i32::from(config.max_chunk_radius),
            max_players: usize::from(config.max_players),
        })
    }

    pub(crate) fn catalog(&self) -> &SpawnCatalog {
        &self.catalog
    }

    pub(crate) fn open_main(&self) -> Result<OpenWorld, io::Error> {
        self.open_file(WorldName::main(), &self.main_file, CACHE_BYTES)
    }

    pub(crate) fn open_known(&self) -> Result<Vec<OpenWorld>, io::Error> {
        if self.configured.len() > MAX_OTHER_WORLDS {
            let reason = format!("more than {MAX_OTHER_WORLDS} worlds are written in xo.toml");
            return Err(io::Error::other(reason));
        }
        let mut open = Vec::new();
        for name in self.configured.keys() {
            open.push(self.open_other(name)?);
        }
        for name in worlds_in_folder()? {
            if self.configured.contains_key(&name) {
                continue;
            }
            if open.len() >= MAX_OTHER_WORLDS {
                tracing::error!(%name, "too many worlds are open, skipping this one");
                continue;
            }
            match self.open_other(&name) {
                Ok(world) => open.push(world),
                Err(err) => tracing::error!(%name, %err, "world not opened"),
            }
        }
        Ok(open)
    }

    pub(crate) fn open(&self, name: &WorldName, is_new: bool) -> Result<OpenWorld, io::Error> {
        match (self.path_of(name).try_exists()?, is_new) {
            (true, true) => Err(io::Error::other("it already exists, use load")),
            (false, false) => Err(io::Error::other("it does not exist, use create")),
            _ => self.open_other(name),
        }
    }

    fn open_other(&self, name: &WorldName) -> Result<OpenWorld, io::Error> {
        let path = self.path_of(name);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        self.open_file(name.clone(), &path, OTHER_WORLD_CACHE_BYTES)
    }

    fn path_of(&self, name: &WorldName) -> PathBuf {
        let configured = self.configured.get(name);
        let file = configured.and_then(|world| world.file.clone());
        file.unwrap_or_else(|| file_of(name))
    }

    fn open_file(
        &self,
        name: WorldName,
        path: &Path,
        cache_bytes: usize,
    ) -> Result<OpenWorld, io::Error> {
        let file = path.display();
        let blocks = Arc::clone(&self.catalog.blocks);
        let upgrades = self.upgrades.clone();
        let mut storage = Storage::open_with_cache(path, cache_bytes, self.air, blocks, upgrades)
            .map_err(|err| io::Error::other(format!("cannot open {file}: {err}")))?;
        let level_data = storage.level().map_err(io::Error::other)?;
        let time = storage.time().map_err(io::Error::other)?;
        let load = |position| storage.load(position);
        let level = self.level_from(name, level_data, time, load)?;
        tracing::info!(world = %level.name(), path = %file, "world opened");
        let storage = WorldStorage::File(storage);
        Ok(OpenWorld { level, storage })
    }

    pub(crate) fn open_copy(
        &self,
        name: WorldName,
        Loan { snapshot, time }: Loan,
    ) -> Result<OpenWorld, io::Error> {
        let level_data = snapshot.level().cloned();
        let load = |position| snapshot.load(position);
        let level = self.level_from(name, level_data, Some(time), load)?;
        tracing::info!(world = %level.name(), "copy opened");
        let storage = WorldStorage::Copy(snapshot);
        Ok(OpenWorld { level, storage })
    }

    fn level_from(
        &self,
        name: WorldName,
        level_data: Option<LevelData>,
        time: Option<i64>,
        load: impl FnOnce([i32; 2]) -> Result<Option<Column>, StorageError>,
    ) -> Result<Level, io::Error> {
        let level_data = level_data.unwrap_or_else(|| LevelData {
            name: "xo".to_owned(),
            spawn: [0, MIN_Y + FLAT_LAYERS.len() as i32, 0],
            layers: FLAT_LAYERS.map(str::to_owned).to_vec(),
            time: NOON,
            daylight_cycle: true,
        });
        let time = time.unwrap_or(level_data.time);
        let layers = level_data
            .layers
            .iter()
            .map(|name| block_named(&self.catalog, name))
            .collect::<Result<Vec<u32>, io::Error>>()?;
        let world = World::flat(self.air, &layers);
        let spawn = spawn_position(load, &world, level_data.spawn);
        let template = name.template().unwrap_or_else(|| name.clone());
        let configured = self.configured.get(&template);
        let settings = LevelSettings {
            game_mode: configured.map_or(self.game_mode, |world| world.game_mode),
            position: spawn,
            world_name: level_data.name,
            time,
            daylight_cycle: level_data.daylight_cycle,
            max_chunk_radius: self.max_chunk_radius,
            max_players: self.max_players,
        };
        let modules = if template.is_main() {
            Some(&self.worlds.main)
        } else {
            self.worlds.others.get(template.as_str())
        };
        let mut level = Level::new(world, self.catalog.clone(), settings).named(name);
        level.set_commands(vanilla_commands().map_err(io::Error::other)?);
        if let Some(modules) = modules {
            modules.install_in(&mut level).map_err(io::Error::other)?;
        }
        Ok(level)
    }
}

pub(crate) fn file_of(name: &WorldName) -> PathBuf {
    Path::new(FOLDER).join(format!("{name}.{EXTENSION}"))
}

fn worlds_in_folder() -> Result<Vec<WorldName>, io::Error> {
    let entries = match std::fs::read_dir(FOLDER) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut names = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path
            .extension()
            .is_none_or(|extension| extension != EXTENSION)
        {
            continue;
        }
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        match WorldName::parse(stem.unwrap_or_default()) {
            Ok(name) if !name.is_main() => names.push(name),
            _ => tracing::warn!(path = %path.display(), "skipping a file without a world name"),
        }
    }
    names.sort_unstable();
    Ok(names)
}

fn block_named(catalog: &SpawnCatalog, name: &str) -> Result<u32, io::Error> {
    let block = catalog.blocks.default_state(name);
    block.ok_or_else(|| io::Error::other(format!("unknown block {name}")))
}

#[allow(clippy::cast_precision_loss)]
fn spawn_position(
    load: impl FnOnce([i32; 2]) -> Result<Option<Column>, StorageError>,
    world: &World,
    [x, y, z]: [i32; 3],
) -> [f32; 3] {
    let y = if (MIN_Y..=MAX_Y).contains(&y) {
        y
    } else {
        let position = [x >> 4, z >> 4];
        let column = load(position)
            .unwrap_or_default()
            .unwrap_or_else(|| world.generate(position));
        column
            .highest_block(x, z)
            .map_or(MAX_Y, |highest| highest + 1)
    };
    [x as f32 + 0.5, y as f32, z as f32 + 0.5]
}
