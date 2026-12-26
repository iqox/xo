use std::collections::BTreeMap;

use xo_command::{Access, Argument, Call, Command, CommandError, CommandSet, Coordinate, Target};
use xo_config::{MAX_LISTED_PLAYERS, WorldName};
use xo_protocol::{
    AuthoredText, AvailableCommand, CommandOutput, CommandRequest, GameMode, GamePacket, Text,
};

use super::atlas::{Order, Report, ServerRequest};
use super::control::is_inside;
use super::{
    JournalEntry, Level, LevelEvent, Member, MemberState, NAMESPACE, PlayerId, TICKS_PER_SECOND,
    push_packets,
};
use crate::attempt::Attempt;
use crate::chat::{MAX_CHAT_CHARACTERS, clean_message};
use crate::combat::Harm;
use crate::effect::{ActiveEffect, Effect};
use crate::module::Decision;
use crate::reply::{Phrase, Reply};
use crate::session::PlaySession;
use crate::weather::Weather;

const SERVER_COMMANDS: [&str; 13] = [
    "list",
    "say",
    "op",
    "deop",
    "ban",
    "unban",
    "banlist",
    "allowlist",
    "world",
    "backup",
    "status",
    "reload",
    "stop",
];
const PLAYER_COMMANDS: [&str; 2] = ["kick", "tell"];
const CONSOLE: &str = "Server";
const HELP: &str = "help";
const TICKS_PER_DAY: i64 = 24_000;
const MESSAGE_KICKED: &str = "You were kicked from the game";
const ANNOUNCEMENT: &str = "%chat.type.announcement";
const WHISPERED: &str = "%commands.message.display.incoming";
const OPPED: &str = "%commands.op.message";
const DEOPPED: &str = "%commands.deop.message";
const MODE_CHANGED: &str = "%gameMode.changed";

pub(super) const NO_TARGET: Phrase = Phrase::new(
    "%commands.generic.noTargetMatch",
    "No targets matched selector",
);
pub(super) const TOO_MANY_TARGETS: Phrase = Phrase::new(
    "%commands.generic.tooManyTargets",
    "Too many targets matched selector",
);
const PLAYER_NOT_FOUND: Phrase = Phrase::new(
    "%commands.generic.player.notFound",
    "That player cannot be found",
);
const PLAYERS: Phrase = Phrase::new("%commands.players.list", "There are {}/{} players online:");
const USAGE: Phrase = Phrase {
    key: None,
    english: "Usage: {}",
};
const OWN_PING: Phrase = Phrase {
    key: None,
    english: "Your ping is {} ms",
};
const OTHER_PING: Phrase = Phrase {
    key: None,
    english: "The ping of {} is {} ms",
};
const PING_UNKNOWN: Phrase = Phrase {
    key: None,
    english: "The ping of {} has not been measured yet",
};
const WHISPER: Phrase = Phrase::new(
    "%commands.message.display.outgoing",
    "You whisper to {}: {}",
);
const WHISPER_TO_SELF: Phrase = Phrase::new(
    "%commands.message.sameTarget",
    "You can't send a private message to yourself!",
);
pub(super) const INVALID_MESSAGE: Phrase =
    Phrase::new("%commands.generic.invalidMessage", "Invalid message length");
