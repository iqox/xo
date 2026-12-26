use std::collections::{BTreeMap, BTreeSet};

use xo_command::Target;
use xo_config::WorldName;
use xo_protocol::{CommandRequest, Disconnect, Text};

use super::orders::Events;
use super::{Caller, Level, LevelEvent, Member, PlayerId, PlayerProfile};
use crate::hall::HallNews;
use crate::note::Note;
use crate::record::PlayerRecord;
use crate::reply::{Phrase, Reply};
use crate::session::Pose;

pub const MAX_OTHER_WORLDS: usize = 32;

const INVALID_NAME: Phrase =
    plain("{} is not a world name, use up to 32 lowercase letters, digits, - or _");
const WORLD_COUNT: Phrase = plain("There are {} worlds:");
const WORLD: Phrase = plain("{}: {} players");
const OPENING: Phrase = plain("Opening the world {}");
const OPENED: &str = "The world {} is open";
const NOT_OPENED: &str = "The world {} was not opened: ";
const ALREADY_OPEN: Phrase = plain("The world {} is already open");
const BUSY: Phrase = plain("The world {} is still opening or closing");
const TOO_MANY: Phrase = plain("Too many worlds are open, {} cannot be opened");
const NOT_OPEN: Phrase = plain("The world {} is not open");
const MAIN_STAYS: Phrase = plain("The world {} stays open while the server runs");
const CLOSING: Phrase = plain("Closing the world {}, its players go to the main world");
const SENT: Phrase = plain("Sent {} to the world {}");
const ALREADY_THERE: Phrase = plain("{} is already in the world {}");
const NOT_READY: Phrase = plain("{} cannot be sent to another world yet");

const REASON_NO_ANSWER: &str = "the world it copies does not answer";

