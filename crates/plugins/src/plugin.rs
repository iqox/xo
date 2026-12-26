use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use thiserror::Error;
use wasmi::{Config, Engine, Module};
use xo_command::{Access, Command, Parameter, ParameterKind};
use xo_contract::{
    Blueprint, COMMAND, EVENT, EXPORT_PREFIX, Happening, Kind, Order, Question, Reply, Verdict,
};

use crate::sandbox::{Sandbox, Server};

pub const MAX_PLUGIN_BYTES: usize = 16 * 1_024 * 1_024;
const EVENTS: [&str; 12] = [
    "start",
    "join",
    "leave",
    "chat",
    "break_block",
    "place_block",
    "click_block",
    "drop_item",
    "hurt",
    "moved",
    "death",
    "respawn",
];

#[derive(Debug, Error)]
pub enum PluginError {
    #[error("it is larger than {MAX_PLUGIN_BYTES} bytes")]
    TooLarge,
    #[error("it has no events nor commands")]
    Empty,
    #[error("it needs another version of xo: `{0}` is not known here")]
    OtherVersion(String),
    #[error("it worked too much in one tick")]
    Stuck,
    #[error("it stopped: {0}")]
    Stopped(String),
    #[error("it sent a message that xo does not know")]
    UnknownMessage,
    #[error(transparent)]
    Sandbox(#[from] wasmi::Error),
}

#[derive(Clone)]
pub struct Plugin(pub(crate) Arc<Loaded>);

pub(crate) struct Loaded {
    pub(crate) name: String,
    pub(crate) fingerprint: u64,
    pub(crate) engine: Engine,
    pub(crate) code: Module,
    pub(crate) events: BTreeSet<&'static str>,
    pub(crate) commands: Vec<Command>,
}

struct Nobody;

impl Server for Nobody {
    fn obey(&mut self, _: Order) {}

    fn answer(&mut self, _: &Question) -> Reply {
        Reply::Nothing
    }
}

impl Plugin {
    pub fn load(name: &str, code: &[u8]) -> Result<Self, PluginError> {
        if code.len() > MAX_PLUGIN_BYTES {
            return Err(PluginError::TooLarge);
        }
        let mut hasher = DefaultHasher::new();
        code.hash(&mut hasher);
        let fingerprint = hasher.finish();
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let code = Module::new(&engine, code)?;
        let mut events = BTreeSet::new();
        let mut named = Vec::new();
        for export in code.exports() {
            let export = export.name();
            let Some(own) = export.strip_prefix(EXPORT_PREFIX) else {
                if export.starts_with("xo") {
                    return Err(PluginError::OtherVersion(export.to_owned()));
                }
                continue;
            };
            if let Some(command) = own.strip_prefix(COMMAND) {
                named.push((export.to_owned(), command.to_owned()));
                continue;
            }
            let event = own.strip_prefix(EVENT);
            let known = event.and_then(|event| EVENTS.into_iter().find(|known| *known == event));
            events.insert(known.ok_or_else(|| PluginError::OtherVersion(export.to_owned()))?);
        }
        if events.is_empty() && named.is_empty() {
            return Err(PluginError::Empty);
        }
        let mut sandbox = Sandbox::open(&engine, &code, name)?;
        let mut commands = Vec::new();
        for (export, command) in named {
            let entry = sandbox.entry(&export)?;
            match sandbox.call(entry, &Happening::Describe, &mut Nobody)? {
                Verdict::Blueprint(blueprint) => commands.push(build(&command, blueprint)),
                _ => return Err(PluginError::UnknownMessage),
            }
        }
        Ok(Self(Arc::new(Loaded {
            name: name.to_owned(),
            fingerprint,
            engine,
            code,
            events,
            commands,
        })))
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    #[must_use]
    pub fn commands(&self) -> &[Command] {
        &self.0.commands
    }
}

fn lasting(text: &str) -> &'static str {
    String::leak(text.to_owned())
}

fn build(name: &str, blueprint: Blueprint) -> Command {
    let kind = |kind| match kind {
        Kind::Integer { min, max } => ParameterKind::Integer(min..=max),
        Kind::Decimal => ParameterKind::Decimal,
        Kind::Player => ParameterKind::Player,
        Kind::Word => ParameterKind::Word,
    };
    let parameters = blueprint.parameters.into_iter().map(|parameter| Parameter {
        name: lasting(&parameter.name),
        kind: kind(parameter.kind),
        is_optional: parameter.is_optional,
    });
    Command {
        name: lasting(&name.replace('_', "-")),
        aliases: &[],
        description: lasting(&blueprint.description),
        access: if blueprint.for_operators {
            Access::Operator
        } else {
            Access::Player
        },
        overloads: vec![parameters.collect()],
    }
}