const OWN_MODE: Phrase = Phrase::new("%commands.gamemode.success.self", "Set own game mode to {}");
const OTHER_MODE: Phrase = Phrase::new(
    "%commands.gamemode.success.other",
    "Set the game mode to {} for {}",
);
const ITEM_NOT_FOUND: Phrase = Phrase {
    key: None,
    english: "There is no such item with name {}",
};
const GIVEN: Phrase = Phrase::new("%commands.give.success", "Gave {} * {} to {}");
const TELEPORTED: Phrase = Phrase::new("%commands.tp.success", "Teleported {} to {}");
const TELEPORTED_TO_POSITION: Phrase = Phrase::new(
    "%commands.tp.success.coordinates",
    "Teleported {} to {}, {}, {}",
);
const OUT_OF_WORLD: Phrase = Phrase::new(
    "%commands.tp.outOfWorld",
    "Cannot teleport entities outside of the world",
);
const TIME_SET: Phrase = Phrase::new("%commands.time.set", "Set the time to {}");
const TIME_ADDED: Phrase = Phrase::new("%commands.time.added", "Added {} to the time");
const DAYTIME: Phrase = Phrase::new("%commands.time.query.daytime", "Daytime is {}");
const DAY: Phrase = Phrase::new("%commands.time.query.day", "Day is {}");
const GAMETIME: Phrase = Phrase::new("%commands.time.query.gametime", "Gametime is {}");
const SUNNY: Phrase = Phrase::new("%commands.weather.clear", "Changing to clear weather");
const RAINY: Phrase = Phrase::new("%commands.weather.rain", "Changing to rainy weather");
const STORMY: Phrase = Phrase::new("%commands.weather.thunder", "Changing to rain and thunder");
const CLEARED: Phrase = Phrase::new(
    "%commands.clear.success",
    "Cleared the inventory of {}, removing {} items",
);
const NOTHING_TO_CLEAR: Phrase = Phrase::new(
    "%commands.clear.failure.no.items",
    "Could not clear the inventory of {}, no items to remove",
);
const KILLED: Phrase = Phrase::new("%commands.kill.successful", "Killed {}");
const EFFECT_GIVEN: Phrase = Phrase::new(
    "%commands.effect.success",
    "Gave {} * {} to {} for {} seconds",
);
const EFFECT_REMOVED: Phrase = Phrase::new("%commands.effect.success.removed", "Took {} from {}");
const EFFECT_MISSING: Phrase = Phrase::new(
    "%commands.effect.failure.notActive",
    "Couldn't take {} from {} as they do not have the effect",
);
const EFFECTS_REMOVED: Phrase = Phrase::new(
    "%commands.effect.success.removed.all",
    "Took all effects from {}",
);
const EFFECTS_MISSING: Phrase = Phrase::new(
    "%commands.effect.failure.notActive.all",
    "Couldn't take any effects from {} as they do not have any",
);
const USUAL_EFFECT_SECONDS: u32 = 30;
const KICKED: Phrase = Phrase::new("%commands.kick.success", "Kicked {} from the game");
const KICKED_WITH_REASON: Phrase = Phrase::new(
    "%commands.kick.success.reason",
    "Kicked {} from the game: '{}'",
);
const ANNOUNCED: Phrase = Phrase::new(ANNOUNCEMENT, "[{}] {}");
const OP_DONE: Phrase = Phrase::new("%commands.op.success", "Opped: {}");
const OP_FAILED: Phrase = Phrase::new("%commands.op.failed", "Could not op: {}");
const DEOP_DONE: Phrase = Phrase::new("%commands.deop.success", "De-opped: {}");
const DEOP_FAILED: Phrase = Phrase::new("%commands.deop.failed", "Could not de-op: {}");
const STOPPING: Phrase = Phrase::new("%commands.stop.start", "Stopping the server");

pub(super) type Events = Vec<(PlayerId, LevelEvent)>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Caller {
    Console,
    Player(PlayerId),
}

impl Level {
    pub fn set_commands(&mut self, commands: CommandSet) {
        let creative = &self.catalog.creative.items;
        let mut names: Vec<String> = self
            .catalog
            .items
            .iter()
            .filter(|entry| {
                let id = i32::from(entry.runtime_id);
                creative.iter().any(|created| created.item.network_id == id)
            })
            .map(|entry| short_name(&entry.name).to_owned())
            .collect();
        names.sort_unstable();
        self.item_names = names.into();
        self.commands = commands;
    }

    pub(super) fn ask_to_stop(&mut self) {
        if self.is_main() {
            self.stop_requested = true;
        } else {
            self.atlas.reports.push(Report::Stopped);
        }
    }

    pub fn take_stop(&mut self) -> bool {
        std::mem::take(&mut self.stop_requested)
    }

    pub fn run_console(&mut self, line: &str, out: &mut Events) -> Vec<Reply> {
        self.settle(out, |level, out| level.run(Caller::Console, line, out))
    }

    pub(super) fn is_operator(&self, member: &Member) -> bool {
        super::is_operator(self.access.as_ref(), &member.profile)
    }

    pub(super) fn command_list(&self, is_operator: bool) -> Vec<AvailableCommand> {
        let access = if is_operator {
            Access::Operator
        } else {
            Access::Player
        };
        let mut commands = self.commands.available(access, &self.item_names);
        commands.retain(|command| command.name != HELP);
        commands
    }

    pub(crate) fn change_commands(
        &mut self,
        old: &[Command],
        new: Vec<Command>,
        out: &mut Events,
    ) -> bool {
        let is_kept = |command: &&Command| !old.iter().any(|gone| gone.name == command.name);
        let kept = self.commands.commands(Access::Operator).filter(is_kept);
        match CommandSet::new(kept.cloned().chain(new).collect()) {
            Ok(commands) => self.commands = commands,
            Err(err) => {
                let reason = err.to_string();
                self.journal.push(JournalEntry::CommandsRefused { reason });
                return false;
            }
        }
        for (id, member) in &self.members {
            if member.session().is_some() {
                let commands = self.command_list(self.is_operator(member));
                push_packets(*id, vec![GamePacket::AvailableCommands(commands)], out);
            }
        }
        true
    }

