use std::any::type_name;
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};

use xo_command::{Call, Command};
use xo_protocol::{BlockPalette, GameMode, GamePacket, ItemStack, StackRequest};
use xo_world::World;

use crate::attempt::{Attempt, BlockBreak, BlockPlacement, ChatLine};
use crate::chest_menu::ChestHandler;
use crate::combat::{Damage, Death};
use crate::data::DataAnswer;
use crate::display::Touch;
use crate::fact::{Click, Fact, News};
use crate::form::FormHandler;
use crate::level::{Caller, Control, Level, LevelEvent, PlayerId, PlayerProfile};
use crate::note::Note;
use crate::projectile::Impact;
use crate::reply::Reply;
use crate::schedule::Awaited;
use crate::session::PlaySession;
use crate::setup::{Setup, SetupError};
use crate::station::{Craft, Crafted, Craftwork, Station};
use crate::terrain::Terrain;
use crate::timer::{Timers, Work};
use crate::zone::Zone;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decision {
    Allow,
    Refuse(String),
}

impl Decision {
    #[must_use]
    pub fn refuse(reason: impl Into<String>) -> Self {
        Self::Refuse(reason.into())
    }

    #[must_use]
    pub fn allow_if(is_allowed: bool, reason: impl Into<String>) -> Self {
        if is_allowed {
            Self::Allow
        } else {
            Self::Refuse(reason.into())
        }
    }
}

pub struct PlayerView<'a, P> {
    pub id: PlayerId,
    pub profile: &'a PlayerProfile,
    pub session: &'a PlaySession,
    pub is_operator: bool,
    pub tick: u64,
    pub data: &'a mut P,
}

