use std::sync::Arc;

use xo_config::{AccessList, BannedPlayer, ListedPlayer, MAX_LISTED_PLAYERS};
use xo_player::{
    LISTED_PLAYERS_SHOWN, Level, LevelEvent, LevelSettings, MAX_RECENT_PLAYERS, PlayerId,
    PlayerProfile, vanilla_commands,
};
use xo_protocol::{
    DISCONNECT_KICKED, DISCONNECT_NOT_ALLOWED, Disconnect, GameMode, Skin, SpawnCatalog,
};
use xo_world::World;

const NEEDS_ACCOUNTS: &str = "This needs xbox_auth = true, because names are not verified";

struct Door {
    level: Level,
    next_id: PlayerId,
}

impl Door {
    fn new(access: Option<AccessList>) -> Self {
        let settings = LevelSettings {
            game_mode: GameMode::Survival,
            position: [0.5, 64.0, 0.5],
            world_name: String::new(),
            time: 0,
            daylight_cycle: false,
            max_chunk_radius: 4,
            max_players: 2,
        };
        let mut level = Level::new(World::flat(0, &[]), SpawnCatalog::default(), settings);
        match vanilla_commands() {
            Ok(commands) => level.set_commands(commands),
            Err(err) => unreachable!("{err}"),
        }
        if let Some(access) = access {
            level.set_access(access);
        }
        Self { level, next_id: 0 }
    }

    fn open() -> Self {
        Self::new(Some(AccessList::default()))
    }