    pub(super) fn obey(&mut self, id: PlayerId, request: CommandRequest, out: &mut Events) {
        let now = self.now_millis();
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        if member.session().is_none() {
            return;
        }
        let replies = if !member.orders.admit(now, 1) {
            vec![Reply::failure(Phrase::TOO_FAST, [])]
        } else {
            match self.ask(id, Attempt::Run(&request.line)) {
                Decision::Allow if self.asks_main(id, &request.line) => {
                    let asked = Report::Asked(id, Box::new(request));
                    return self.atlas.reports.push(asked);
                }
                Decision::Allow => self.run(Caller::Player(id), &request.line, out),
                Decision::Refuse(reason) => vec![Reply::failure(Phrase::PLAIN, [reason])],
            }
        };
        self.answer_command(id, request, replies, out);
    }

    pub(super) fn answer_command(
        &self,
        id: PlayerId,
        request: CommandRequest,
        replies: Vec<Reply>,
        out: &mut Events,
    ) {
        let output = CommandOutput {
            origin: request.origin,
            messages: replies.into_iter().map(Reply::into_message).collect(),
        };
        let packets = vec![GamePacket::CommandOutput(Box::new(output))];
        push_packets(id, packets, out);
    }

    fn asks_main(&self, id: PlayerId, line: &str) -> bool {
        if self.is_main() {
            return false;
        }
        let Some(member) = self.members.get(&id) else {
            return false;
        };
        let access = if self.is_operator(member) {
            Access::Operator
        } else {
            Access::Player
        };
        let Ok(call) = self.commands.parse(line, access) else {
            return false;
        };
        let is_local_puppet = || match call.arguments.first() {
            Some(Argument::Player(Target::Named(name))) => self
                .puppets
                .keys()
                .any(|puppet| self.member_name(*puppet).eq_ignore_ascii_case(name)),
            _ => false,
        };
        SERVER_COMMANDS.contains(&call.command)
            || (PLAYER_COMMANDS.contains(&call.command) && !is_local_puppet())
    }

    pub(super) fn set_operators(&mut self, operators: BTreeMap<String, String>, out: &mut Events) {
        let known = self.access.get_or_insert_default();
        let before = std::mem::replace(&mut known.operators, operators);
        let changed: Vec<(PlayerId, bool)> = self
            .members
            .iter()
            .map(|(id, member)| (*id, member, before.contains_key(&member.profile.xuid)))
            .filter(|(_, member, was)| self.is_operator(member) != *was)
            .map(|(id, _, was)| (id, was))
            .collect();
        for (id, was_operator) in changed {
            let message = if was_operator { DEOPPED } else { OPPED };
            self.show_access(id, message, out);
        }
    }

    pub(super) fn run(&mut self, caller: Caller, line: &str, out: &mut Events) -> Vec<Reply> {
        let access = match caller {
            Caller::Console => Access::Operator,
            Caller::Player(id) => match self.members.get(&id) {
                Some(member) if self.is_operator(member) => Access::Operator,
                _ => Access::Player,
            },
        };
        let call = match self.commands.parse(line, access) {
            Ok(call) => call,
            Err(error) => return self.explain(caller, line, error),
        };
        if let Some(world) = self.world_to_run_in(caller, &call) {
            self.dispatch(world, Order::Run(line.to_owned()));
            return Vec::new();
        }
        let is_open = |command: &Command| command.name == call.command;
        if !self.commands.commands(Access::Player).any(is_open) {
            self.journal.push(JournalEntry::Ran {
                name: self.caller_name(caller),
                line: clean_message(line),
            });
        }
        let result = if self.modules.owns(call.command) {
            let mut result = Ok(Vec::new());
            self.with_modules(out, |modules, level, out| {
                result = modules.run(level, out, caller, &call);
            });
            result
        } else {
            self.execute(caller, access, call, out)
        };
        result.unwrap_or_else(|reply| vec![reply])
    }

    fn world_to_run_in(&self, caller: Caller, call: &Call) -> Option<WorldName> {
        let is_for_server =
            SERVER_COMMANDS.contains(&call.command) || PLAYER_COMMANDS.contains(&call.command);
        if caller != Caller::Console || is_for_server {
            return None;
        }
        let name = call.arguments.iter().find_map(|argument| match argument {
            Argument::Player(Target::Named(name)) => Some(name),
            _ => None,
        })?;
        let mut members = self.members.values();
        let member = members.find(|member| member.profile.name.eq_ignore_ascii_case(name))?;
        let world = member.away_in().filter(|_| member.is_reachable());
        world.cloned()
    }