pub trait Module: Send + Sized + 'static {
    type Player: Default + Send + 'static;

    fn prepare(_setup: &mut Setup) -> Result<(), SetupError> {
        Ok(())
    }

    fn may_join(&mut self, _profile: &PlayerProfile) -> Decision {
        Decision::Allow
    }

    fn may_say(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _line: &mut ChatLine,
    ) -> Decision {
        Decision::Allow
    }

    fn may_run(&mut self, _player: &mut PlayerView<'_, Self::Player>, _line: &str) -> Decision {
        Decision::Allow
    }

    fn may_break(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _terrain: &Terrain<'_>,
        _broken: &mut BlockBreak,
    ) -> Decision {
        Decision::Allow
    }

    fn may_place(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _terrain: &Terrain<'_>,
        _placed: &BlockPlacement,
    ) -> Decision {
        Decision::Allow
    }

    fn may_click(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _terrain: &Terrain<'_>,
        _position: [i32; 3],
    ) -> Decision {
        Decision::Allow
    }

    fn may_use(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _terrain: &Terrain<'_>,
        _position: [i32; 3],
    ) -> Decision {
        Decision::Allow
    }

    fn may_drop(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _stack: &ItemStack,
    ) -> Decision {
        Decision::Allow
    }

    fn may_consume(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _stack: &ItemStack,
    ) -> Decision {
        Decision::Allow
    }

    fn may_pick_up(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _stack: &ItemStack,
    ) -> Decision {
        Decision::Allow
    }

    fn may_move_items(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _request: &StackRequest,
    ) -> Decision {
        Decision::Allow
    }

    fn may_craft(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _station: Station,
        _craft: &Craft,
        _inputs: &[ItemStack],
    ) -> Option<Crafted> {
        None
    }

    fn may_hurt(
        &mut self,
        _victim: &mut PlayerView<'_, Self::Player>,
        _attacker: Option<&mut PlayerView<'_, Self::Player>>,
        _damage: &mut Damage,
    ) -> Decision {
        Decision::Allow
    }

    fn may_die(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _death: &mut Death,
    ) -> Decision {
        Decision::Allow
    }

    fn may_receive(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _packet: &GamePacket,
    ) -> Decision {
        Decision::Allow
    }

    fn may_send(&mut self, _id: PlayerId, _packet: &mut GamePacket) -> bool {
        true
    }

    fn commands(&self) -> Vec<Command> {
        Vec::new()
    }

    fn run(
        &mut self,
        _level: &mut Control<'_, Self>,
        _caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        Err(Reply::failed(format!("/{} does nothing", call.command)))
    }

    fn started(&mut self, _level: &mut Control<'_, Self>) {}

    fn reloaded(&mut self, _level: &mut Control<'_, Self>) {}

    fn ticked(&mut self, _level: &mut Control<'_, Self>) {}

    fn stopping(&mut self, _level: &mut Control<'_, Self>) {}

    fn joined(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId) {}

    fn left(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _profile: &PlayerProfile) {}

    fn said(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _line: &ChatLine) {}

    fn moved(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _from: [f32; 3]) {}

    fn jumped(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId) {}

    fn landed(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _blocks: f32) {}

    fn sneaked(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _is_sneaking: bool) {}

    fn sprinted(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _is_sprinting: bool) {}

    fn flew(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _is_flying: bool) {}

    fn held(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _hotbar_slot: u8) {}

    fn changed_mode(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _mode: GameMode) {}

    fn clicked(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _click: Click) {}

    fn clicked_player(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _other: PlayerId) {}

    fn touched(
        &mut self,
        _level: &mut Control<'_, Self>,
        _id: PlayerId,
        _display: u64,
        _touch: Touch,
    ) {
    }

    fn swung(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId) {}

    fn emoted(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _emote: &str) {}

    fn broke(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _broken: &BlockBreak) {}

    fn placed(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _placed: &BlockPlacement) {}

    fn dropped(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _stack: &ItemStack) {}

    fn consumed(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _stack: &ItemStack) {}

    fn released(
        &mut self,
        _level: &mut Control<'_, Self>,
        _id: PlayerId,
        _stack: &ItemStack,
        _ticks: u8,
    ) {
    }

    fn picked_up(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _stack: &ItemStack) {}

    fn collected(
        &mut self,
        _level: &mut Control<'_, Self>,
        _id: PlayerId,
        _position: [i32; 3],
        _stack: &ItemStack,
    ) {
    }

    fn laid(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _station: Station) {}

    fn crafted(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _work: &Craftwork) {}

    fn opened(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _position: [i32; 3]) {}

    fn closed(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _position: [i32; 3]) {}

    fn applied(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _click: Click) {}

    fn used(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _position: [i32; 3]) {}

    fn hurt(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _damage: &Damage) {}

    fn died(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _death: &Death) {}

    fn respawned(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId) {}

    fn camera_returned(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId) {}

    fn wrote_sign(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _position: [i32; 3]) {}

    fn may_edit(&mut self, _terrain: &Terrain<'_>, _zone: Zone) -> Decision {
        Decision::Allow
    }

    fn edited(&mut self, _level: &mut Control<'_, Self>, _zone: Zone) {}

    fn settled(&mut self, _level: &mut Control<'_, Self>, _changed: &[[i32; 3]]) {}

    fn due(&mut self, _level: &mut Control<'_, Self>, _position: [i32; 3]) {}

    fn copy_failed(&mut self, _level: &mut Control<'_, Self>, _copy: &str, _reason: &str) {}

    fn projectile_hit(&mut self, _level: &mut Control<'_, Self>, _impact: &Impact) {}

    fn heard(&mut self, _level: &mut Control<'_, Self>, _note: &Note) {}
}

type Events = Vec<(PlayerId, LevelEvent)>;

#[derive(Clone, Copy)]
enum Moment<'a> {
    Started,
    Reloaded,
    Ticked,
    Stopping,
    Told(&'a News),
    Settled(&'a [[i32; 3]]),
    Due([i32; 3]),
}

#[derive(Clone, Copy)]
pub(crate) struct Author<'a> {
    pub(crate) id: PlayerId,
    pub(crate) profile: &'a PlayerProfile,
    pub(crate) session: &'a PlaySession,
    pub(crate) is_operator: bool,
    pub(crate) tick: u64,
    pub(crate) palette: &'a BlockPalette,
}

impl<'a> Author<'a> {
    fn view<P>(self, data: &'a mut P) -> PlayerView<'a, P> {
        PlayerView {
            id: self.id,
            profile: self.profile,
            session: self.session,
            is_operator: self.is_operator,
            tick: self.tick,
            data,
        }
    }
}

pub(crate) type DataHandler<M> = Box<dyn FnOnce(&mut M, &mut Control<'_, M>, DataAnswer) + Send>;

trait Installed: Send {
    fn commands(&self) -> Vec<Command>;
    fn asked(&self, request: u64) -> bool;
    fn answer(&mut self, level: &mut Level, out: &mut Events, request: u64, answer: DataAnswer);
    fn admit(&mut self, profile: &PlayerProfile) -> Decision;
    fn decide(&mut self, author: Author<'_>, world: &World, attempt: &mut Attempt<'_>) -> Decision;
    fn craft(
        &mut self,
        author: Author<'_>,
        station: Station,
        craft: &Craft,
        inputs: &[ItemStack],
    ) -> Option<Crafted>;
    fn may_edit(&mut self, terrain: &Terrain<'_>, zone: Zone) -> Decision;
    fn judge(
        &mut self,
        victim: Author<'_>,
        attacker: Option<Author<'_>>,
        damage: &mut Damage,
    ) -> Decision;
    fn live(&mut self, level: &mut Level, out: &mut Events, moment: Moment<'_>);
    fn screen(&mut self, sent: &mut [(PlayerId, LevelEvent)]);
    fn obey(
        &mut self,
        level: &mut Level,
        out: &mut Events,
        caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply>;
}

struct Installation<M: Module> {
    owner: usize,
    module: M,
    players: BTreeMap<PlayerId, M::Player>,
    timers: Timers<M>,
    forms: BTreeMap<(PlayerId, u32), FormHandler<M>>,
    chests: BTreeMap<PlayerId, ChestHandler<M>>,
    requests: BTreeMap<u64, DataHandler<M>>,
}

impl<M: Module> Installation<M> {
    fn run<R>(
        &mut self,
        level: &mut Level,
        out: &mut Events,
        work: impl FnOnce(&mut M, &mut Control<'_, M>) -> R,
    ) -> R {
        let control = &mut Control {
            owner: self.owner,
            level,
            out,
            players: &mut self.players,
            timers: &mut self.timers,
            forms: &mut self.forms,
            chests: &mut self.chests,
            requests: &mut self.requests,
        };
        work(&mut self.module, control)
    }

    fn run_timers(&mut self, level: &mut Level, out: &mut Events) {
        for _ in 0..self.timers.waiting() {
            let Some(work) = self.timers.take_loaded(level.world()) else {
                break;
            };
            self.run(level, out, work);
        }
        let now = level.now();
        while let Some((id, work)) = self.timers.take_due(now) {
            match work {
                Work::Once(work) => self.run(level, out, work),
                Work::Repeated(period, mut work) => {
                    self.timers.start(id);
                    self.run(level, out, &mut work);
                    self.timers.finish(now, period, id, work);
                }
            }
        }
    }

    fn answer(
        &mut self,
        level: &mut Level,
        out: &mut Events,
        id: PlayerId,
        form: u32,
        answer: Option<&str>,
    ) {
        if let Some(handler) = self.forms.remove(&(id, form)) {
            self.run(level, out, |module, control| {
                handler.run(module, control, id, answer);
            });
        }
    }

    fn chest(&mut self, id: PlayerId, menu: u32) -> Option<&mut ChestHandler<M>> {
        self.chests.get_mut(&id).filter(|chest| chest.menu == menu)
    }

    fn click(&mut self, level: &mut Level, out: &mut Events, id: PlayerId, menu: u32, slot: usize) {
        let chest = self.chest(id, menu);
        let Some(mut click) = chest.and_then(|chest| chest.clicks.remove(&slot)) else {
            return;
        };
        self.run(level, out, |module, control| click(module, control, id));
        if let Some(chest) = self.chest(id, menu) {
            chest.clicks.insert(slot, click);
        }
    }

    fn close_chest(&mut self, level: &mut Level, out: &mut Events, id: PlayerId, menu: u32) {
        if self.chest(id, menu).is_none() {
            return;
        }
        let closed = self.chests.remove(&id).and_then(|chest| chest.closed);
        if let Some(action) = closed {
            self.run(level, out, |module, control| action(module, control, id));
        }
    }

    fn tell(&mut self, level: &mut Level, out: &mut Events, id: PlayerId, fact: &Fact) {
        match fact {
            Fact::Answered(form, answer) => {
                return self.answer(level, out, id, *form, answer.as_deref());
            }
            Fact::MenuClicked(menu, slot) => return self.click(level, out, id, *menu, *slot),
            Fact::MenuClosed(menu) => return self.close_chest(level, out, id, *menu),
            _ => {}
        }
        self.run(level, out, |module, control| match fact {
            Fact::Joined => module.joined(control, id),
            Fact::Left(profile) => module.left(control, id, profile),
            Fact::Said(line) => module.said(control, id, line),
            Fact::Moved(from) => module.moved(control, id, *from),
            Fact::Jumped => module.jumped(control, id),
            Fact::Landed(blocks) => module.landed(control, id, *blocks),
            Fact::Sneaked(is_sneaking) => module.sneaked(control, id, *is_sneaking),
            Fact::Sprinted(is_sprinting) => module.sprinted(control, id, *is_sprinting),
            Fact::Flew(is_flying) => module.flew(control, id, *is_flying),
            Fact::Held(hotbar_slot) => module.held(control, id, *hotbar_slot),
            Fact::ChangedMode(mode) => module.changed_mode(control, id, *mode),
            Fact::Clicked(click) => module.clicked(control, id, *click),
            Fact::ClickedPlayer(other) => module.clicked_player(control, id, *other),
            Fact::Touched(display, touch) => module.touched(control, id, *display, *touch),
            Fact::Swung => module.swung(control, id),
            Fact::Emoted(emote) => module.emoted(control, id, emote),
            Fact::Broke(broken) => module.broke(control, id, broken),
            Fact::Placed(placed) => module.placed(control, id, placed),
            Fact::Dropped(stack) => module.dropped(control, id, stack),
            Fact::Consumed(stack) => module.consumed(control, id, stack),
            Fact::Released(stack, ticks) => module.released(control, id, stack, *ticks),
            Fact::PickedUp(stack) => module.picked_up(control, id, stack),
            Fact::Collected(position, stack) => module.collected(control, id, *position, stack),
            Fact::Laid(station) => module.laid(control, id, *station),
            Fact::Crafted(work) => module.crafted(control, id, work),
            Fact::Opened(position) => module.opened(control, id, *position),
            Fact::Closed(position) => module.closed(control, id, *position),
            Fact::Applied(click) => module.applied(control, id, *click),
            Fact::Used(position) => module.used(control, id, *position),
            Fact::WroteSign(position) => module.wrote_sign(control, id, *position),
            Fact::Hurt(damage) => module.hurt(control, id, damage),
            Fact::Died(death) => module.died(control, id, death),
            Fact::Respawned => module.respawned(control, id),
            Fact::CameraReturned => module.camera_returned(control, id),
            Fact::Answered(..) | Fact::MenuClicked(..) | Fact::MenuClosed(_) => {}
        });
        if matches!(fact, Fact::Left(_)) {
            self.players.remove(&id);
            self.chests.remove(&id);
            self.forms.retain(|(player, _), _| *player != id);
        }
    }
}

impl<M: Module> Installed for Installation<M> {
    fn commands(&self) -> Vec<Command> {
        self.module.commands()
    }

    fn asked(&self, request: u64) -> bool {
        self.requests.contains_key(&request)
    }

    fn answer(&mut self, level: &mut Level, out: &mut Events, request: u64, answer: DataAnswer) {
        if let Some(then) = self.requests.remove(&request) {
            self.run(level, out, |module, control| then(module, control, answer));
        }
    }

    fn admit(&mut self, profile: &PlayerProfile) -> Decision {
        self.module.may_join(profile)
    }

    fn decide(&mut self, author: Author<'_>, world: &World, attempt: &mut Attempt<'_>) -> Decision {
        let player = &mut author.view(self.players.entry(author.id).or_default());
        let palette = author.palette;
        let terrain = &Terrain { world, palette };
        let module = &mut self.module;
        match attempt {
            Attempt::Say(line) => module.may_say(player, line),
            Attempt::Run(line) => module.may_run(player, line),
            Attempt::Break(broken) => module.may_break(player, terrain, broken),
            Attempt::Place(placed) => module.may_place(player, terrain, placed),
            Attempt::Click(position) => module.may_click(player, terrain, *position),
            Attempt::Use(position) => module.may_use(player, terrain, *position),
            Attempt::Drop(stack) => module.may_drop(player, stack),
            Attempt::Consume(stack) => module.may_consume(player, stack),
            Attempt::PickUp(stack) => module.may_pick_up(player, stack),
            Attempt::Receive(packet) => module.may_receive(player, packet),
            Attempt::MoveItems(request) => module.may_move_items(player, request),
            Attempt::Die(death) => module.may_die(player, death),
        }
    }

    fn craft(
        &mut self,
        author: Author<'_>,
        station: Station,
        craft: &Craft,
        inputs: &[ItemStack],
    ) -> Option<Crafted> {
        let player = &mut author.view(self.players.entry(author.id).or_default());
        self.module.may_craft(player, station, craft, inputs)
    }

    fn may_edit(&mut self, terrain: &Terrain<'_>, zone: Zone) -> Decision {
        self.module.may_edit(terrain, zone)
    }

    fn judge(
        &mut self,
        victim: Author<'_>,
        attacker: Option<Author<'_>>,
        damage: &mut Damage,
    ) -> Decision {
        let taken = attacker.map(|author| self.players.remove(&author.id).unwrap_or_default());
        let mut other = attacker.zip(taken);
        let mut other_view = other.as_mut().map(|(author, data)| author.view(data));
        let victim = &mut victim.view(self.players.entry(victim.id).or_default());
        let decision = self.module.may_hurt(victim, other_view.as_mut(), damage);
        if let Some((author, data)) = other {
            self.players.insert(author.id, data);
        }
        decision
    }

    fn live(&mut self, level: &mut Level, out: &mut Events, moment: Moment<'_>) {
        match moment {
            Moment::Started => self.run(level, out, M::started),
            Moment::Reloaded => self.run(level, out, M::reloaded),
            Moment::Ticked => {
                self.run_timers(level, out);
                self.run(level, out, M::ticked);
            }
            Moment::Stopping => self.run(level, out, M::stopping),
            Moment::Settled(changed) => {
                self.run(level, out, |module, control| {
                    module.settled(control, changed);
                });
            }
            Moment::Due(position) => {
                self.run(level, out, |module, control| module.due(control, position));
            }
            Moment::Told(News::Of(id, fact)) => self.tell(level, out, *id, fact),
            Moment::Told(News::Edited(zone)) => {
                level.answers_an_edit = true;
                self.run(level, out, |module, control| module.edited(control, *zone));
                level.answers_an_edit = false;
            }
            Moment::Told(News::Landed(impact)) => {
                self.run(level, out, |module, control| {
                    module.projectile_hit(control, impact);
                });
            }
            Moment::Told(News::Heard(note)) => {
                self.run(level, out, |module, control| module.heard(control, note));
            }
            Moment::Told(News::CopyFailed { name, reason }) => {
                self.run(level, out, |module, control| {
                    module.copy_failed(control, name, reason);
                });
            }
        }
    }

    fn screen(&mut self, sent: &mut [(PlayerId, LevelEvent)]) {
        for (id, event) in sent {
            if let LevelEvent::Packets(packets) = event {
                packets.retain_mut(|packet| self.module.may_send(*id, packet));
            }
        }
    }

    fn obey(
        &mut self,
        level: &mut Level,
        out: &mut Events,
        caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        self.run(level, out, |module, control| {
            module.run(control, caller, call)
        })
    }
}

struct Entry {
    name: &'static str,
    commands: Vec<Command>,
    installed: Option<Box<dyn Installed>>,
    has_failed: bool,
}

impl Entry {
    fn call<R>(&mut self, failed: R, run: impl FnOnce(&mut dyn Installed) -> R) -> R {
        if self.has_failed {
            return failed;
        }
        let Some(installed) = self.installed.as_mut() else {
            return failed;
        };
        catch_unwind(AssertUnwindSafe(|| run(installed.as_mut()))).unwrap_or_else(|_| {
            self.has_failed = true;
            failed
        })
    }
}

#[derive(Default)]
pub(crate) struct InstalledModules {
    entries: Vec<Entry>,
    failures_told: usize,
}

impl InstalledModules {
    pub(crate) fn add<M: Module>(&mut self, module: M, commands: Vec<Command>) {
        self.entries.push(Entry {
            name: type_name::<M>(),
            commands,
            installed: Some(Box::new(Installation {
                owner: self.entries.len(),
                module,
                players: BTreeMap::new(),
                timers: Timers::new(),
                forms: BTreeMap::new(),
                chests: BTreeMap::new(),
                requests: BTreeMap::new(),
            })),
            has_failed: false,
        });
    }

    pub(crate) fn admit(&mut self, profile: &PlayerProfile) -> Decision {
        self.first_refusal(|installed| installed.admit(profile))
    }

    pub(crate) fn decide(
        &mut self,
        author: Author<'_>,
        world: &World,
        mut attempt: Attempt<'_>,
    ) -> Decision {
        self.first_refusal(|installed| installed.decide(author, world, &mut attempt))
    }

    pub(crate) fn craft(
        &mut self,
        author: Author<'_>,
        station: Station,
        craft: &Craft,
        inputs: &[ItemStack],
    ) -> Option<Crafted> {
        self.entries.iter_mut().find_map(|entry| {
            entry.call(None, |installed| {
                installed.craft(author, station, craft, inputs)
            })
        })
    }

    pub(crate) fn may_edit(&mut self, terrain: &Terrain<'_>, zone: Zone) -> Decision {
        self.first_refusal(|installed| installed.may_edit(terrain, zone))
    }

    pub(crate) fn judge(
        &mut self,
        victim: Author<'_>,
        attacker: Option<Author<'_>>,
        damage: &mut Damage,
    ) -> Decision {
        self.first_refusal(|installed| installed.judge(victim, attacker, damage))
    }

    fn first_refusal(&mut self, mut ask: impl FnMut(&mut dyn Installed) -> Decision) -> Decision {
        for entry in &mut self.entries {
            if !entry.has_failed && entry.installed.is_none() {
                continue;
            }
            let decision = entry.call(Decision::refuse(""), &mut ask);
            if decision != Decision::Allow {
                return decision;
            }
        }
        Decision::Allow
    }

    fn call_with_level<R>(
        &mut self,
        index: usize,
        level: &mut Level,
        out: &mut Events,
        failed: R,
        run: impl FnOnce(&mut dyn Installed, &mut Level, &mut Events) -> R,
    ) -> R {
        let Some(entry) = self.entries.get_mut(index) else {
            return failed;
        };
        if entry.has_failed {
            return failed;
        }
        let Some(mut installed) = entry.installed.take() else {
            return failed;
        };
        std::mem::swap(&mut level.modules, self);
        let result = catch_unwind(AssertUnwindSafe(|| run(installed.as_mut(), level, out)));
        std::mem::swap(&mut level.modules, self);
        if let Some(entry) = self.entries.get_mut(index) {
            entry.installed = Some(installed);
            if result.is_err() {
                entry.has_failed = true;
            }
        }
        result.unwrap_or(failed)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn started(&mut self, level: &mut Level, out: &mut Events) {
        self.live(level, out, Moment::Started);
        self.renew_commands(level, out);
    }

    pub(crate) fn reloaded(&mut self, level: &mut Level, out: &mut Events) {
        self.live(level, out, Moment::Reloaded);
        self.renew_commands(level, out);
    }

    pub(crate) fn ticked(&mut self, level: &mut Level, out: &mut Events) {
        self.live(level, out, Moment::Ticked);
    }

    pub(crate) fn stopping(&mut self, level: &mut Level, out: &mut Events) {
        self.live(level, out, Moment::Stopping);
    }

    pub(crate) fn tell(&mut self, level: &mut Level, out: &mut Events, news: &News) {
        self.live(level, out, Moment::Told(news));
    }

    pub(crate) fn tell_settled(
        &mut self,
        level: &mut Level,
        out: &mut Events,
        changed: &[[i32; 3]],
    ) {
        self.live(level, out, Moment::Settled(changed));
    }

    pub(crate) fn tell_due(&mut self, level: &mut Level, out: &mut Events, awaited: Awaited) {
        self.call_with_level(awaited.owner, level, out, (), |installed, level, out| {
            installed.live(level, out, Moment::Due(awaited.position));
        });
    }

    pub(crate) fn answer(
        &mut self,
        level: &mut Level,
        out: &mut Events,
        request: u64,
        answer: DataAnswer,
    ) {
        let mut entries = self.entries.iter();
        let index = entries.position(|entry| {
            entry
                .installed
                .as_ref()
                .is_some_and(|installed| installed.asked(request))
        });
        if let Some(index) = index {
            self.call_with_level(index, level, out, (), |installed, level, out| {
                installed.answer(level, out, request, answer);
            });
        }
    }

    fn live(&mut self, level: &mut Level, out: &mut Events, moment: Moment<'_>) {
        for index in 0..self.entries.len() {
            self.call_with_level(index, level, out, (), |installed, level, out| {
                installed.live(level, out, moment);
            });
        }
    }

    fn renew_commands(&mut self, level: &mut Level, out: &mut Events) {
        for entry in &mut self.entries {
            let commands = entry.call(None, |installed| Some(installed.commands()));
            let Some(commands) = commands.filter(|commands| *commands != entry.commands) else {
                continue;
            };
            if level.change_commands(&entry.commands, commands.clone(), out) {
                entry.commands = commands;
            }
        }
    }

    pub(crate) fn owns(&self, command: &str) -> bool {
        let mut commands = self.entries.iter().flat_map(|entry| &entry.commands);
        commands.any(|owned| owned.name == command)
    }

    pub(crate) fn run(
        &mut self,
        level: &mut Level,
        out: &mut Events,
        caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        let failed = Err(Reply::failed("The command failed"));
        let mut entries = self.entries.iter();
        match entries.position(|entry| owns(entry, call.command)) {
            Some(index) => self.call_with_level(index, level, out, failed, |module, level, out| {
                module.obey(level, out, caller, call)
            }),
            None => failed,
        }
    }

    pub(crate) fn screen(&mut self, sent: &mut [(PlayerId, LevelEvent)]) {
        for entry in &mut self.entries {
            entry.call((), |installed| installed.screen(sent));
        }
    }

    pub(crate) fn take_failures(&mut self) -> Vec<&'static str> {
        let failed = self.entries.iter().filter(|entry| entry.has_failed);
        let names: Vec<&'static str> = failed.map(|entry| entry.name).collect();
        if names.len() == self.failures_told {
            return Vec::new();
        }
        self.failures_told = names.len();
        names
    }
}

fn owns(entry: &Entry, command: &str) -> bool {
    entry.commands.iter().any(|owned| owned.name == command)
}

impl fmt::Debug for InstalledModules {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self.entries.iter().map(|entry| entry.name);
        formatter.debug_list().entries(names).finish()
    }
}
