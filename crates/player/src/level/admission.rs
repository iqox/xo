use xo_command::Target;
use xo_config::{
    AccessList, BAN_REASON_CHARACTERS, BannedPlayer, ListedPlayer, MAX_LISTED_PLAYERS,
    PLAYER_NAME_CHARACTERS,
};
use xo_protocol::{DISCONNECT_KICKED, DISCONNECT_NOT_ALLOWED, Disconnect};

use super::orders::{Caller, Events, INVALID_MESSAGE, NO_TARGET, TOO_MANY_TARGETS};
use super::{Level, LevelEvent, PlayerId, PlayerProfile};
use crate::chat::clean_message;
use crate::reply::{Phrase, Reply};

pub const MAX_RECENT_PLAYERS: usize = 1_000;
pub const LISTED_PLAYERS_SHOWN: usize = 50;

const MESSAGE_BANNED: &str = "You are banned";
const MESSAGE_NOT_ALLOWED: &str = "You are not on the allowlist";

const NO_ACCOUNTS: Phrase = plain("This needs xbox_auth = true, because names are not verified");
const LIST_FULL: Phrase = plain("The list is full");
const BAN_OPERATOR: Phrase = plain("{} is an operator, use deop first");
const BANNED: Phrase = Phrase::new("%commands.ban.success", "Banned player {}");
const NOT_BANNED: Phrase = Phrase::new("%commands.ban.failed", "Could not ban player {}");
const UNBANNED: Phrase = Phrase::new("%commands.unban.success", "Unbanned player {}");
const NOT_UNBANNED: Phrase = Phrase::new("%commands.unban.failed", "Could not unban player {}");
const BAN_COUNT: Phrase = plain("There are {} banned players");
const ALLOWED: Phrase = Phrase::new(
    "%commands.allowlist.add.success",
    "Added {} to the allowlist",
);
const NOT_ALLOWED: Phrase = Phrase::new(
    "%commands.allowlist.add.failed",
    "Could not add {} to the allowlist",
);
const REMOVED: Phrase = Phrase::new(
    "%commands.allowlist.remove.success",
    "Removed {} from the allowlist",
);
const NOT_REMOVED: Phrase = Phrase::new(
    "%commands.allowlist.remove.failed",
    "Could not remove {} from the allowlist",
);
const ALLOWLIST_ON: Phrase = Phrase::new("%commands.allowlist.enabled", "Turned on the allowlist");
const ALLOWLIST_OFF: Phrase =
    Phrase::new("%commands.allowlist.disabled", "Turned off the allowlist");
const ALLOWED_COUNT: Phrase = plain("There are {} allowed players, and the allowlist is {}");
const MORE_PLAYERS: Phrase = plain("and {} more");

const fn plain(english: &'static str) -> Phrase {
    Phrase { key: None, english }
}

impl Level {
    pub fn set_access(&mut self, access: AccessList) {
        self.access = Some(access);
        self.tell_all_operators();
    }

    pub fn take_changed_access(&mut self) -> Option<AccessList> {
        std::mem::take(&mut self.access_changed)
            .then(|| {
                self.tell_all_operators();
                self.access.clone()
            })
            .flatten()
    }

    pub(super) fn refusal(&mut self, profile: &PlayerProfile) -> Option<Disconnect> {
        let access = self.access.as_mut()?;
        if !profile.xuid.is_empty() {
            self.recent
                .retain(|known| known.xuid.as_ref() != Some(&profile.xuid));
            self.recent.truncate(MAX_RECENT_PLAYERS - 1);
            self.recent.push_front(ListedPlayer {
                xuid: Some(profile.xuid.clone()),
                name: profile.name.clone(),
            });
            self.access_changed |= recognise(access, profile);
        }
        let is_account = |player: &ListedPlayer| player.xuid.as_ref() == Some(&profile.xuid);
        if let Some(ban) = access.banned.iter().find(|ban| is_account(&ban.player)) {
            return Some(banned(&ban.reason));
        }
        let is_allowed = !access.is_allowlist_enabled
            || access.operators.contains_key(&profile.xuid)
            || access.allowed.iter().any(is_account);
        (!is_allowed).then(|| Disconnect::new(DISCONNECT_NOT_ALLOWED, MESSAGE_NOT_ALLOWED))
    }