    fn execute(
        &mut self,
        caller: Caller,
        access: Access,
        call: Call,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        if let Some(done) = self.operate(caller, &call, out) {
            return done;
        }
        let name = call.command;
        let mut arguments = call.arguments.into_iter();
        let first = arguments.next();
        let second = arguments.next();
        let third = arguments.next();
        let fourth = arguments.next();
        match (name, first, second, third) {
            (HELP, None, ..) => Ok(self.describe(access, None)),
            (HELP, Some(Argument::Word(command)), ..) => {
                let found = self.describe(access, Some(command.trim_start_matches('/')));
                if found.is_empty() {
                    return Err(Reply::failure(Phrase::UNKNOWN, [command]));
                }
                Ok(found)
            }
            ("list", ..) => Ok(self.list_players()),
            ("world", Some(Argument::Choice("tp")), Some(Argument::Word(world)), target) => {
                self.send_players(caller, &world, &named_or_caller(target))
            }
            ("world", Some(Argument::Choice(action)), Some(Argument::Word(world)), _) => {
                self.change_worlds(caller, action, &world)
            }
            ("world", ..) => Ok(self.list_worlds()),
            ("ping", target, ..) => self.tell_ping(caller, &named_or_caller(target)),
            ("tell", Some(Argument::Player(target)), Some(Argument::Text(message)), _) => {
                self.whisper(caller, &target, &message, out)
            }
            ("say", Some(Argument::Text(message)), ..) => {
                Ok(self.announce_text(caller, &message, out))
            }
            ("gamemode", Some(Argument::Choice(mode)), target, _) => {
                self.change_mode(caller, mode_named(mode), &named_or_caller(target), out)
            }
            ("give", Some(Argument::Player(target)), Some(Argument::Item(item)), amount) => {
                let amount = match amount {
                    Some(Argument::Integer(amount)) => u16::try_from(amount).unwrap_or(1),
                    _ => 1,
                };
                self.give(caller, &target, &item, amount)
            }
            ("tp", Some(Argument::Player(target)), Some(destination), _) => {
                self.teleport(caller, &target, &destination, out)
            }
            ("tp", Some(destination), ..) => {
                self.teleport(caller, &Target::Caller, &destination, out)
            }
            ("time", Some(Argument::Choice(action)), Some(value), _) => {
                Ok(vec![self.change_time(action, &value, out)])
            }
            ("effect", Some(Argument::Player(target)), Some(Argument::Choice(effect)), seconds) => {
                let Some(effect) = Effect::named(effect) else {
                    return self.end_effects(caller, &target, out);
                };
                let number = |argument| match argument {
                    Some(Argument::Integer(number)) => u32::try_from(number).ok(),
                    _ => None,
                };
                let seconds = number(seconds).unwrap_or(USUAL_EFFECT_SECONDS);
                let amplifier = number(fourth).and_then(|it| u8::try_from(it).ok());
                let active = ActiveEffect {
                    effect,
                    level: amplifier.unwrap_or(0).saturating_add(1),
                    ticks: seconds.saturating_mul(TICKS_PER_SECOND),
                };
                self.give_effect(caller, &target, active, out)
            }
            ("weather", Some(Argument::Choice(weather)), ..) => {
                Ok(vec![self.order_weather(weather, out)])
            }
            ("clear", target, ..) => self.empty_inventories(caller, &named_or_caller(target)),
            ("kill", target, ..) => self.kill(caller, &named_or_caller(target), out),
            ("kick", Some(Argument::Player(target)), reason, _) => {
                let reason = match reason {
                    Some(Argument::Text(reason)) => clean_message(&reason),
                    _ => String::new(),
                };
                self.kick(caller, &target, &reason, out)
            }
            ("op", Some(Argument::Player(target)), ..) => self.promote(caller, &target, out),
            ("deop", Some(Argument::Player(target)), ..) => self.demote(caller, &target, out),
            ("ban", Some(Argument::Player(target)), reason, _) => {
                let reason = match &reason {
                    Some(Argument::Text(reason)) => reason,
                    _ => "",
                };
                self.ban(caller, &target, reason, out)
            }
            ("unban", Some(Argument::Player(target)), ..) => self.unban(caller, &target),
            ("banlist", ..) => self.list_bans(),
            ("allowlist", Some(Argument::Choice(action)), Some(Argument::Player(target)), _) => {
                self.change_allowlist(caller, action, &target)
            }
            ("allowlist", Some(Argument::Choice(action)), ..) => self.turn_allowlist(action),
            ("backup", ..) => {
                self.ask_server(caller, ServerRequest::BackUp);
                Ok(vec![Reply::done("Saving the worlds and copying them")])
            }
            ("status", ..) => {
                self.ask_server(caller, ServerRequest::Status);
                Ok(Vec::new())
            }
            ("reload", ..) => {
                self.ask_server(caller, ServerRequest::Reload);
                Ok(Vec::new())
            }
            ("stop", ..) => {
                self.ask_to_stop();
                Ok(vec![Reply::success(STOPPING, [])])
            }
            _ => Err(Reply::failure(Phrase::UNKNOWN, [name.to_owned()])),
        }
    }

