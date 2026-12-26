use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use xo_command::{Argument, Call, Target};
use xo_contract::{BlockAt, Event, Happening, Order, Question, Reply as Told, Value, Verdict};
use xo_player::{
    BlockBreak, BlockPlacement, Caller, ChatLine, Control, Decision, PlayerId, PlayerProfile,
    PlayerView, Reply, Terrain,
};

use crate::plugin::{Loaded, PluginError};
use crate::sandbox::{Sandbox, Server};
use crate::shelf::Shelf;

pub const MAX_FAILURES: u32 = 3;
const MAX_LATER_ORDERS: usize = 1_024;
const MAX_TIMERS: usize = 1_024;
const JUDGED: [&str; 3] = ["chat", "break_block", "place_block"];
const TURNED_OFF: &str = "A plugin of this server stopped working";

pub(crate) struct RunningPlugin {
    code: Arc<Loaded>,
    sandbox: Option<Sandbox>,
    world: String,
    must_start: bool,
    failures: u32,
    later: Vec<Order>,
    timers: BTreeSet<(u64, u32)>,
    crowd: BTreeMap<PlayerId, Seen>,
}

struct Seen {
    name: String,
    position: [f32; 3],
    health: f32,
}

struct Acting<'a, 'b> {
    level: &'a mut Control<'b, Shelf>,
    timers: &'a mut BTreeSet<(u64, u32)>,
}

struct Judging<'a> {
    world: &'a str,
    terrain: Option<&'a Terrain<'a>>,
    crowd: &'a BTreeMap<PlayerId, Seen>,
    later: &'a mut Vec<Order>,
}

impl Server for Acting<'_, '_> {
    fn obey(&mut self, order: Order) {
        let level = &mut *self.level;
        match order {
            Order::Message(id, text) => level.tell(id, text),
            Order::Broadcast(text) => level.broadcast(text),
            Order::Heal(id, amount) => {
                if let Some(mut player) = level.player(id).filter(|_| amount.is_finite()) {
                    player.heal(amount);
                }
            }
            Order::Teleport(id, place) => {
                if let Some(mut player) = level.player(id) {
                    player.teleport(place);
                }
            }
            Order::Give(id, item, count) => {
                if let Some(stack) = level.item(&item, count)
                    && let Some(mut player) = level.player(id)
                {
                    player.give_or_drop(stack);
                }
            }
            Order::SetBlock(position, name) => {
                if let Some(block) = level.block(&name) {
                    let _ = level.set_block(position, block);
                }
            }
            Order::Wake { timer, ticks } => {
                if self.timers.len() < MAX_TIMERS {
                    let due = level.now() + u64::from(ticks.max(1));
                    self.timers.insert((due, timer));
                } else {
                    tracing::warn!("a plugin has more than {MAX_TIMERS} timers, one was left out");
                }
            }
        }
    }

    fn answer(&mut self, question: &Question) -> Told {
        let level = &*self.level;
        let told = match question {
            Question::Players => Some(Told::Players(level.players())),
            Question::Name(id) => level.name_of(*id).map(|name| Told::Text(name.to_owned())),
            Question::Position(id) => level.position(*id).map(Told::Position),
            Question::Health(id) => {
                let level: &xo_player::Level = level;
                level
                    .player(*id)
                    .map(|player| Told::Number(player.health()))
            }
            Question::Block(position) => {
                let name = level.terrain().name_at(*position);
                name.map(|name| Told::Text(name.to_owned()))
            }
            Question::World => Some(Told::Text(level.name().to_string())),
        };
        told.unwrap_or(Told::Nothing)
    }
}

impl Server for Judging<'_> {
    fn obey(&mut self, order: Order) {
        if self.later.len() < MAX_LATER_ORDERS {
            self.later.push(order);
        }
    }

    fn answer(&mut self, question: &Question) -> Told {
        let seen = |id: &PlayerId| self.crowd.get(id);
        let told = match question {
            Question::Players => Some(Told::Players(self.crowd.keys().copied().collect())),
            Question::Name(id) => seen(id).map(|seen| Told::Text(seen.name.clone())),
            Question::Position(id) => seen(id).map(|seen| Told::Position(seen.position)),
            Question::Health(id) => seen(id).map(|seen| Told::Number(seen.health)),
            Question::Block(position) => {
                let name = self.terrain.and_then(|terrain| terrain.name_at(*position));
                name.map(|name| Told::Text(name.to_owned()))
            }
            Question::World => Some(Told::Text(self.world.to_owned())),
        };
        told.unwrap_or(Told::Nothing)
    }
}