    pub(super) fn ban(
        &mut self,
        caller: Caller,
        target: &Target,
        reason: &str,
        out: &mut Events,
    ) -> Result<Vec<Reply>, Reply> {
        let player = self.account_named(self.name_in(caller, target)?);
        let reason = clean_message(reason);
        if !BAN_REASON_CHARACTERS.contains(&reason.chars().count()) {
            return Err(Reply::failure(INVALID_MESSAGE, []));
        }
        let access = self.verified_access()?;
        let name = player.name.clone();
        let is_operator = match &player.xuid {
            Some(xuid) => access.operators.contains_key(xuid),
            None => false,
        };
        if is_operator {
            return Err(Reply::failure(BAN_OPERATOR, [name]));
        }
        let is_known = access
            .banned
            .iter()
            .any(|ban| is_same(&ban.player, &player));
        if is_known || !is_name(&name) {
            return Err(Reply::failure(NOT_BANNED, [name]));
        }
        if access.banned.len() >= MAX_LISTED_PLAYERS {
            return Err(Reply::failure(LIST_FULL, []));
        }
        let farewell = banned(&reason);
        let xuid = player.xuid.clone();
        access.banned.push(BannedPlayer { player, reason });
        self.access_changed = true;
        let online: Vec<PlayerId> = self
            .members
            .iter()
            .filter(|(_, member)| xuid.as_ref() == Some(&member.profile.xuid))
            .map(|(id, _)| *id)
            .collect();
        for id in online {
            out.push((id, LevelEvent::Kick(farewell.clone())));
            self.remove(id, out);
        }
        Ok(vec![Reply::success(BANNED, [name])])
    }

    pub(super) fn unban(&mut self, caller: Caller, target: &Target) -> Result<Vec<Reply>, Reply> {
        let name = self.name_in(caller, target)?;
        let banned = &mut self.verified_access()?.banned;
        let count = banned.len();
        banned.retain(|ban| !ban.player.name.eq_ignore_ascii_case(&name));
        if banned.len() == count {
            return Err(Reply::failure(NOT_UNBANNED, [name]));
        }
        self.access_changed = true;
        Ok(vec![Reply::success(UNBANNED, [name])])
    }

    pub(super) fn list_bans(&mut self) -> Result<Vec<Reply>, Reply> {
        let banned = &self.verified_access()?.banned;
        let title = Reply::success(BAN_COUNT, [banned.len().to_string()]);
        let lines = banned.iter().map(|ban| {
            if ban.reason.is_empty() {
                ban.player.name.clone()
            } else {
                format!("{}: {}", ban.player.name, ban.reason)
            }
        });
        Ok(listing(title, lines))
    }

    pub(super) fn turn_allowlist(&mut self, action: &str) -> Result<Vec<Reply>, Reply> {
        let access = self.verified_access()?;
        let is_enabled = match action {
            "on" => true,
            "off" => false,
            _ => {
                let state = if access.is_allowlist_enabled {
                    "on"
                } else {
                    "off"
                };
                let count = access.allowed.len().to_string();
                let title = Reply::success(ALLOWED_COUNT, [count, state.to_owned()]);
                let names = access.allowed.iter().map(|player| player.name.clone());
                return Ok(listing(title, names));
            }
        };
        let was_enabled = std::mem::replace(&mut access.is_allowlist_enabled, is_enabled);
        self.access_changed |= was_enabled != is_enabled;
        let phrase = if is_enabled {
            ALLOWLIST_ON
        } else {
            ALLOWLIST_OFF
        };
        Ok(vec![Reply::success(phrase, [])])
    }

    pub(super) fn change_allowlist(
        &mut self,
        caller: Caller,
        action: &str,
        target: &Target,
    ) -> Result<Vec<Reply>, Reply> {
        let player = self.account_named(self.name_in(caller, target)?);
        let name = player.name.clone();
        let allowed = &mut self.verified_access()?.allowed;
        let phrase = if action == "remove" {
            let count = allowed.len();
            allowed.retain(|known| {
                !is_same(known, &player) && !known.name.eq_ignore_ascii_case(&name)
            });
            if allowed.len() == count {
                return Err(Reply::failure(NOT_REMOVED, [name]));
            }
            REMOVED
        } else {
            if !is_name(&name) || allowed.iter().any(|known| is_same(known, &player)) {
                return Err(Reply::failure(NOT_ALLOWED, [name]));
            }
            if allowed.len() >= MAX_LISTED_PLAYERS {
                return Err(Reply::failure(LIST_FULL, []));
            }
            allowed.push(player);
            ALLOWED
        };
        self.access_changed = true;
        Ok(vec![Reply::success(phrase, [name])])
    }

