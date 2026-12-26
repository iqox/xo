use std::collections::BTreeMap;
use std::sync::Arc;

use xo_command::{Call, Command};
use xo_contract::DataAnswer;
use xo_player::{
    BlockBreak, BlockPlacement, Caller, ChatLine, Click, Control, Damage, DataError, Death,
    Decision, Impact, ItemStack, Module, Modules, PlayerId, PlayerProfile, PlayerView, Reply,
    Setup, SetupError, Terrain, Zone,
};

use crate::check::NAMESPACE;
use crate::plugin::{Plugin, PluginError};
use crate::running::RunningPlugin;
use crate::setup;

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
        let setup = self.clone();
        modules
            .with(move || Shelf::new(&self))
            .with_setup("plugins", move |target| setup.prepare_in(target))
    }

    pub fn prepare_in(&self, setup: &mut Setup) -> Result<(), SetupError> {
        setup.try_with(|target| setup::prepare_in(&self.0, target))
    }

    pub fn check_reload(&self, next: &Self) -> Result<(), PluginError> {
        setup::check_reload(&self.0, &next.0)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Plugin> {
        self.0.iter()
    }
}

pub struct Shelf {
    plugins: Vec<RunningPlugin>,
    item_names: Arc<BTreeMap<i32, String>>,
}

impl Shelf {
    fn new(plugins: &Plugins) -> Self {
        Self {
            plugins: plugins.iter().map(open).collect(),
            item_names: Arc::default(),
        }
    }

    fn change(&mut self, level: &mut Control<'_, Self>) {
        self.replace(level);
        for plugin in &mut self.plugins {
            plugin.learn(level, &self.item_names);
        }
    }

    pub(crate) fn answer_menu(
        &mut self,
        level: &mut Control<'_, Self>,
        name: &str,
        start: u64,
        player: PlayerId,
        menu: u32,
        button: Option<u32>,
    ) {
        if let Some(plugin) = self
            .plugins
            .iter_mut()
            .find(|plugin| plugin.is_instance(name, start))
        {
            plugin.answer_menu(level, player, menu, button);
        }
    }

    pub(crate) fn answer_data(
        &mut self,
        level: &mut Control<'_, Self>,
        name: &str,
        start: u64,
        request: u32,
        answer: Result<DataAnswer, DataError>,
    ) {
        if let Some(plugin) = self
            .plugins
            .iter_mut()
            .find(|plugin| plugin.is_instance(name, start))
        {
            plugin.answer_data(level, request, answer);
        }
    }

    pub(crate) fn finish_fill(
        &mut self,
        level: &mut Control<'_, Self>,
        name: &str,
        start: u64,
        zone: Zone,
    ) {
        if let Some(plugin) = self
            .plugins
            .iter_mut()
            .find(|plugin| plugin.is_instance(name, start))
        {
            plugin.finish_fill(level, zone);
        }
    }

