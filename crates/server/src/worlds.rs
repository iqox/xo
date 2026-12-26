use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use xo_config::{LandConfig, ServerConfig, WORLD_EXTENSION, WORLDS_FOLDER, WorldConfig, WorldName};
use xo_player::{
    FLAT_GENERATOR, Generators, Level, LevelSettings, MAX_OTHER_WORLDS, Modules, RecipeBook, Setup,
    vanilla_commands,
};
use xo_protocol::SpawnCatalog;
use xo_storage::{CACHE_BYTES, LevelData, Snapshot, Storage, StorageError, StoredLand};
use xo_world::{BlockUpgrades, Column, FlatGenerator, Generator, MAX_Y, MIN_Y, World};

use crate::storage::Loan;

const FIRST_LAYER_VERSION: i32 = 1 << 24 | 18 << 16;
const OTHER_WORLD_CACHE_BYTES: usize = 16 * 1024 * 1024;
const AIR_BLOCK: &str = "minecraft:air";
const FLAT_LAYERS: [&str; 4] = [
    "minecraft:bedrock",
    "minecraft:dirt",
    "minecraft:dirt",
    "minecraft:grass_block",
];
const NOON: i64 = 6_000;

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
    recipes: Arc<RecipeBook>,
    upgrades: Arc<BlockUpgrades>,
    generators: Generators,
    air: u32,
    modules: Modules,
    config: ServerConfig,
    max_chunk_radius: i32,
    max_players: usize,
}

impl WorldOpener {
    pub(crate) fn new(
        catalog: SpawnCatalog,
        setup: &mut Setup,
        modules: Modules,
        config: &ServerConfig,
    ) -> Result<Self, io::Error> {
        let recipes = RecipeBook::new(setup.take_recipes(), &catalog).map_err(io::Error::other)?;
        let upgrades =
            BlockUpgrades::decode(xo_vanilla::BLOCK_UPGRADES_NBT).map_err(io::Error::other)?;
        let generators = setup.take_generators().create(&catalog.blocks);
        Ok(Self {
            generators: generators.map_err(io::Error::other)?,
            air: block_named(&catalog, &upgrades, AIR_BLOCK)?,
            catalog,
            recipes: Arc::new(recipes),
            upgrades: Arc::new(upgrades),
            modules,
            config: config.clone(),
            max_chunk_radius: i32::from(config.max_chunk_radius),
            max_players: usize::from(config.max_players),
        })
    }

    pub(crate) fn catalog(&self) -> &SpawnCatalog {
        &self.catalog
    }

    pub(crate) fn open_main(&self) -> Result<OpenWorld, io::Error> {
        self.open_named(WorldName::main(), &self.config.world_file, CACHE_BYTES)
    }