const fn plain(english: &'static str) -> Phrase {
    Phrase { key: None, english }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Connecting,
    Playing {
        chunk_radius: i32,
        sees_death_screen: bool,
        pose: Pose,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Traveller {
    pub id: PlayerId,
    pub profile: PlayerProfile,
    pub record: PlayerRecord,
    pub latency: Option<std::time::Duration>,
    pub stage: Stage,
    pub destination: WorldName,
    pub is_return: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Arrive(Box<Traveller>),
    Deliver(PlayerId, LevelEvent),
    Leave(PlayerId),
    Send(PlayerId, WorldName),
    Run(String),
    SetOperators(BTreeMap<String, String>),
    SetWorlds(BTreeSet<WorldName>),
    LoseCopy(WorldName, String),
    Hear(Vec<Note>),
    Close(Option<Disconnect>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dispatch {
    To(WorldName, Order),
    Open { name: WorldName, is_new: bool },
    Copy(WorldName),
    Ask(Caller, ServerRequest),
    ToHalls(Option<usize>, HallNews),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServerRequest {
    BackUp,
    Status,
    Reload,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    Returned(Box<Traveller>),
    Left(PlayerId),
    Arrived(PlayerId),
    Kept(PlayerId, Box<PlayerRecord>),
    Asked(PlayerId, Box<CommandRequest>),
    OpenCopy(WorldName),
    CloseCopy(WorldName),
    Notified(Option<WorldName>, Vec<Note>),
    Failed,
    Stopped,
}

#[derive(Debug)]
pub(super) struct Atlas {
    pub(super) name: WorldName,
    pub(super) open: BTreeSet<WorldName>,
    pub(super) opening: BTreeMap<WorldName, Caller>,
    pub(super) closing: BTreeSet<WorldName>,
    pub(super) held: Vec<PlayerId>,
    pub(super) departures: Vec<(PlayerId, WorldName)>,
    pub(super) dispatches: Vec<Dispatch>,
    pub(super) reports: Vec<Report>,
}

impl Default for Atlas {
    fn default() -> Self {
        Self {
            name: WorldName::main(),
            open: BTreeSet::new(),
            opening: BTreeMap::new(),
            closing: BTreeSet::new(),
            held: Vec::new(),
            departures: Vec::new(),
            dispatches: Vec::new(),
            reports: Vec::new(),
        }
    }
}

impl Level {
    #[must_use]
    pub fn named(mut self, name: WorldName) -> Self {
        self.atlas.name = name;
        self
    }

    #[must_use]
    pub fn name(&self) -> &WorldName {
        &self.atlas.name
    }

    pub fn worlds(&self) -> impl Iterator<Item = &WorldName> {
        let is_other = |name: &&WorldName| **name != self.atlas.name;
        let others = self.atlas.open.iter().filter(is_other);
        std::iter::once(&self.atlas.name).chain(others)
    }

    #[must_use]
    pub fn has_other_worlds(&self) -> bool {
        !self.atlas.open.is_empty() || !self.atlas.closing.is_empty()
    }

    #[must_use]
    pub fn whereabouts(&self, id: PlayerId) -> Option<&WorldName> {
        let member = self.members.get(&id)?;
        Some(member.away_in().unwrap_or(&self.atlas.name))
    }

    pub fn take_dispatches(&mut self) -> Vec<Dispatch> {
        std::mem::take(&mut self.atlas.dispatches)
    }

    pub fn take_reports(&mut self) -> Vec<Report> {
        std::mem::take(&mut self.atlas.reports)
    }

    pub fn add_world(&mut self, name: WorldName, out: &mut Events) {
        if let Some(caller) = self.atlas.opening.remove(&name) {
            self.inform(caller, OPENED.replace("{}", name.as_str()), out);
        }
        self.atlas.open.insert(name.clone());
        self.tell_operators(&name);
        self.tell_worlds();
        if name.is_copy() {
            self.add_copy(&name);
        } else {
            self.copy_opened_template(&name);
        }
    }

    pub fn refuse_world(&mut self, name: &WorldName, reason: &str, out: &mut Events) {
        if let Some(caller) = self.atlas.opening.remove(name) {
            let mut text = NOT_OPENED.replace("{}", name.as_str());
            text.push_str(reason);
            self.inform(caller, text, out);
        }
        if name.is_copy() {
            self.refuse_copy(name, reason);
        } else {
            self.refuse_copies_of(name, reason);
        }
    }

    pub fn forget_world(&mut self, name: &WorldName, out: &mut Events) {
        self.atlas.closing.remove(name);
        if self.atlas.open.remove(name) {
            self.tell_worlds();
        }
        let is_there = |member: &Member| member.away_in() == Some(name);
        let lost: Vec<PlayerId> = self
            .members
            .iter()
            .filter(|(_, member)| is_there(member))
            .map(|(id, _)| *id)
            .collect();
        for id in lost {
            self.finish_leaving(id, out);
        }
    }

    pub fn lose_world(&mut self, name: &WorldName) {
        if self.atlas.open.remove(name) {
            self.atlas.closing.insert(name.clone());
            self.refuse_copies_of(name, REASON_NO_ANSWER);
            self.tell_worlds();
        }
    }

    pub fn close_worlds(&mut self, reason: &Disconnect) {
        for name in std::mem::take(&mut self.atlas.open) {
            self.dispatch(name.clone(), Order::Close(Some(reason.clone())));
            self.atlas.closing.insert(name);
        }
    }

    pub(super) fn close_world(&mut self, name: &WorldName) {
        if self.atlas.open.remove(name) {
            self.dispatch(name.clone(), Order::Close(None));
            self.atlas.closing.insert(name.clone());
            self.tell_worlds();
        }
    }

    pub(super) fn dispatch(&mut self, world: WorldName, order: Order) {
        if matches!(order, Order::Arrive(_) | Order::Close(_)) {
            self.send_post_to(&world);
        }
        self.atlas.dispatches.push(Dispatch::To(world, order));
    }

    fn tell_worlds(&mut self) {
        let mut known = self.atlas.open.clone();
        known.insert(self.atlas.name.clone());
        for name in self.atlas.open.clone() {
            self.dispatch(name, Order::SetWorlds(known.clone()));
        }
    }

    fn tell_operators(&mut self, name: &WorldName) {
        if let Some(access) = &self.access {
            let operators = access.operators.clone();
            self.dispatch(name.clone(), Order::SetOperators(operators));
        }
    }

    pub(super) fn tell_all_operators(&mut self) {
        for name in self.atlas.open.clone() {
            self.tell_operators(&name);
        }
    }

    pub(super) fn ask_server(&mut self, caller: Caller, request: ServerRequest) {
        self.atlas.dispatches.push(Dispatch::Ask(caller, request));
    }

    pub fn answer(&self, caller: Caller, replies: &[Reply], out: &mut Events) {
        for reply in replies {
            let colour = if reply.is_success { "" } else { "§c" };
            self.inform(caller, format!("{colour}{}", reply.in_english()), out);
        }
    }

    fn inform(&self, caller: Caller, text: String, out: &mut Events) {
        if let Caller::Player(id) = caller {
            self.tell(id, Text::System(text), out);
        }
    }

    pub(super) fn list_worlds(&self) -> Vec<Reply> {
        let count = |name: &WorldName| {
            let players = self.members.iter().filter(|(id, member)| {
                !Self::is_puppet(**id)
                    && !member.is_leaving()
                    && member.away_in().unwrap_or(&self.atlas.name) == name
            });
            players.count()
        };
        let worlds: Vec<Reply> = self
            .worlds()
            .map(|name| Reply::success(WORLD, [name.to_string(), count(name).to_string()]))
            .collect();
        let title = Reply::success(WORLD_COUNT, [worlds.len().to_string()]);
        std::iter::once(title).chain(worlds).collect()
    }

    pub(super) fn change_worlds(
        &mut self,
        caller: Caller,
        action: &str,
        name: &str,
    ) -> Result<Vec<Reply>, Reply> {
        let is_unloading = action == "unload";
        let name = self.world_named(name, is_unloading)?;
        let text = [name.to_string()];
        let is_busy = self.atlas.opening.contains_key(&name) || self.atlas.closing.contains(&name);
        if is_busy {
            return Err(Reply::failure(BUSY, text));
        }
        let is_open = name.is_main() || self.atlas.open.contains(&name);
        if is_unloading {
            if name.is_main() {
                return Err(Reply::failure(MAIN_STAYS, text));
            }
            if !is_open {
                return Err(Reply::failure(NOT_OPEN, text));
            }
            self.close_world(&name);
            return Ok(vec![Reply::success(CLOSING, text)]);
        }
        if is_open {
            return Err(Reply::failure(ALREADY_OPEN, text));
        }
        if !self.has_room_for_world() {
            return Err(Reply::failure(TOO_MANY, text));
        }
        self.atlas.opening.insert(name.clone(), caller);
        let is_new = action == "create";
        self.atlas.dispatches.push(Dispatch::Open { name, is_new });
        Ok(vec![Reply::success(OPENING, text)])
    }

    pub(super) fn send_players(
        &mut self,
        caller: Caller,
        name: &str,
        target: &Target,
    ) -> Result<Vec<Reply>, Reply> {
        let world = self.world_named(name, true)?;
        if !world.is_main() && !self.atlas.open.contains(&world) {
            return Err(Reply::failure(NOT_OPEN, [world.to_string()]));
        }
        let targets = self.targets_anywhere(caller, target)?;
        let send = |id| {
            let text = [self.member_name(id), world.to_string()];
            if self.whereabouts(id) == Some(&world) {
                Reply::failure(ALREADY_THERE, text)
            } else if self.send_to(id, &world) {
                Reply::success(SENT, text)
            } else {
                let [name, _] = text;
                Reply::failure(NOT_READY, [name])
            }
        };
        Ok(targets.into_iter().map(send).collect())
    }

    fn world_named(&self, name: &str, may_be_copy: bool) -> Result<WorldName, Reply> {
        let lowercase = name.to_ascii_lowercase();
        let mut known = self.atlas.open.iter().chain(&self.atlas.closing);
        let copy = known.find(|known| may_be_copy && known.as_str() == lowercase);
        copy.cloned()
            .or_else(|| WorldName::parse(&lowercase).ok())
            .ok_or_else(|| Reply::failure(INVALID_NAME, [name.to_owned()]))
    }
}