    fn verified_access(&mut self) -> Result<&mut AccessList, Reply> {
        self.access
            .as_mut()
            .ok_or_else(|| Reply::failure(NO_ACCOUNTS, []))
    }

    fn name_in(&self, caller: Caller, target: &Target) -> Result<String, Reply> {
        match (target, caller) {
            (Target::Named(name), _) => Ok(clean_message(name)),
            (Target::Caller, Caller::Player(_)) => Ok(self.caller_name(caller)),
            (Target::Caller, Caller::Console) => Err(Reply::failure(NO_TARGET, [])),
            (Target::Everyone, _) => Err(Reply::failure(TOO_MANY_TARGETS, [])),
        }
    }

    fn account_named(&self, name: String) -> ListedPlayer {
        let is_named = |known: &str| known.eq_ignore_ascii_case(&name);
        let recent = self.recent.iter().find(|known| is_named(&known.name));
        let listed = || {
            let access = self.access.as_ref()?;
            let operators = access.operators.iter();
            let mut operators = operators.filter(|(_, known)| is_named(known));
            if let Some((xuid, known)) = operators.next() {
                return Some(ListedPlayer {
                    xuid: Some(xuid.clone()),
                    name: known.clone(),
                });
            }
            let banned = access.banned.iter().map(|ban| &ban.player);
            let mut listed = banned.chain(&access.allowed);
            listed.find(|known| is_named(&known.name)).cloned()
        };
        let members = self.members.values().map(|member| &member.profile);
        let mut online = members.filter(|profile| !profile.xuid.is_empty());
        let online = online.find(|profile| is_named(&profile.name));
        online
            .map(|profile| ListedPlayer {
                xuid: Some(profile.xuid.clone()),
                name: profile.name.clone(),
            })
            .or_else(|| recent.cloned())
            .or_else(listed)
            .unwrap_or(ListedPlayer { xuid: None, name })
    }
}

fn banned(reason: &str) -> Disconnect {
    if reason.is_empty() {
        Disconnect::new(DISCONNECT_KICKED, MESSAGE_BANNED)
    } else {
        Disconnect::new(DISCONNECT_KICKED, &format!("{MESSAGE_BANNED}: {reason}"))
    }
}

fn is_name(name: &str) -> bool {
    PLAYER_NAME_CHARACTERS.contains(&name.chars().count())
}

fn is_same(known: &ListedPlayer, player: &ListedPlayer) -> bool {
    match (&known.xuid, &player.xuid) {
        (Some(known), Some(xuid)) => known == xuid,
        _ => known.name.eq_ignore_ascii_case(&player.name),
    }
}

fn recognise(access: &mut AccessList, profile: &PlayerProfile) -> bool {
    let mut is_changed = false;
    if let Some(name) = access.operators.get_mut(&profile.xuid)
        && *name != profile.name
    {
        name.clone_from(&profile.name);
        is_changed = true;
    }
    let mut is_listed = false;
    access
        .banned
        .retain_mut(|ban| identify(&mut ban.player, profile, &mut is_listed, &mut is_changed));
    is_listed = false;
    access
        .allowed
        .retain_mut(|player| identify(player, profile, &mut is_listed, &mut is_changed));
    is_changed
}

fn identify(
    player: &mut ListedPlayer,
    profile: &PlayerProfile,
    is_listed: &mut bool,
    is_changed: &mut bool,
) -> bool {
    let is_account = match &player.xuid {
        Some(xuid) => *xuid == profile.xuid,
        None => player.name.eq_ignore_ascii_case(&profile.name),
    };
    if !is_account {
        return true;
    }
    *is_changed |= player.xuid.is_none() || player.name != profile.name || *is_listed;
    player.xuid = Some(profile.xuid.clone());
    player.name.clone_from(&profile.name);
    !std::mem::replace(is_listed, true)
}

fn listing(title: Reply, lines: impl ExactSizeIterator<Item = String>) -> Vec<Reply> {
    let hidden = lines.len().saturating_sub(LISTED_PLAYERS_SHOWN);
    let shown = lines.take(LISTED_PLAYERS_SHOWN);
    let mut replies = vec![title];
    replies.extend(shown.map(|line| Reply::success(Phrase::PLAIN, [line])));
    if hidden > 0 {
        replies.push(Reply::success(MORE_PLAYERS, [hidden.to_string()]));
    }
    replies
}
