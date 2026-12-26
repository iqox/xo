use std::collections::BTreeMap;
use std::sync::Arc;

use xo_command::{Argument, Call, Target};
use xo_contract::{
    BlockAt, Event, Happening, ItemData, Mode, Order, Question, Reply as Told, Value, Verdict,
};
use xo_player::{
    BlockBreak, BlockPlacement, Caller, ChatLine, Control, Decision, MAX_FILLED_BLOCKS, PlayerId,
    PlayerProfile, PlayerView, Reply, Terrain,
};

use crate::act;
use crate::check::{Ledger, contract_mode, is_valid_block_pos, item_data};
use crate::plugin::{Loaded, PluginError};
use crate::sandbox::{Sandbox, Server};
use crate::shelf::Shelf;

pub const MAX_FAILURES: u32 = 3;
const MAX_LATER_ORDERS: usize = 1_024;
const JUDGED: [&str; 3] = ["chat", "break_block", "place_block"];
const TURNED_OFF: &str = "A plugin of this server stopped working";

pub(crate) struct RunningPlugin {
    code: Arc<Loaded>,
    sandbox: Option<Sandbox>,
    world: String,
    must_start: bool,
    failures: u32,
    later: Vec<Order>,
    ledger: Ledger,
    crowd: BTreeMap<PlayerId, Seen>,
}

struct Seen {
    name: String,
    position: [f32; 3],
    health: f32,
    game_mode: Mode,
    held: Option<ItemData>,
}

struct Acting<'a, 'b> {
    level: &'a mut Control<'b, Shelf>,
    ledger: &'a mut Ledger,
    plugin: &'a str,
}

struct Judging<'a> {
    world: &'a str,
    terrain: Option<&'a Terrain<'a>>,
    crowd: &'a BTreeMap<PlayerId, Seen>,
    later: &'a mut Vec<Order>,
}

impl Server for Acting<'_, '_> {
    fn obey(&mut self, order: Order) {
        act::obey(self.level, self.ledger, self.plugin, order);
    }

    fn answer(&mut self, question: &Question) -> Told {
        act::answer(self.level, question)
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
                let name = is_valid_block_pos(*position)
                    .then(|| self.terrain.and_then(|terrain| terrain.name_at(*position)))
                    .flatten();
                name.map(|name| Told::Text(name.to_owned()))
            }
            Question::World => Some(Told::Text(self.world.to_owned())),
            Question::GameMode(id) => seen(id).map(|seen| Told::GameMode(seen.game_mode)),
            Question::HeldItem(id) => seen(id).and_then(|seen| seen.held.clone()).map(Told::Item),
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
            ledger: Ledger::new(),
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
        self.ledger.timers.clear();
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
        let mut ledger = std::mem::replace(&mut self.ledger, Ledger::new());
        let code = Arc::clone(&self.code);
        let mut acting = Acting {
            level,
            ledger: &mut ledger,
            plugin: &code.name,
        };
        let failures = self.failures;
        let verdict = self.call(export, happening, &mut acting);
        if self.failures != failures {
            ledger.timers.clear();
        }
        self.ledger = ledger;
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
        item_names: &BTreeMap<i32, String>,
        event: &'static str,
        what: Event,
    ) -> Decision {
        if self.sandbox.is_none() || !self.code.events.contains(event) {
            return Decision::Allow;
        }
        let held = player.session.inventory().held().and_then(|stack| {
            let name = item_names.get(&stack.network_id).map(String::as_str);
            item_data(stack, name)
        });
        let mut crowd = std::mem::take(&mut self.crowd);
        crowd.insert(
            player.id,
            Seen {
                name: player.profile.name.clone(),
                position: player.session.position(),
                health: player.session.health(),
                game_mode: contract_mode(player.session.game_mode()),
                held,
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
        self.ledger.blocks_left = MAX_FILLED_BLOCKS;
        if let Some(Err(error)) = self.sandbox.as_mut().map(Sandbox::rest) {
            self.fail(&error);
        }
        if self.must_start && self.sandbox.is_some() {
            self.start(level);
        }
        for order in std::mem::take(&mut self.later) {
            act::obey(level, &mut self.ledger, &self.code.name, order);
        }
        while let Some(&(due, timer)) = self.ledger.timers.first() {
            if due > level.now() {
                break;
            }
            self.ledger.timers.remove(&(due, timer));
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
                let held = player
                    .inventory()
                    .held()
                    .and_then(|stack| item_data(stack, shared.item_name(stack)));
                let seen = Seen {
                    name: name.to_owned(),
                    position: player.position(),
                    health: player.health(),
                    game_mode: contract_mode(player.game_mode()),
                    held,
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

    pub(crate) fn may_say(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        item_names: &BTreeMap<i32, String>,
        line: &ChatLine,
    ) -> Decision {
        let message = line.message.clone();
        let event = Event::Chat {
            player: player.id,
            message,
        };
        self.judge(player, None, item_names, "chat", event)
    }

    pub(crate) fn may_break(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        item_names: &BTreeMap<i32, String>,
        broken: &BlockBreak,
    ) -> Decision {
        let event = Event::BreakBlock {
            player: player.id,
            block: block_at(terrain, broken.position, broken.block),
        };
        self.judge(player, Some(terrain), item_names, "break_block", event)
    }

    pub(crate) fn may_place(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        item_names: &BTreeMap<i32, String>,
        placed: &BlockPlacement,
    ) -> Decision {
        let event = Event::PlaceBlock {
            player: player.id,
            block: block_at(terrain, placed.position, placed.block),
        };
        self.judge(player, Some(terrain), item_names, "place_block", event)
    }
}
