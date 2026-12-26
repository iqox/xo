use std::collections::BTreeMap;
use std::sync::Arc;

use xo_command::{Call, Command};
use xo_player::{
    BlockBreak, BlockPlacement, Caller, ChatLine, Control, Decision, Module, Modules, PlayerId,
    PlayerProfile, PlayerView, Reply, Terrain,
};

use crate::plugin::Plugin;
use crate::running::RunningPlugin;

#[derive(Clone, Default)]
pub struct Plugins(Arc<[Plugin]>);

impl FromIterator<Plugin> for Plugins {
    fn from_iter<T: IntoIterator<Item = Plugin>>(plugins: T) -> Self {
        Self(plugins.into_iter().collect())
    }
}

impl Plugins {
    #[must_use]
    pub fn add_to(self, modules: Modules) -> Modules {
        modules.with(move || Shelf::new(&self))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Plugin> {
        self.0.iter()
    }
}

pub struct Shelf {
    plugins: Vec<RunningPlugin>,
    item_names: BTreeMap<i32, String>,
}

impl Shelf {
    fn new(plugins: &Plugins) -> Self {
        Self {
            plugins: plugins.iter().map(open).collect(),
            item_names: BTreeMap::new(),
        }
    }

    fn change(&mut self, level: &Control<'_, Self>) {
        let Some(plugins) = level.options::<Plugins>() else {
            return;
        };
        let mut old = std::mem::take(&mut self.plugins);
        for plugin in plugins.iter() {
            let is_same = |running: &RunningPlugin| {
                let code = running.code();
                code.name == plugin.0.name && code.fingerprint == plugin.0.fingerprint
            };
            let kept = old.iter().position(is_same);
            let running = kept.map_or_else(|| open(plugin), |index| old.swap_remove(index));
            self.plugins.push(running);
        }
    }
}

fn first_refusal(
    plugins: &mut [RunningPlugin],
    ask: impl FnMut(&mut RunningPlugin) -> Decision,
) -> Decision {
    let mut decisions = plugins.iter_mut().map(ask);
    let refusal = decisions.find(|decision| *decision != Decision::Allow);
    refusal.unwrap_or(Decision::Allow)
}

fn open(plugin: &Plugin) -> RunningPlugin {
    RunningPlugin::new(Arc::clone(&plugin.0))
}

impl Module for Shelf {
    type Player = ();

    fn commands(&self) -> Vec<Command> {
        let commands = self
            .plugins
            .iter()
            .flat_map(|plugin| &plugin.code().commands);
        commands.cloned().collect()
    }

    fn run(
        &mut self,
        level: &mut Control<'_, Self>,
        caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        let owns = |plugin: &&mut RunningPlugin| {
            let mut commands = plugin.code().commands.iter();
            commands.any(|command| command.name == call.command)
        };
        match self.plugins.iter_mut().find(owns) {
            Some(plugin) => plugin.run(level, caller, call),
            None => Err(Reply::failed("That command is not here any more")),
        }
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        self.item_names = level
            .items()
            .map(|(name, id)| (id, name.to_owned()))
            .collect();
        self.change(level);
        for plugin in &mut self.plugins {
            plugin.started(level);
        }
    }

    fn reloaded(&mut self, level: &mut Control<'_, Self>) {
        self.change(level);
    }

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        for plugin in &mut self.plugins {
            plugin.ticked(level);
        }
    }

    fn joined(&mut self, level: &mut Control<'_, Self>, player: PlayerId) {
        for plugin in &mut self.plugins {
            plugin.joined(level, player);
        }
    }

    fn left(&mut self, level: &mut Control<'_, Self>, player: PlayerId, profile: &PlayerProfile) {
        for plugin in &mut self.plugins {
            plugin.left(level, player, profile);
        }
    }

    fn may_say(&mut self, player: &mut PlayerView<'_, ()>, line: &mut ChatLine) -> Decision {
        let item_names = &self.item_names;
        first_refusal(&mut self.plugins, |plugin| {
            plugin.may_say(player, item_names, line)
        })
    }

    fn may_break(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        let item_names = &self.item_names;
        first_refusal(&mut self.plugins, |plugin| {
            plugin.may_break(player, terrain, item_names, broken)
        })
    }

    fn may_place(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        placed: &BlockPlacement,
    ) -> Decision {
        let item_names = &self.item_names;
        first_refusal(&mut self.plugins, |plugin| {
            plugin.may_place(player, terrain, item_names, placed)
        })
    }
}