    pub(super) fn caller_name(&self, caller: Caller) -> String {
        let member = match caller {
            Caller::Console => None,
            Caller::Player(id) => self.members.get(&id),
        };
        member.map_or_else(|| CONSOLE.to_owned(), |member| member.profile.name.clone())
    }

    pub(super) fn member_name(&self, id: PlayerId) -> String {
        self.caller_name(Caller::Player(id))
    }

    pub(super) fn targets(&self, caller: Caller, target: &Target) -> Result<Vec<PlayerId>, Reply> {
        self.targets_among(caller, target, |member| member.session().is_some())
    }

    pub(super) fn targets_anywhere(
        &self,
        caller: Caller,
        target: &Target,
    ) -> Result<Vec<PlayerId>, Reply> {
        self.targets_among(caller, target, Member::is_reachable)
    }

    fn targets_among(
        &self,
        caller: Caller,
        target: &Target,
        is_reachable: impl Fn(&Member) -> bool,
    ) -> Result<Vec<PlayerId>, Reply> {
        let members = self.members.iter();
        let playing = members.filter(|(_, member)| is_reachable(member));
        let found: Vec<PlayerId> = match (target, caller) {
            (Target::Caller, Caller::Player(id)) => vec![id],
            (Target::Caller, Caller::Console) => Vec::new(),
            (Target::Everyone, _) => playing.map(|(id, _)| *id).collect(),
            (Target::Named(name), _) => {
                let named: Vec<PlayerId> = playing
                    .filter(|(_, member)| member.profile.name.eq_ignore_ascii_case(name))
                    .map(|(id, _)| *id)
                    .collect();
                if named.is_empty() {
                    return Err(Reply::failure(PLAYER_NOT_FOUND, []));
                }
                named
            }
        };
        if found.is_empty() {
            return Err(Reply::failure(NO_TARGET, []));
        }
        Ok(found)
    }

    fn explain(&self, caller: Caller, line: &str, error: CommandError) -> Vec<Reply> {
        if caller != Caller::Console || !matches!(error, CommandError::Unexpected { .. }) {
            return vec![error.into()];
        }
        let word = line.split_whitespace().next().unwrap_or_default();
        let name = word.strip_prefix('/').unwrap_or(word);
        let mut commands = self.commands.commands(Access::Operator);
        let command = commands.find(|command| command.is_called(name));
        let usages = command.map(Command::usages).unwrap_or_default();
        let usages = usages
            .into_iter()
            .map(|usage| Reply::failure(USAGE, [usage]));
        std::iter::once(error.into()).chain(usages).collect()
    }

    fn describe(&self, access: Access, name: Option<&str>) -> Vec<Reply> {
        self.commands
            .commands(access)
            .filter(|command| name.is_none_or(|name| command.is_called(name)))
            .flat_map(|command| {
                let title = format!("§e/{}§r - {}", command.name, command.description);
                let usages = name.map(|_| command.usages()).unwrap_or_default();
                std::iter::once(title).chain(usages)
            })
            .map(|line| Reply::success(Phrase::PLAIN, [line]))
            .collect()
    }

    fn list_players(&self) -> Vec<Reply> {
        let playing = self
            .members
            .iter()
            .filter(|(id, member)| !Self::is_puppet(**id) && member.is_reachable());
        let names: Vec<&str> = playing
            .map(|(_, member)| member.profile.name.as_str())
            .collect();
        let limit = self.settings.max_players.to_string();
        let mut replies = vec![Reply::success(PLAYERS, [names.len().to_string(), limit])];
        if !names.is_empty() {
            replies.push(Reply::success(Phrase::PLAIN, [names.join(", ")]));
        }
        replies
    }

    fn tell_ping(&self, caller: Caller, target: &Target) -> Result<Vec<Reply>, Reply> {
        let measured = |id| {
            let name = self.member_name(id);
            let Some(ping) = self.ping(id) else {
                return Reply::failure(PING_UNKNOWN, [name]);
            };
            let millis = ping.as_millis().to_string();
            if caller == Caller::Player(id) {
                Reply::success(OWN_PING, [millis])
            } else {
                Reply::success(OTHER_PING, [name, millis])
            }
        };
        let targets = self.targets(caller, target)?;
        Ok(targets.into_iter().map(measured).collect())
    }