impl RunningPlugin {
    pub(crate) fn new(code: Arc<Loaded>) -> Self {
        let mut plugin = Self {
            code,
            sandbox: None,
            world: String::new(),
            must_start: true,
            failures: 0,
            later: Vec::new(),
            timers: BTreeSet::new(),
            crowd: BTreeMap::new(),
        };
        plugin.open();
        plugin
    }

    fn open(&mut self) {
        let Loaded {
            engine, code, name, ..
        } = self.code.as_ref();
        match Sandbox::open(engine, code, name) {
            Ok(sandbox) => self.sandbox = Some(sandbox),
            Err(error) => {
                self.failures = MAX_FAILURES;
                tracing::error!(plugin = name, %error, "the plugin did not start");
            }
        }
    }

    fn call(&mut self, export: &str, happening: &Happening, server: &mut dyn Server) -> Verdict {
        let Some(sandbox) = &mut self.sandbox else {
            return Verdict::Deny(TURNED_OFF.to_owned());
        };
        let entry = sandbox.entry(export);
        let failed = match entry.and_then(|entry| sandbox.call(entry, happening, server)) {
            Ok(verdict) => return verdict,
            Err(error) => error,
        };
        self.fail(&failed);
        Verdict::Deny(TURNED_OFF.to_owned())
    }

    fn fail(&mut self, error: &PluginError) {
        self.failures += 1;
        self.sandbox = None;
        self.timers.clear();
        self.must_start = true;
        let name = &self.code.name;
        if self.failures < MAX_FAILURES {
            tracing::error!(plugin = name, %error, "the plugin failed and starts again");
            self.open();
        } else {
            tracing::error!(plugin = name, %error, "the plugin failed too often and is off");
        }
    }

    fn act(
        &mut self,
        level: &mut Control<'_, Shelf>,
        export: &str,
        happening: &Happening,
    ) -> Verdict {
        let mut timers = std::mem::take(&mut self.timers);
        let mut acting = Acting {
            level,
            timers: &mut timers,
        };
        let failures = self.failures;
        let verdict = self.call(export, happening, &mut acting);
        if self.failures == failures {
            self.timers = timers;
        }
        verdict
    }

    fn start(&mut self, level: &mut Control<'_, Shelf>) {
        self.must_start = false;
        self.world = level.name().to_string();
        self.tell(level, "start", Event::Start);
    }

    fn tell(&mut self, level: &mut Control<'_, Shelf>, event: &'static str, what: Event) {
        if self.code.events.contains(event) {
            let export = format!("xo1:event:{event}");
            self.act(level, &export, &Happening::Event(what));
        }
    }

    fn judge(
        &mut self,
        player: &PlayerView<'_, ()>,
        terrain: Option<&Terrain<'_>>,
        event: &'static str,
        what: Event,
    ) -> Decision {
        if self.sandbox.is_none() || !self.code.events.contains(event) {
            return Decision::Allow;
        }
        let mut crowd = std::mem::take(&mut self.crowd);
        crowd.insert(
            player.id,
            Seen {
                name: player.profile.name.clone(),
                position: player.session.position(),
                health: player.session.health(),
            },
        );
        let mut later = std::mem::take(&mut self.later);
        let world = std::mem::take(&mut self.world);
        let mut judging = Judging {
            world: &world,
            terrain,
            crowd: &crowd,
            later: &mut later,
        };
        let export = format!("xo1:event:{event}");
        let verdict = self.call(&export, &Happening::Event(what), &mut judging);
        self.world = world;
        self.crowd = crowd;
        self.later = later;
        match verdict {
            Verdict::Deny(reason) => Decision::refuse(reason),
            _ => Decision::Allow,
        }
    }

    fn any_export(&self) -> Option<String> {
        let event = self.code.events.first();
        let command = self.code.commands.first();
        event
            .map(|event| format!("xo1:event:{event}"))
            .or_else(|| command.map(|command| command_export(command.name)))
    }
}

fn command_export(command: &str) -> String {
    format!("xo1:command:{}", command.replace('-', "_"))
}

fn block_at(terrain: &Terrain<'_>, position: [i32; 3], block: u32) -> BlockAt {
    let name = terrain.name_of(block).unwrap_or_default().to_owned();
    BlockAt { position, name }
}

