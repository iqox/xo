use std::any::type_name;
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};

use xo_protocol::{GameMode, ItemStack, StackRequest};
use xo_world::World;

use crate::attempt::{Attempt, BlockBreak, BlockPlacement, ChatLine};
use crate::fact::{Click, Fact};
use crate::level::{Control, Level, LevelEvent, PlayerId, PlayerProfile};
use crate::session::PlaySession;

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
        _world: &World,
        _broken: &mut BlockBreak,
    ) -> Decision {
        Decision::Allow
    }

    fn may_place(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _world: &World,
        _placed: &BlockPlacement,
    ) -> Decision {
        Decision::Allow
    }

    fn may_use(
        &mut self,
        _player: &mut PlayerView<'_, Self::Player>,
        _world: &World,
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

    fn started(&mut self, _level: &mut Control<'_, Self>) {}

    fn ticked(&mut self, _level: &mut Control<'_, Self>) {}

    fn stopping(&mut self, _level: &mut Control<'_, Self>) {}

    fn joined(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId) {}

    fn left(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _profile: &PlayerProfile) {}

    fn said(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _line: &ChatLine) {}

    fn moved(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _from: [f32; 3]) {}

    fn jumped(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId) {}

    fn sneaked(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _is_sneaking: bool) {}

    fn sprinted(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _is_sprinting: bool) {}

    fn flew(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _is_flying: bool) {}

    fn held(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _hotbar_slot: u8) {}

    fn changed_mode(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _mode: GameMode) {}

    fn clicked(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _click: Click) {}

    fn broke(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _broken: &BlockBreak) {}

    fn placed(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _placed: &BlockPlacement) {}

    fn dropped(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _stack: &ItemStack) {}

    fn picked_up(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _stack: &ItemStack) {}

    fn opened(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _position: [i32; 3]) {}

    fn closed(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _position: [i32; 3]) {}

    fn wrote_sign(&mut self, _level: &mut Control<'_, Self>, _id: PlayerId, _position: [i32; 3]) {}
}

type Events = Vec<(PlayerId, LevelEvent)>;

#[derive(Clone, Copy)]
enum Moment<'a> {
    Started,
    Ticked,
    Stopping,
    Told(PlayerId, &'a Fact),
}

#[derive(Clone, Copy)]
pub(crate) struct Author<'a> {
    pub(crate) id: PlayerId,
    pub(crate) profile: &'a PlayerProfile,
    pub(crate) session: &'a PlaySession,
    pub(crate) is_operator: bool,
    pub(crate) tick: u64,
}

trait Installed: Send {
    fn admit(&mut self, profile: &PlayerProfile) -> Decision;
    fn decide(&mut self, author: Author<'_>, world: &World, attempt: &mut Attempt<'_>) -> Decision;
    fn live(&mut self, level: &mut Level, out: &mut Events, moment: Moment<'_>);
}

struct Installation<M: Module> {
    module: M,
    players: BTreeMap<PlayerId, M::Player>,
}

impl<M: Module> Installed for Installation<M> {
    fn admit(&mut self, profile: &PlayerProfile) -> Decision {
        self.module.may_join(profile)
    }

    fn decide(&mut self, author: Author<'_>, world: &World, attempt: &mut Attempt<'_>) -> Decision {
        let player = &mut PlayerView {
            id: author.id,
            profile: author.profile,
            session: author.session,
            is_operator: author.is_operator,
            tick: author.tick,
            data: self.players.entry(author.id).or_default(),
        };
        let module = &mut self.module;
        match attempt {
            Attempt::Say(line) => module.may_say(player, line),
            Attempt::Run(line) => module.may_run(player, line),
            Attempt::Break(broken) => module.may_break(player, world, broken),
            Attempt::Place(placed) => module.may_place(player, world, placed),
            Attempt::Use(position) => module.may_use(player, world, *position),
            Attempt::Drop(stack) => module.may_drop(player, stack),
            Attempt::PickUp(stack) => module.may_pick_up(player, stack),
            Attempt::MoveItems(request) => module.may_move_items(player, request),
        }
    }

    fn live(&mut self, level: &mut Level, out: &mut Events, moment: Moment<'_>) {
        let Self { module, players } = self;
        let control = &mut Control {
            level,
            out,
            players,
        };
        let (id, fact) = match moment {
            Moment::Started => return module.started(control),
            Moment::Ticked => return module.ticked(control),
            Moment::Stopping => return module.stopping(control),
            Moment::Told(id, fact) => (id, fact),
        };
        match fact {
            Fact::Joined => module.joined(control, id),
            Fact::Left(profile) => {
                module.left(control, id, profile);
                self.players.remove(&id);
            }
            Fact::Said(line) => module.said(control, id, line),
            Fact::Moved(from) => module.moved(control, id, *from),
            Fact::Jumped => module.jumped(control, id),
            Fact::Sneaked(is_sneaking) => module.sneaked(control, id, *is_sneaking),
            Fact::Sprinted(is_sprinting) => module.sprinted(control, id, *is_sprinting),
            Fact::Flew(is_flying) => module.flew(control, id, *is_flying),
            Fact::Held(hotbar_slot) => module.held(control, id, *hotbar_slot),
            Fact::ChangedMode(mode) => module.changed_mode(control, id, *mode),
            Fact::Clicked(click) => module.clicked(control, id, *click),
            Fact::Broke(broken) => module.broke(control, id, broken),
            Fact::Placed(placed) => module.placed(control, id, placed),
            Fact::Dropped(stack) => module.dropped(control, id, stack),
            Fact::PickedUp(stack) => module.picked_up(control, id, stack),
            Fact::Opened(position) => module.opened(control, id, *position),
            Fact::Closed(position) => module.closed(control, id, *position),
            Fact::WroteSign(position) => module.wrote_sign(control, id, *position),
        }
    }
}

struct Entry {
    name: &'static str,
    installed: Box<dyn Installed>,
    has_failed: bool,
}

impl Entry {
    fn call<R>(&mut self, failed: R, run: impl FnOnce(&mut dyn Installed) -> R) -> R {
        if self.has_failed {
            return failed;
        }
        catch_unwind(AssertUnwindSafe(|| run(self.installed.as_mut()))).unwrap_or_else(|_| {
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
    pub(crate) fn add<M: Module>(&mut self, module: M) {
        self.entries.push(Entry {
            name: type_name::<M>(),
            installed: Box::new(Installation {
                module,
                players: BTreeMap::new(),
            }),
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

    fn first_refusal(&mut self, mut ask: impl FnMut(&mut dyn Installed) -> Decision) -> Decision {
        for entry in &mut self.entries {
            let decision = entry.call(Decision::refuse(""), &mut ask);
            if decision != Decision::Allow {
                return decision;
            }
        }
        Decision::Allow
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn started(&mut self, level: &mut Level, out: &mut Events) {
        self.live(level, out, Moment::Started);
    }

    pub(crate) fn ticked(&mut self, level: &mut Level, out: &mut Events) {
        self.live(level, out, Moment::Ticked);
    }

    pub(crate) fn stopping(&mut self, level: &mut Level, out: &mut Events) {
        self.live(level, out, Moment::Stopping);
    }

    pub(crate) fn tell(&mut self, level: &mut Level, out: &mut Events, id: PlayerId, fact: &Fact) {
        self.live(level, out, Moment::Told(id, fact));
    }

    fn live(&mut self, level: &mut Level, out: &mut Events, moment: Moment<'_>) {
        for entry in &mut self.entries {
            entry.call((), |installed| installed.live(level, out, moment));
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

impl fmt::Debug for InstalledModules {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self.entries.iter().map(|entry| entry.name);
        formatter.debug_list().entries(names).finish()
    }
}
