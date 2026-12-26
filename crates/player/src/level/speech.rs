use xo_config::WorldName;
use xo_protocol::{AuthoredText, GamePacket, Text};

use super::{Level, LevelEvent, PlayerId};
use crate::attempt::{Attempt, ChatLine};
use crate::chat::{MAX_CHAT_CHARACTERS, clean_message};
use crate::fact::{Fact, News};
use crate::module::Decision;
use crate::reply::Reply;

const MILLIS_PER_TICK: u64 = 50;
const TOO_FAST: &str = "§cYou are sending messages too fast.";
const TOO_LONG: &str = "§cYour message is too long.";
const JOINED: &str = "§e%multiplayer.player.joined";
const LEFT: &str = "§e%multiplayer.player.left";

#[derive(Clone, Debug, PartialEq)]
pub enum JournalEntry {
    Said { name: String, message: String },
    Ran { name: String, line: String },
    Answered(Vec<Reply>),
    ModuleFailed { name: &'static str },
    CommandsRefused { reason: String },
    CopyFailed { name: WorldName, reason: String },
    BlocksBusy,
}

impl Level {
    pub fn take_journal(&mut self) -> Vec<JournalEntry> {
        std::mem::take(&mut self.journal)
    }

    pub(super) fn now_millis(&self) -> u64 {
        self.ticks.saturating_mul(MILLIS_PER_TICK)
    }

    pub(super) fn hear(&mut self, id: PlayerId, text: Text, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let now = self.now_millis();
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let (Text::Chat(said), Some(_)) = (text, member.session()) else {
            return;
        };
        let refusal = if !member.chat.admit(now, 1) {
            Some(TOO_FAST)
        } else if said.message.chars().count() > MAX_CHAT_CHARACTERS {
            Some(TOO_LONG)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.tell(id, Text::System(refusal.to_owned()), out);
            return;
        }
        let message = clean_message(&said.message);
        if message.is_empty() {
            return;
        }
        let xuid = member.profile.xuid.clone();
        let mut line = ChatLine {
            name: member.profile.name.clone(),
            message,
        };
        let decision = self.ask(id, Attempt::Say(&mut line));
        if let Decision::Refuse(reason) = decision {
            self.tell_refusal(id, Some(reason), out);
            return;
        }
        let said = AuthoredText {
            name: line.name,
            xuid,
            message: line.message,
        };
        self.journal.push(JournalEntry::Said {
            name: said.name.clone(),
            message: said.message.clone(),
        });
        let line = ChatLine {
            name: said.name.clone(),
            message: said.message.clone(),
        };
        self.broadcast(&Text::Chat(said), out);
        self.facts.push_back(News::Of(id, Fact::Said(line)));
    }

    pub(super) fn tell(&self, id: PlayerId, text: Text, out: &mut Vec<(PlayerId, LevelEvent)>) {
        out.push((id, LevelEvent::Packets(vec![GamePacket::Text(text)])));
    }

    pub(super) fn broadcast(&self, text: &Text, out: &mut Vec<(PlayerId, LevelEvent)>) {
        for (&id, member) in &self.members {
            if member.session().is_some() {
                self.tell(id, text.clone(), out);
            }
        }
    }

    pub(super) fn tell_joined(&self, name: &str, out: &mut Vec<(PlayerId, LevelEvent)>) {
        self.broadcast(&about(JOINED, name), out);
    }

    pub(super) fn tell_left(&self, name: &str, out: &mut Vec<(PlayerId, LevelEvent)>) {
        self.broadcast(&about(LEFT, name), out);
    }
}

fn about(key: &'static str, name: &str) -> Text {
    Text::Translation {
        key,
        parameters: vec![name.to_owned()],
    }
}