    fn whisper(
        &mut self,
        caller: Caller,
        target: &Target,
        message: &str,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let message = clean_message(message);
        let mut targets = self.targets_anywhere(caller, target)?;
        targets.retain(|id| Caller::Player(*id) != caller);
        if targets.is_empty() {
            return Err(Reply::failure(WHISPER_TO_SELF, []));
        }
        if message.is_empty() || message.chars().count() > MAX_CHAT_CHARACTERS {
            return Err(Reply::failure(INVALID_MESSAGE, []));
        }
        let now = self.now_millis();
        let mut author = match caller {
            Caller::Console => None,
            Caller::Player(id) => self.members.get_mut(&id),
        };
        let is_calm = |author: &mut &mut Member| author.chat.admit(now, 1);
        if !author.as_mut().is_none_or(is_calm) {
            return Err(Reply::failure(Phrase::TOO_FAST, []));
        }
        let text = match author {
            Some(author) => Text::Whisper(AuthoredText {
                name: author.profile.name.clone(),
                xuid: author.profile.xuid.clone(),
                message: message.clone(),
            }),
            None => Text::Translation {
                key: WHISPERED,
                parameters: vec![CONSOLE.to_owned(), message.clone()],
            },
        };
        let sent = targets.into_iter().map(|id| {
            self.tell(id, text.clone(), out);
            Reply::success(WHISPER, [self.member_name(id), message.clone()])
        });
        Ok(sent.collect())
    }

    fn announce_text(&self, caller: Caller, message: &str, out: &mut Events) -> Vec<Reply> {
        let said = [self.caller_name(caller), clean_message(message)];
        let text = Text::Translation {
            key: ANNOUNCEMENT,
            parameters: said.to_vec(),
        };
        let everyone = self.members.iter();
        let everyone = everyone.filter(|(_, member)| member.is_reachable());
        for (&id, _) in everyone {
            self.tell(id, text.clone(), out);
        }
        match caller {
            Caller::Console => vec![Reply::success(ANNOUNCED, said)],
            Caller::Player(_) => Vec::new(),
        }
    }

    fn change_mode(
        &mut self,
        caller: Caller,
        mode: GameMode,
        target: &Target,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let targets = self.targets(caller, target)?;
        let mut replies = Vec::new();
        for id in targets {
            self.set_mode(id, mode, out);
            let name = self.member_name(id);
            if caller == Caller::Player(id) {
                replies.push(Reply::success(OWN_MODE, [mode.name().to_owned()]));
            } else {
                let parameters = vec![mode.name().to_owned()];
                let key = MODE_CHANGED;
                self.tell(id, Text::Translation { key, parameters }, out);
                replies.push(Reply::success(OTHER_MODE, [mode.name().to_owned(), name]));
            }
        }
        Ok(replies)
    }

    fn give(
        &mut self,
        caller: Caller,
        target: &Target,
        item: &str,
        amount: u16,
    ) -> Result<Vec<Reply>, Reply> {
        let targets = self.targets(caller, target)?;
        let stack = self
            .item(item, amount)
            .ok_or_else(|| Reply::failure(ITEM_NOT_FOUND, [item.to_owned()]))?;
        let mut replies = Vec::new();
        for id in targets {
            let name = self.member_name(id);
            let given = self.give_item(id, stack.clone());
            let item = short_name(item).to_owned();
            replies.push(Reply::success(GIVEN, [item, given.to_string(), name]));
        }
        Ok(replies)
    }

    fn give_effect(
        &mut self,
        caller: Caller,
        target: &Target,
        active: ActiveEffect,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let effect = active.effect.name().to_owned();
        let mut replies = Vec::new();
        for id in self.targets(caller, target)? {
            let name = self.member_name(id);
            let session = self.player(id).filter(|session| session.is_alive());
            let Some(session) = session else {
                replies.push(Reply::failure(NO_TARGET, []));
                continue;
            };
            let had_it = session.has_effect(active.effect);
            self.change_session(id, |session, out| session.add_effect(active, out), out);
            let named = [effect.clone(), name.clone()];
            replies.push(match (active.ticks, had_it) {
                (0, true) => Reply::success(EFFECT_REMOVED, named),
                (0, false) => Reply::failure(EFFECT_MISSING, named),
                (ticks, _) => {
                    let amplifier = (active.level - 1).to_string();
                    let seconds = (ticks / TICKS_PER_SECOND).to_string();
                    Reply::success(EFFECT_GIVEN, [effect.clone(), amplifier, name, seconds])
                }
            });
        }
        Ok(replies)
    }

    fn end_effects(
        &mut self,
        caller: Caller,
        target: &Target,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let mut replies = Vec::new();
        for id in self.targets(caller, target)? {
            let name = self.member_name(id);
            let session = self.player(id);
            let had_any =
                session.is_some_and(|it| Effect::ALL.iter().any(|effect| it.has_effect(*effect)));
            self.change_session(id, PlaySession::clear_effects, out);
            replies.push(if had_any {
                Reply::success(EFFECTS_REMOVED, [name])
            } else {
                Reply::failure(EFFECTS_MISSING, [name])
            });
        }
        Ok(replies)
    }