    fn join(&mut self, xuid: &str, name: &str) -> (PlayerId, Vec<(PlayerId, LevelEvent)>) {
        self.next_id += 1;
        let profile = PlayerProfile {
            name: name.to_owned(),
            uuid: u128::from(self.next_id).to_be_bytes(),
            xuid: xuid.to_owned(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        };
        let mut out = Vec::new();
        self.level.join(self.next_id, profile, &mut out);
        (self.next_id, out)
    }

    fn visit(&mut self, xuid: &str, name: &str) -> Option<Disconnect> {
        let (id, mut out) = self.join(xuid, name);
        self.level.leave(id, &mut Vec::new());
        match out.pop() {
            Some((kicked, LevelEvent::Kick(reason))) if kicked == id => Some(reason),
            _ => None,
        }
    }

    fn console(&mut self, line: &str) -> Vec<String> {
        let replies = self.level.run_console(line, &mut Vec::new());
        replies.iter().map(|reply| reply.in_english()).collect()
    }

    fn saved(&mut self) -> AccessList {
        let changed = self.level.take_changed_access();
        assert!(changed.is_some(), "the list did not change");
        let changed = changed.unwrap_or_default();
        assert_eq!(AccessList::parse(&changed.to_toml()), Ok(changed.clone()));
        changed
    }
}

fn player(xuid: Option<&str>, name: &str) -> ListedPlayer {
    ListedPlayer {
        xuid: xuid.map(str::to_owned),
        name: name.to_owned(),
    }
}

fn ban(xuid: Option<&str>, name: &str, reason: &str) -> BannedPlayer {
    BannedPlayer {
        player: player(xuid, name),
        reason: reason.to_owned(),
    }
}

fn banned(message: &str) -> Option<Disconnect> {
    Some(Disconnect::new(DISCONNECT_KICKED, message))
}

fn not_allowed() -> Option<Disconnect> {
    let message = "You are not on the allowlist";
    Some(Disconnect::new(DISCONNECT_NOT_ALLOWED, message))
}

#[test]
fn a_ban_disconnects_and_follows_the_account() {
    let mut door = Door::open();
    let (id, _) = door.join("25", "Ana Dos");
    let mut out = Vec::new();
    let line = "ban \"ana dos\" §cspam  ";
    let replies = door.level.run_console(line, &mut out);
    assert_eq!(replies[0].in_english(), "Banned player Ana Dos");
    let reason = Disconnect::new(DISCONNECT_KICKED, "You are banned: spam");
    assert_eq!(out, [(id, LevelEvent::Kick(reason))]);
    assert!(door.level.is_empty());
    assert_eq!(door.saved().banned, [ban(Some("25"), "Ana Dos", "spam")]);
    assert_eq!(door.visit("25", "Ana Dos"), banned("You are banned: spam"));
    assert_eq!(door.level.take_changed_access(), None);
    assert_eq!(door.visit("25", "Renamed"), banned("You are banned: spam"));
    assert_eq!(door.saved().banned, [ban(Some("25"), "Renamed", "spam")]);
    assert_eq!(door.visit("26", "Ana Dos"), None);
    assert_eq!(
        door.console("unban \"Ana Dos\""),
        ["Could not unban player Ana Dos"]
    );
    assert_eq!(door.console("unban renamed"), ["Unbanned player renamed"]);
    assert_eq!(door.saved(), AccessList::default());
    assert_eq!(door.visit("25", "Renamed"), None);
}

#[test]
fn a_player_that_left_is_banned_by_account() {
    let mut door = Door::open();
    assert_eq!(door.visit("25", "Ana"), None);
    door.console("ban Ana");
    assert_eq!(door.saved().banned, [ban(Some("25"), "Ana", "")]);
    assert_eq!(door.visit("25", "Other"), banned("You are banned"));
}

#[test]
fn a_name_never_seen_is_bound_to_the_first_account_that_brings_it() {
    let mut door = Door::open();
    assert_eq!(door.console("ban eva"), ["Banned player eva"]);
    assert_eq!(door.console("ban EVA"), ["Could not ban player eva"]);
    assert_eq!(
        door.console("allowlist add Eva"),
        ["Added eva to the allowlist"]
    );
    let saved = door.saved();
    assert_eq!(saved.banned, [ban(None, "eva", "")]);
    assert_eq!(saved.allowed, [player(None, "eva")]);
    assert_eq!(door.visit("25", "Eva"), banned("You are banned"));
    let saved = door.saved();
    assert_eq!(saved.banned, [ban(Some("25"), "Eva", "")]);
    assert_eq!(saved.allowed, [player(Some("25"), "Eva")]);
    assert_eq!(door.visit("26", "Eva"), None);
}

#[test]
fn an_account_known_twice_is_kept_once() {
    let mut door = Door::new(Some(AccessList {
        banned: vec![ban(Some("25"), "Old", "first"), ban(None, "New", "second")],
        ..AccessList::default()
    }));
    assert_eq!(door.visit("25", "New"), banned("You are banned: first"));
    assert_eq!(door.saved().banned, [ban(Some("25"), "New", "first")]);
}

#[test]
fn the_allowlist_admits_its_players_and_the_operators() {
    let mut door = Door::open();
    let (inside, _) = door.join("20", "Inside");
    door.join("21", "Boss");
    assert_eq!(door.console("allowlist on"), ["Turned on the allowlist"]);
    assert_eq!(door.level.len(), 2);
    door.level.leave(inside, &mut Vec::new());
    assert_eq!(door.visit("20", "Inside"), not_allowed());
    assert_eq!(
        door.console("allowlist add inside"),
        ["Added Inside to the allowlist"]
    );
    let saved = door.saved();
    assert!(saved.is_allowlist_enabled);
    assert_eq!(saved.allowed, [player(Some("20"), "Inside")]);
    assert_eq!(door.visit("20", "Changed"), None);
    let lines = door.console("allowlist list");
    assert_eq!(
        lines,
        [
            "There are 1 allowed players, and the allowlist is on",
            "Changed"
        ]
    );
    assert_eq!(
        door.console("allowlist remove changed"),
        ["Removed Changed from the allowlist"]
    );
    assert_eq!(door.visit("20", "Changed"), not_allowed());
    assert_eq!(
        door.console("allowlist remove Changed"),
        ["Could not remove Changed from the allowlist"]
    );
    door.console("allowlist off");
    assert_eq!(door.visit("20", "Changed"), None);

    let mut door = Door::new(Some(AccessList {
        operators: [("21".to_owned(), "Boss".to_owned())].into(),
        is_allowlist_enabled: true,
        ..AccessList::default()
    }));
    assert_eq!(door.visit("21", "Boss"), None);
    assert_eq!(door.visit("22", "Boss"), not_allowed());
}

#[test]
fn an_operator_must_lose_the_permission_before_a_ban() {
    let mut door = Door::new(Some(AccessList {
        operators: [("21".to_owned(), "Boss".to_owned())].into(),
        ..AccessList::default()
    }));
    let refused = ["Boss is an operator, use deop first"];
    assert_eq!(door.console("ban boss"), refused);
    door.join("21", "Boss");
    assert_eq!(door.console("ban Boss"), refused);
    assert_eq!(door.level.len(), 1);
    assert_eq!(door.level.take_changed_access(), None);
    door.console("deop boss");
    assert_eq!(door.console("ban Boss"), ["Banned player Boss"]);
}

#[test]
fn a_refused_visitor_never_displaces_a_session() {
    let mut door = Door::open();
    let (first, _) = door.join("25", "Ana");
    door.console("allowlist on");
    let (second, out) = door.join("25", "Ana");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, second);
    assert_eq!(door.level.len(), 1);
    door.level.leave(first, &mut Vec::new());
    assert!(door.level.is_empty());
}

