use xo_config::{AccessList, BannedPlayer, ListedPlayer, MAX_LISTED_PLAYERS};

fn player(xuid: Option<&str>, name: &str) -> ListedPlayer {
    ListedPlayer {
        xuid: xuid.map(str::to_owned),
        name: name.to_owned(),
    }
}

fn operators(operators: &[(&str, &str)]) -> AccessList {
    let operators = operators.iter();
    AccessList {
        operators: operators
            .map(|(xuid, name)| ((*xuid).to_owned(), (*name).to_owned()))
            .collect(),
        ..AccessList::default()
    }
}

#[test]
fn what_is_written_is_read_back() {
    let ban = |player, reason: &str| BannedPlayer {
        player,
        reason: reason.to_owned(),
    };
    for access in [
        AccessList::default(),
        operators(&[("2535400000000001", "pqtic")]),
        operators(&[
            ("2535400000000001", "Luis Dos"),
            ("2535400000000002", "a\"b\\n#[]"),
            ("18446744073709551615", "Ñandú 你好"),
        ]),
        AccessList {
            banned: vec![
                ban(player(Some("25"), "Ana"), "dijo \"no\" \\o/"),
                ban(player(None, "Eva"), ""),
                ban(player(Some("26"), "Eva"), "x"),
            ],
            allowed: vec![player(None, "Ana"), player(Some("25"), "Ana")],
            is_allowlist_enabled: true,
            ..operators(&[("27", "Luis")])
        },
    ] {
        assert_eq!(AccessList::parse(&access.to_toml()), Ok(access));
    }
    assert_eq!(AccessList::parse(""), Ok(AccessList::default()));
}

#[test]
fn full_lists_are_read_back_and_no_more_is_accepted() {
    let longest = "\\".repeat(64);
    let mut access = AccessList::default();
    for xuid in 1..=MAX_LISTED_PLAYERS {
        access.banned.push(BannedPlayer {
            player: player(Some(&xuid.to_string()), &longest),
            reason: "\u{1f600}".repeat(256),
        });
    }
    let source = access.to_toml();
    assert!(source.len() < 32 * 1024 * 1024);
    assert_eq!(AccessList::parse(&source).as_ref(), Ok(&access));
    let source = source + "\n[[banned]]\nname = \"one more\"\n";
    let refused = AccessList::parse(&source).map_err(|err| err.to_string());
    let reason = "`banned` has more than 10000 players";
    assert_eq!(refused, Err(reason.to_owned()));
}

#[test]
fn a_damaged_file_is_refused() {
    let entry =
        |xuid: &str, name: &str| format!("[[operators]]\nxuid = \"{xuid}\"\nname = \"{name}\"\n");
    let repeated = entry("25", "a") + &entry("25", "b");
    for (source, reason) in [
        (entry("", "a"), "is not the number of an Xbox account"),
        (entry("-5", "a"), "is not the number of an Xbox account"),
        (entry("+5", "a"), "is not the number of an Xbox account"),
        (entry("18446744073709551616", "a"), "is not the number"),
        (entry("25", ""), "`operators.name` has 0 characters"),
        (entry("25", "a\\nb"), "control character"),
        (
            repeated,
            "the player with XUID 25 is written twice in `operators`",
        ),
        (
            "[[banned]]\nname = \"Ana\"\n[[banned]]\nname = \"ana\"".to_owned(),
            "the player with name ana is written twice in `banned`",
        ),
        (
            format!("[[banned]]\nname = \"a\"\nreason = \"{}\"", "x".repeat(257)),
            "`banned.reason` has 257 characters",
        ),
        (
            "[[allowed]]\nname = \"\"".to_owned(),
            "`allowed.name` has 0",
        ),
        (
            "[[allowed]]\nxuid = \"x\"\nname = \"a\"".to_owned(),
            "is not the number of an Xbox account",
        ),
        ("allowlist_enabled = 1".to_owned(), "invalid type"),
        ("[[operator]]\nxuid = \"25\"".to_owned(), "unknown field"),
        ("[[operators]]\nxuid = \"25\"".to_owned(), "missing field"),
        (
            "[[operators]]\nxuid = 25\nname = \"a\"".to_owned(),
            "invalid type",
        ),
        ("[[operators]]\nxuid = \"2".to_owned(), "line 2"),
    ] {
        match AccessList::parse(&source) {
            Ok(access) => unreachable!("{source}: {access:?}"),
            Err(err) => assert!(err.to_string().contains(reason), "{source}: {err}"),
        }
    }
}