    fn replace(&mut self, level: &mut Control<'_, Self>) {
        let Some(plugins) = level.options::<Plugins>() else {
            return;
        };
        let mut old = std::mem::take(&mut self.plugins);
        for plugin in plugins.iter() {
            let is_same = |running: &RunningPlugin| {
                let code = running.code();
                code.compiled.name == plugin.0.compiled.name
                    && code.fingerprint == plugin.0.fingerprint
            };
            let kept = old.iter().position(is_same);
            let running = kept.map_or_else(|| open(plugin), |index| old.swap_remove(index));
            self.plugins.push(running);
        }
        for mut removed in old {
            removed.remove_bots(level);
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
            .flat_map(|plugin| &plugin.code().compiled.commands);
        commands.cloned().collect()
    }

    fn run(
        &mut self,
        level: &mut Control<'_, Self>,
        caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        let owns = |plugin: &&mut RunningPlugin| {
            let mut commands = plugin.code().compiled.commands.iter();
            commands.any(|command| command.name == call.command)
        };
        match self.plugins.iter_mut().find(owns) {
            Some(plugin) => plugin.run(level, caller, call),
            None => Err(Reply::failed("That command is not here any more")),
        }
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let names = level.items().map(|(name, id)| (id, name.to_owned()));
        self.item_names = Arc::new(names.collect());
        self.change(level);
        for plugin in &mut self.plugins {
            plugin.start_if_needed(level);
        }
    }

    fn reloaded(&mut self, level: &mut Control<'_, Self>) {
        self.change(level);
        for plugin in &mut self.plugins {
            plugin.start_if_needed(level);
        }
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

    fn moved(&mut self, level: &mut Control<'_, Self>, player: PlayerId, from: [f32; 3]) {
        for plugin in &mut self.plugins {
            plugin.moved(level, player, from);
        }
    }

    fn died(&mut self, level: &mut Control<'_, Self>, player: PlayerId, death: &Death) {
        for plugin in &mut self.plugins {
            plugin.died(level, player, death);
        }
    }

    fn respawned(&mut self, level: &mut Control<'_, Self>, player: PlayerId) {
        for plugin in &mut self.plugins {
            plugin.respawned(level, player);
        }
    }

    fn clicked(&mut self, level: &mut Control<'_, Self>, player: PlayerId, click: Click) {
        if click.is_answered {
            return;
        }
        for plugin in &mut self.plugins {
            plugin.used_item(level, player);
        }
    }

    fn clicked_player(&mut self, level: &mut Control<'_, Self>, player: PlayerId, other: PlayerId) {
        for plugin in &mut self.plugins {
            plugin.clicked_player(level, player, other);
        }
    }

    fn released(
        &mut self,
        level: &mut Control<'_, Self>,
        player: PlayerId,
        stack: &ItemStack,
        ticks: u8,
    ) {
        for plugin in &mut self.plugins {
            plugin.released(level, player, stack, ticks);
        }
    }

    fn consumed(&mut self, level: &mut Control<'_, Self>, player: PlayerId, stack: &ItemStack) {
        for plugin in &mut self.plugins {
            plugin.consumed(level, player, stack);
        }
    }

    fn swung(&mut self, level: &mut Control<'_, Self>, player: PlayerId) {
        for plugin in &mut self.plugins {
            plugin.swung(level, player);
        }
    }

    fn hurt(&mut self, level: &mut Control<'_, Self>, player: PlayerId, damage: &Damage) {
        for plugin in &mut self.plugins {
            plugin.was_hurt(level, player, damage);
        }
    }

    fn projectile_hit(&mut self, level: &mut Control<'_, Self>, impact: &Impact) {
        for plugin in &mut self.plugins {
            plugin.projectile_hit(level, impact);
        }
    }

    fn may_say(&mut self, player: &mut PlayerView<'_, ()>, line: &mut ChatLine) -> Decision {
        first_refusal(&mut self.plugins, |plugin| plugin.may_say(player, line))
    }

    fn may_break(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        first_refusal(&mut self.plugins, |plugin| {
            plugin.may_break(player, terrain, broken)
        })
    }

    fn may_place(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        placed: &BlockPlacement,
    ) -> Decision {
        first_refusal(&mut self.plugins, |plugin| {
            plugin.may_place(player, terrain, placed)
        })
    }

    fn may_click(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        position: [i32; 3],
    ) -> Decision {
        first_refusal(&mut self.plugins, |plugin| {
            plugin.may_click(player, terrain, position)
        })
    }

    fn may_drop(&mut self, player: &mut PlayerView<'_, ()>, stack: &ItemStack) -> Decision {
        let item = self
            .item_names
            .get(&stack.network_id)
            .map_or("", |name| name.strip_prefix(NAMESPACE).unwrap_or(name));
        first_refusal(&mut self.plugins, |plugin| plugin.may_drop(player, item))
    }

    fn may_hurt(
        &mut self,
        victim: &mut PlayerView<'_, ()>,
        attacker: Option<&mut PlayerView<'_, ()>>,
        damage: &mut Damage,
    ) -> Decision {
        let attacker = attacker.as_deref();
        first_refusal(&mut self.plugins, |plugin| {
            plugin.may_hurt(victim, attacker, damage)
        })
    }

    fn may_die(&mut self, player: &mut PlayerView<'_, ()>, death: &mut Death) -> Decision {
        first_refusal(&mut self.plugins, |plugin| plugin.may_die(player, death))
    }
}
