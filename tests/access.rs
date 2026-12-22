use std::collections::BTreeMap;

use xo_config::AccessList;

fn list(operators: &[(&str, &str)]) -> AccessList {
    let operators = operators.iter();
    AccessList {
        operators: operators
            .map(|(xuid, name)| ((*xuid).to_owned(), (*name).to_owned()))
            .collect::<BTreeMap<String, String>>(),
    }
}

#[test]
fn what_is_written_is_read_back() {
    for access in [
        list(&[]),
        list(&[("2535400000000001", "pqtic")]),
        list(&[
            ("2535400000000001", "Luis Dos"),
            ("2535400000000002", "a\"b\\n#[]"),
            ("18446744073709551615", "Ñandú 你好"),
        ]),
    ] {
        assert_eq!(AccessList::parse(&access.to_toml()), Ok(access));
    }
    assert_eq!(AccessList::parse(""), Ok(list(&[])));
}

#[test]
fn a_damaged_file_is_refused() {
    let entry =
        |xuid: &str, name: &str| format!("[[operators]]\nxuid = \"{xuid}\"\nname = \"{name}\"\n");
    let repeated = entry("25", "a") + &entry("25", "b");
    for (source, reason) in [
        (entry("", "a"), "is not the number of an Xbox account"),
        (entry("0", "a"), "is not the number of an Xbox account"),
        (entry("-5", "a"), "is not the number of an Xbox account"),
        (entry("+5", "a"), "is not the number of an Xbox account"),
        (entry("18446744073709551616", "a"), "is not the number"),
        (entry("25", ""), "`operators.name` has 0 characters"),
        (entry("25", "a\\nb"), "control character"),
        (repeated, "the operator with XUID 25 is written twice"),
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