    pub(super) fn change_session(
        &mut self,
        id: PlayerId,
        change: impl FnOnce(&mut PlaySession, &mut Vec<GamePacket>),
        out: &mut Events,
    ) {
        if let Some(member) = self.members.get_mut(&id)
            && let MemberState::Playing(session) = &mut member.state
        {
            member.touched = true;
            let mut packets = Vec::new();
            change(session, &mut packets);
            push_packets(id, packets, out);
        }
    }

    fn empty_inventories(&mut self, caller: Caller, target: &Target) -> Result<Vec<Reply>, Reply> {
        let mut replies = Vec::new();
        for id in self.targets(caller, target)? {
            let name = self.member_name(id);
            replies.push(match self.take_items(id) {
                0 => Reply::failure(NOTHING_TO_CLEAR, [name]),
                removed => Reply::success(CLEARED, [name, removed.to_string()]),
            });
        }
        Ok(replies)
    }

    fn kill(
        &mut self,
        caller: Caller,
        target: &Target,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let mut replies = Vec::new();
        for id in self.targets(caller, target)? {
            self.harm(id, Harm::Death, out);
            replies.push(Reply::success(KILLED, [self.member_name(id)]));
        }
        Ok(replies)
    }

    fn order_weather(&mut self, weather: &str, out: &mut Events) -> Reply {
        let (weather, phrase) = match weather {
            "rain" => (Weather::Rain, RAINY),
            "thunder" => (Weather::Thunder, STORMY),
            _ => (Weather::Clear, SUNNY),
        };
        self.change_weather(weather, out);
        Reply::success(phrase, [])
    }

    fn teleport(
        &mut self,
        caller: Caller,
        target: &Target,
        destination: &Argument,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let targets = self.targets(caller, target)?;
        let goal = match destination {
            Argument::Player(goal) => match self.targets(caller, goal)?[..] {
                [goal] => Some(goal),
                _ => return Err(Reply::failure(TOO_MANY_TARGETS, [])),
            },
            _ => None,
        };
        let origin = match caller {
            Caller::Console => None,
            Caller::Player(id) => self.player(id).map(|session| session.position()),
        };
        let position = match (destination, goal) {
            (Argument::Position(coordinates), _) => {
                absolute(coordinates, origin.unwrap_or(self.settings.position))
            }
            (_, Some(goal)) => self.player(goal).map(|session| session.position()),
            _ => None,
        };
        let position = position.ok_or_else(|| Reply::failure(OUT_OF_WORLD, []))?;
        let mut replies = Vec::new();
        for id in targets {
            let name = self.member_name(id);
            self.move_player(id, position, out);
            replies.push(match goal {
                Some(goal) => Reply::success(TELEPORTED, [name, self.member_name(goal)]),
                None => {
                    let [x, y, z] = position.map(|axis| format!("{axis:.2}"));
                    Reply::success(TELEPORTED_TO_POSITION, [name, x, y, z])
                }
            });
        }
        Ok(replies)
    }

    fn change_time(&mut self, action: &str, value: &Argument, out: &mut Events) -> Reply {
        let time = self.settings.time;
        let reply = match (action, value) {
            ("add", Argument::Integer(ticks)) => {
                self.settings.time = time.saturating_add(i64::from(*ticks));
                Reply::success(TIME_ADDED, [ticks.to_string()])
            }
            ("set", Argument::Integer(ticks)) => {
                self.settings.time = i64::from(*ticks);
                Reply::success(TIME_SET, [ticks.to_string()])
            }
            ("set", Argument::Choice(moment)) => {
                let ticks = moment_ticks(moment);
                self.settings.time = ticks;
                Reply::success(TIME_SET, [ticks.to_string()])
            }
            (_, Argument::Choice("day")) => {
                return Reply::success(DAY, [time.div_euclid(TICKS_PER_DAY).to_string()]);
            }
            (_, Argument::Choice("daytime")) => {
                return Reply::success(DAYTIME, [time.rem_euclid(TICKS_PER_DAY).to_string()]);
            }
            _ => return Reply::success(GAMETIME, [self.ticks.to_string()]),
        };
        self.show_time(out);
        reply
    }

    pub(super) fn set_time(&mut self, time: i64, out: &mut Events) {
        self.settings.time = time;
        self.show_time(out);
    }

    fn show_time(&mut self, out: &mut Events) {
        self.save_due = true;
        self.time_changed = true;
        let ids: Vec<PlayerId> = self.playing().collect();
        for id in ids {
            push_packets(id, vec![self.shown_time()], out);
        }
    }