#[test]
fn wrong_targets_names_and_reasons_are_refused() {
    let mut door = Door::open();
    let long_name = "x".repeat(65);
    let long_reason = "x".repeat(257);
    for (line, reply) in [
        (
            "ban @a".to_owned(),
            "Too many targets matched selector".to_owned(),
        ),
        (
            "ban @s".to_owned(),
            "No targets matched selector".to_owned(),
        ),
        (
            "allowlist add @a".to_owned(),
            "Too many targets matched selector".to_owned(),
        ),
        ("ban \"§a\"".to_owned(), "Could not ban player ".to_owned()),
        (
            format!("ban {long_name}"),
            format!("Could not ban player {long_name}"),
        ),
        (
            format!("allowlist add {long_name}"),
            format!("Could not add {long_name} to the allowlist"),
        ),
        (
            format!("ban Ana {long_reason}"),
            "Invalid message length".to_owned(),
        ),
        (
            "unban Ana".to_owned(),
            "Could not unban player Ana".to_owned(),
        ),
    ] {
        assert_eq!(door.console(&line), [reply]);
    }
    assert_eq!(door.level.take_changed_access(), None);
}

#[test]
fn nothing_is_decided_by_names_without_verified_accounts() {
    let mut door = Door::new(None);
    for line in [
        "ban Ana",
        "unban Ana",
        "banlist",
        "allowlist on",
        "allowlist add Ana",
    ] {
        assert_eq!(door.console(line), [NEEDS_ACCOUNTS], "{line}");
    }
    assert_eq!(door.visit("", "Ana"), None);
    assert_eq!(door.level.take_changed_access(), None);
}

#[test]
fn a_visitor_without_an_account_never_passes_the_allowlist() {
    let mut door = Door::open();
    door.console("allowlist add Ana");
    door.console("allowlist on");
    door.saved();
    assert_eq!(door.visit("", "Ana"), not_allowed());
    assert_eq!(door.level.take_changed_access(), None);
}

#[test]
fn lists_are_bounded() {
    let mut access = AccessList::default();
    for xuid in 1..=MAX_LISTED_PLAYERS {
        let name = format!("p{xuid}");
        access.banned.push(ban(Some(&xuid.to_string()), &name, "x"));
        access.allowed.push(player(None, &name));
    }
    let mut door = Door::new(Some(access));
    assert_eq!(door.console("ban New"), ["The list is full"]);
    assert_eq!(door.console("allowlist add New"), ["The list is full"]);
    let lines = door.console("banlist");
    assert_eq!(lines.len(), LISTED_PLAYERS_SHOWN + 2);
    assert_eq!(lines[0], "There are 10000 banned players");
    assert_eq!(lines[1], "p1: x");
    assert_eq!(lines.last().map(String::as_str), Some("and 9950 more"));
}

#[test]
fn only_the_latest_visitors_are_remembered() {
    let mut door = Door::open();
    for visitor in 1..=MAX_RECENT_PLAYERS + 1 {
        door.visit(&visitor.to_string(), &format!("p{visitor}"));
    }
    door.console("ban p1");
    door.console("ban p2");
    let expected = [ban(None, "p1", ""), ban(Some("2"), "p2", "")];
    assert_eq!(door.saved().banned, expected);
}

#[test]
fn a_player_still_online_is_banned_by_account_after_many_visitors() {
    let mut door = Door::open();
    let (ana, _) = door.join("9000000", "Ana");
    for visitor in 1..=MAX_RECENT_PLAYERS + 1 {
        door.visit(&visitor.to_string(), &format!("p{visitor}"));
    }
    let mut out = Vec::new();
    door.level.run_console("ban Ana", &mut out);
    assert_eq!(door.saved().banned, [ban(Some("9000000"), "Ana", "")]);
    let is_kicked =
        |(id, event): &(PlayerId, LevelEvent)| *id == ana && matches!(event, LevelEvent::Kick(_));
    assert!(out.iter().any(is_kicked));
}