fn target(level: &Control<'_, Shelf>, caller: Caller, target: &Target) -> Option<PlayerId> {
    match (target, caller) {
        (Target::Caller, Caller::Player(id)) => Some(id),
        (Target::Named(wanted), _) => level.players().into_iter().find(|id| {
            let name = level.name_of(*id);
            name.is_some_and(|name| name.eq_ignore_ascii_case(wanted))
        }),
        _ => None,
    }
}

impl RunningPlugin {
    pub(crate) fn code(&self) -> &Arc<Loaded> {
        &self.code
    }

    pub(crate) fn run(
        &mut self,
        level: &mut Control<'_, Shelf>,
        caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        let mut arguments = Vec::new();
        for argument in &call.arguments {
            arguments.push(match argument {
                Argument::Integer(number) => Value::Integer(*number),
                Argument::Decimal(number) => Value::Decimal(*number),
                Argument::Word(text) => Value::Text(text.clone()),
                Argument::Player(wanted) => match target(level, caller, wanted) {
                    Some(id) => Value::Player(id),
                    None => return Err(Reply::failed("That player is not in this world")),
                },
                _ => return Err(Reply::failed("That value does not fit")),
            });
        }
        let happening = Happening::Command {
            caller: match caller {
                Caller::Console => None,
                Caller::Player(id) => Some(id),
            },
            arguments,
        };
        let export = command_export(call.command);
        match self.act(level, &export, &happening) {
            Verdict::Say(text) => Ok(vec![Reply::done(text)]),
            Verdict::Fail(text) | Verdict::Deny(text) => Err(Reply::failed(text)),
            Verdict::Allow | Verdict::Blueprint(_) => Ok(Vec::new()),
        }
    }

    pub(crate) fn started(&mut self, level: &mut Control<'_, Shelf>) {
        self.start(level);
    }

    pub(crate) fn ticked(&mut self, level: &mut Control<'_, Shelf>) {
        if let Some(Err(error)) = self.sandbox.as_mut().map(Sandbox::rest) {
            self.fail(&error);
        }
        if self.must_start && self.sandbox.is_some() {
            self.start(level);
        }
        for order in std::mem::take(&mut self.later) {
            let timers = &mut self.timers;
            Acting { level, timers }.obey(order);
        }
        while let Some(&(due, timer)) = self.timers.first() {
            if due > level.now() {
                break;
            }
            self.timers.remove(&(due, timer));
            if let Some(export) = self.any_export() {
                self.act(level, &export, &Happening::Due(timer));
            }
        }
        self.crowd.clear();
        if !JUDGED.iter().any(|event| self.code.events.contains(event)) {
            return;
        }
        for id in level.players() {
            let shared: &xo_player::Level = level;
            if let (Some(name), Some(player)) = (shared.name_of(id), shared.player(id)) {
                let seen = Seen {
                    name: name.to_owned(),
                    position: player.position(),
                    health: player.health(),
                };
                self.crowd.insert(id, seen);
            }
        }
    }

    pub(crate) fn joined(&mut self, level: &mut Control<'_, Shelf>, player: PlayerId) {
        self.tell(level, "join", Event::Join { player });
    }

    pub(crate) fn left(
        &mut self,
        level: &mut Control<'_, Shelf>,
        player: PlayerId,
        profile: &PlayerProfile,
    ) {
        let name = profile.name.clone();
        self.tell(level, "leave", Event::Leave { player, name });
    }

    pub(crate) fn may_say(&mut self, player: &mut PlayerView<'_, ()>, line: &ChatLine) -> Decision {
        let message = line.message.clone();
        let event = Event::Chat {
            player: player.id,
            message,
        };
        self.judge(player, None, "chat", event)
    }

    pub(crate) fn may_break(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        broken: &BlockBreak,
    ) -> Decision {
        let event = Event::BreakBlock {
            player: player.id,
            block: block_at(terrain, broken.position, broken.block),
        };
        self.judge(player, Some(terrain), "break_block", event)
    }

    pub(crate) fn may_place(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        placed: &BlockPlacement,
    ) -> Decision {
        let event = Event::PlaceBlock {
            player: player.id,
            block: block_at(terrain, placed.position, placed.block),
        };
        self.judge(player, Some(terrain), "place_block", event)
    }
}