    pub(crate) fn open_known(&self) -> Result<Vec<OpenWorld>, io::Error> {
        if self.config.worlds.len() > MAX_OTHER_WORLDS {
            let reason = format!("more than {MAX_OTHER_WORLDS} worlds are written in xo.toml");
            return Err(io::Error::other(reason));
        }
        let mut open = Vec::new();
        for world in &self.config.worlds {
            open.push(self.open_other(&world.name)?);
        }
        for name in worlds_in_folder()? {
            if self.configured(&name).is_some() {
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
        match (self.config.file_of(name).try_exists()?, is_new) {
            (true, true) => Err(io::Error::other("it already exists, use load")),
            (false, false) => Err(io::Error::other("it does not exist, use create")),
            _ => self.open_other(name),
        }
    }

    pub(crate) fn file_of(&self, name: &WorldName) -> PathBuf {
        self.config.file_of(name)
    }

    pub(crate) fn files(&self) -> Result<BTreeMap<WorldName, PathBuf>, io::Error> {
        let configured = self.config.worlds.iter().map(|world| world.name.clone());
        let names = configured.chain(worlds_in_folder()?);
        let files = names.map(|name| {
            let file = self.file_of(&name);
            (name, file)
        });
        Ok(files.collect())
    }

    fn open_other(&self, name: &WorldName) -> Result<OpenWorld, io::Error> {
        let path = self.config.file_of(name);
        self.open_named(name.clone(), &path, OTHER_WORLD_CACHE_BYTES)
    }

    fn configured(&self, name: &WorldName) -> Option<&WorldConfig> {
        self.config.worlds.iter().find(|world| world.name == *name)
    }

    fn open_named(
        &self,
        name: WorldName,
        path: &Path,
        cache_bytes: usize,
    ) -> Result<OpenWorld, io::Error> {
        self.open_file(name, path, cache_bytes)
            .map_err(|err| io::Error::other(format!("cannot open {}: {err}", path.display())))
    }

    fn open_file(
        &self,
        name: WorldName,
        path: &Path,
        cache_bytes: usize,
    ) -> Result<OpenWorld, io::Error> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let file = path.display();
        let blocks = Arc::clone(&self.catalog.blocks);
        let upgrades = BlockUpgrades::clone(&self.upgrades);
        let mut storage = Storage::open_with_cache(path, cache_bytes, self.air, blocks, upgrades)
            .map_err(io::Error::other)?;
        let level_data = storage.level().map_err(io::Error::other)?;
        let time = storage.time().map_err(io::Error::other)?;
        let spawn = storage.spawn().map_err(io::Error::other)?;
        let stored = storage.land().map_err(io::Error::other)?;
        let is_new = time.is_none() && level_data.is_none() && stored.is_none();
        let known = stored.unwrap_or_else(|| StoredLand {
            generator: FLAT_GENERATOR.to_owned(),
            seed: 0,
            version: 0,
        });
        let layers = level_data.as_ref().map(|level| level.layers.as_slice());
        let (land, generator) = self.land_of(&name, &known, layers)?;
        let load = |position| storage.load(position);
        let source = (land.seed, generator);
        let level = self.level_from(name, level_data, (time, spawn), source, load)?;
        if land != known {
            if !is_new {
                tracing::warn!(
                    world = %level.name(),
                    before = %described(&known),
                    now = %described(&land),
                    "the land changed: places that players changed stay as they are, and the new land around them does not fit"
                );
            }
            storage.keep_land(&land).map_err(io::Error::other)?;
        }
        tracing::info!(
            world = %level.name(),
            path = %file,
            land = %described(&land),
            "world opened"
        );
        let storage = WorldStorage::File(storage);
        Ok(OpenWorld { level, storage })
    }

    pub(crate) fn open_copy(
        &self,
        name: WorldName,
        Loan {
            snapshot,
            time,
            spawn,
            seed,
            generator,
        }: Loan,
    ) -> Result<OpenWorld, io::Error> {
        let level_data = snapshot.level().cloned();
        let load = |position| snapshot.load(position);
        let level = self.level_from(
            name,
            level_data,
            (Some(time), spawn),
            (seed, generator),
            load,
        )?;
        tracing::info!(world = %level.name(), "copy opened");
        let storage = WorldStorage::Copy(snapshot);
        Ok(OpenWorld { level, storage })
    }

    fn land_of(
        &self,
        name: &WorldName,
        known: &StoredLand,
        layers: Option<&[String]>,
    ) -> Result<(StoredLand, Arc<dyn Generator>), io::Error> {
        let LandConfig { generator, seed } = if name.is_main() {
            self.config.land.clone()
        } else {
            let configured = self.configured(name);
            configured.map_or_else(LandConfig::default, |world| world.land.clone())
        };
        let generator_name = generator.unwrap_or_else(|| known.generator.clone());
        let generator = if generator_name == FLAT_GENERATOR {
            self.flat(layers)?
        } else {
            let found = self.generators.find(&generator_name);
            found.map_err(io::Error::other)?
        };
        let land = StoredLand {
            generator: generator_name,
            seed: seed.map_or(known.seed, i64::cast_unsigned),
            version: generator.version(),
        };
        Ok((land, generator))
    }

    fn flat(&self, layers: Option<&[String]>) -> Result<Arc<dyn Generator>, io::Error> {
        let named = |name: &str| block_named(&self.catalog, &self.upgrades, name);
        let layers: Result<Vec<u32>, io::Error> = match layers {
            Some(layers) => layers.iter().map(|name| named(name)).collect(),
            None => FLAT_LAYERS.into_iter().map(named).collect(),
        };
        Ok(Arc::new(FlatGenerator::new(self.air, &layers?)))
    }

    fn level_from(
        &self,
        name: WorldName,
        level_data: Option<LevelData>,
        (time, spawn): (Option<i64>, Option<[i32; 3]>),
        (seed, generator): (u64, Arc<dyn Generator>),
        load: impl FnOnce([i32; 2]) -> Result<Option<Column>, StorageError>,
    ) -> Result<Level, io::Error> {
        let level_data = level_data.unwrap_or_else(|| LevelData {
            name: "xo".to_owned(),
            spawn: chosen_spawn(generator.as_ref(), seed),
            layers: Vec::new(),
            time: NOON,
            daylight_cycle: true,
        });
        let time = time.unwrap_or(level_data.time);
        let world = World::new(self.air, seed, generator);
        let spawn = spawn_position(load, &world, spawn.unwrap_or(level_data.spawn));
        let template = name.template().unwrap_or_else(|| name.clone());
        let configured = self.configured(&template);
        let settings = LevelSettings {
            game_mode: configured.map_or(self.config.game_mode, |world| world.game_mode),
            position: spawn,
            world_name: level_data.name,
            time,
            daylight_cycle: level_data.daylight_cycle,
            max_chunk_radius: self.max_chunk_radius,
            max_players: self.max_players,
        };
        let mut level = Level::new(world, self.catalog.clone(), settings)
            .named(name)
            .with_upgrades(Arc::clone(&self.upgrades));
        level.teach(Arc::clone(&self.recipes));
        level.set_commands(vanilla_commands().map_err(io::Error::other)?);
        let installed = self.modules.install_in(&mut level);
        installed.map_err(io::Error::other)?;
        Ok(level)
    }
}

fn described(land: &StoredLand) -> String {
    let StoredLand {
        generator,
        seed,
        version,
    } = land;
    let seed = seed.cast_signed();
    format!("{generator}, seed {seed}, version {version}")
}

fn chosen_spawn(generator: &dyn Generator, seed: u64) -> [i32; 3] {
    let chosen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| generator.spawn(seed)));
    chosen.unwrap_or_else(|_| {
        tracing::error!(
            seed,
            "generator panicked choosing the spawn, using the middle"
        );
        [0, MAX_Y + 1, 0]
    })
}

fn worlds_in_folder() -> Result<Vec<WorldName>, io::Error> {
    let entries = match std::fs::read_dir(WORLDS_FOLDER) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut names = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path
            .extension()
            .is_none_or(|extension| extension != WORLD_EXTENSION)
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

fn block_named(
    catalog: &SpawnCatalog,
    upgrades: &BlockUpgrades,
    name: &str,
) -> Result<u32, io::Error> {
    let block = catalog.blocks.default_state(name).or_else(|| {
        let states = BTreeMap::new();
        let renamed = upgrades.resolve(&catalog.blocks, name, &states, FIRST_LAYER_VERSION);
        renamed.ok().map(|renamed| renamed.block)
    });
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
        let column = load(position).unwrap_or_default().unwrap_or_else(|| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.generate(position)))
                .unwrap_or_else(|_| {
                    tracing::error!(?position, "generator panicked at spawn, using empty column");
                    Column::empty(world.air())
                })
        });
        column
            .highest_block(x, z)
            .map_or(MAX_Y, |highest| highest + 1)
    };
    [x as f32 + 0.5, y as f32, z as f32 + 0.5]
}