    fn kick(
        &mut self,
        caller: Caller,
        target: &Target,
        reason: &str,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let targets = self.targets_anywhere(caller, target)?;
        let mut replies = Vec::new();
        for id in targets {
            let name = self.member_name(id);
            let (message, reply) = if reason.is_empty() {
                (MESSAGE_KICKED, Reply::success(KICKED, [name]))
            } else {
                let parameters = [name, reason.to_owned()];
                (reason, Reply::success(KICKED_WITH_REASON, parameters))
            };
            self.expel(id, message, out);
            replies.push(reply);
        }
        Ok(replies)
    }

    fn promote(
        &mut self,
        caller: Caller,
        target: &Target,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let targets = self.targets_anywhere(caller, target)?;
        let mut replies = Vec::new();
        for id in targets {
            let Some(profile) = self.members.get(&id).map(|member| member.profile.clone()) else {
                continue;
            };
            let operators = self.access.as_mut().map(|access| &mut access.operators);
            let is_new = match operators {
                Some(operators)
                    if !profile.xuid.is_empty() && operators.len() < MAX_LISTED_PLAYERS =>
                {
                    operators
                        .insert(profile.xuid, profile.name.clone())
                        .is_none()
                }
                _ => false,
            };
            if !is_new {
                replies.push(Reply::failure(OP_FAILED, [profile.name]));
                continue;
            }
            self.access_changed = true;
            self.show_access(id, OPPED, out);
            replies.push(Reply::success(OP_DONE, [profile.name]));
        }
        Ok(replies)
    }

    fn demote(
        &mut self,
        caller: Caller,
        target: &Target,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let online = self.targets_anywhere(caller, target);
        let mut accounts: Vec<(String, String)> = Vec::new();
        for id in online.iter().flatten() {
            if let Some(member) = self.members.get(id) {
                accounts.push((member.profile.xuid.clone(), member.profile.name.clone()));
            }
        }
        if let (Target::Named(name), Some(access), true) =
            (target, &self.access, accounts.is_empty())
        {
            let known = access
                .operators
                .iter()
                .filter(|(_, known)| known.eq_ignore_ascii_case(name));
            accounts.extend(known.map(|(xuid, known)| (xuid.clone(), known.clone())));
        }
        if accounts.is_empty() {
            online?;
        }
        let mut replies = Vec::new();
        for (xuid, name) in accounts {
            let access = self.access.as_mut();
            let was_operator =
                access.is_some_and(|access| access.operators.remove(&xuid).is_some());
            if !was_operator {
                replies.push(Reply::failure(DEOP_FAILED, [name]));
                continue;
            }
            self.access_changed = true;
            let member = self
                .members
                .iter()
                .find(|(_, member)| member.profile.xuid == xuid);
            if let Some(id) = member.map(|(id, _)| *id) {
                self.show_access(id, DEOPPED, out);
            }
            replies.push(Reply::success(DEOP_DONE, [name]));
        }
        Ok(replies)
    }

    fn show_access(&mut self, id: PlayerId, key: &'static str, out: &mut Events) {
        let Some(is_operator) = self.members.get(&id).map(|member| self.is_operator(member)) else {
            return;
        };
        let commands = self.command_list(is_operator);
        let Some(MemberState::Playing(session)) =
            self.members.get_mut(&id).map(|member| &mut member.state)
        else {
            return;
        };
        session.set_operator(is_operator);
        let abilities = GamePacket::UpdateAbilities(session.abilities());
        let packets = vec![abilities, GamePacket::AvailableCommands(commands)];
        push_packets(id, packets, out);
        let parameters = Vec::new();
        self.tell(id, Text::Translation { key, parameters }, out);
    }
}

pub(super) fn short_name(name: &str) -> &str {
    name.strip_prefix(NAMESPACE).unwrap_or(name)
}

fn mode_named(name: &str) -> GameMode {
    match name {
        "creative" | "c" | "1" => GameMode::Creative,
        "adventure" | "a" | "2" => GameMode::Adventure,
        "spectator" => GameMode::Spectator,
        _ => GameMode::Survival,
    }
}

fn moment_ticks(name: &str) -> i64 {
    match name {
        "noon" => 6_000,
        "sunset" => 12_000,
        "night" => 13_000,
        "midnight" => 18_000,
        "sunrise" => 23_000,
        _ => 1_000,
    }
}

pub(super) fn absolute(coordinates: &[Coordinate; 3], origin: [f32; 3]) -> Option<[f32; 3]> {
    let mut position = origin;
    for (axis, coordinate) in position.iter_mut().zip(coordinates) {
        *axis = if coordinate.is_relative {
            *axis + coordinate.value
        } else {
            coordinate.value
        };
    }
    is_inside(position).then_some(position)
}

fn named_or_caller(target: Option<Argument>) -> Target {
    match target {
        Some(Argument::Player(target)) => target,
        _ => Target::Caller,
    }
}
