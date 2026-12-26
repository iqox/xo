use std::sync::Arc;

use xo_command::{
    Access, Argument, Command, CommandError, CommandSet, CommandSetError, Coordinate, Parameter,
    ParameterKind, Target,
};
use xo_protocol::CommandParameterType;

const MODES: ParameterKind = ParameterKind::Choice {
    name: "Mode",
    values: &["survival", "creative"],
};

fn command(name: &'static str, access: Access, overloads: Vec<Vec<Parameter>>) -> Command {
    Command {
        name,
        aliases: &[],
        description: "",
        access,
        overloads,
    }
}

fn commands() -> CommandSet {
    let mut mode = command(
        "gamemode",
        Access::Operator,
        vec![vec![
            Parameter::required("mode", MODES),
            Parameter::optional("player", ParameterKind::Player),
        ]],
    );
    mode.aliases = &["gm"];
    let set = CommandSet::new(vec![
        mode,
        command("list", Access::Player, vec![vec![]]),
        command(
            "tell",
            Access::Player,
            vec![vec![
                Parameter::required("player", ParameterKind::Player),
                Parameter::required("message", ParameterKind::Text),
            ]],
        ),
        command(
            "tp",
            Access::Operator,
            vec![
                vec![Parameter::required("to", ParameterKind::Position)],
                vec![
                    Parameter::required("player", ParameterKind::Player),
                    Parameter::required("to", ParameterKind::Position),
                ],
                vec![Parameter::required("player", ParameterKind::Player)],
            ],
        ),
        command(
            "give",
            Access::Operator,
            vec![vec![
                Parameter::required("item", ParameterKind::Item),
                Parameter::optional("amount", ParameterKind::Integer(1..=64)),
                Parameter::optional("tag", ParameterKind::Word),
            ]],
        ),
    ]);
    set.unwrap_or_default()
}

fn read(line: &str) -> Result<Vec<Argument>, CommandError> {
    commands()
        .parse(line, Access::Operator)
        .map(|call| call.arguments)
}

fn unexpected(before: &str, found: &str, after: &str) -> CommandError {
    CommandError::Unexpected {
        before: before.to_owned(),
        found: found.to_owned(),
        after: after.to_owned(),
    }
}

fn named(name: &str) -> Argument {
    Argument::Player(Target::Named(name.to_owned()))
}

fn at(values: [(f32, bool); 3]) -> Argument {
    Argument::Position(values.map(|(value, is_relative)| Coordinate { value, is_relative }))
}

#[test]
fn reads_typed_arguments() {
    let creative = || Argument::Choice("creative");
    for (line, expected) in [
        ("/gamemode creative", vec![creative()]),
        ("  gm   CREATIVE  ", vec![creative()]),
        (
            "/GameMode creative @s",
            vec![creative(), Argument::Player(Target::Caller)],
        ),
        (
            "/gm creative @a",
            vec![creative(), Argument::Player(Target::Everyone)],
        ),
        (
            "/gm creative \"El Nombre\"",
            vec![creative(), named("El Nombre")],
        ),
        ("/list", vec![]),
        (
            "/tell Ana  hola \"a  todos\" @a ",
            vec![
                named("Ana"),
                Argument::Text("hola \"a  todos\" @a".to_owned()),
            ],
        ),
        ("/tp Ana", vec![named("Ana")]),
        (
            "/tp 10 64 -3.25",
            vec![at([(10.5, false), (64.0, false), (-3.25, false)])],
        ),
        (
            "/tp Ana ~ ~5 ~-0.5",
            vec![named("Ana"), at([(0.0, true), (5.0, true), (-0.5, true)])],
        ),
        (
            "/give stone 64 \"a \\\"b\\\"\"",
            vec![
                Argument::Item("stone".to_owned()),
                Argument::Integer(64),
                Argument::Word("a \"b\"".to_owned()),
            ],
        ),
    ] {
        assert_eq!(read(line), Ok(expected), "{line}");
    }
}

#[test]
fn explains_what_it_cannot_read() {
    for (line, expected) in [
        ("/gamemode", unexpected("/gamemode", "", "")),
        ("/gamemode x", unexpected("/gamemode ", "x", "")),
        ("/gamemode creative @e", unexpected(" creative ", "@e", "")),
        (
            "/list now please, thanks",
            unexpected("/list ", "now", " please, t"),
        ),
        ("/tell Ana", unexpected("/tell Ana", "", "")),
        ("/tell \"Ana hola", unexpected("/tell ", "\"Ana hola", "")),
        ("/tell \"\" hola", unexpected("/tell ", "\"\"", " hola")),
        ("/tp Ana 1 2", unexpected("tp Ana 1 2", "", "")),
        ("/tp Ana 1 nan 2", unexpected("/tp Ana 1 ", "nan", " 2")),
        ("/tp Ana 1 inf 2", unexpected("/tp Ana 1 ", "inf", " 2")),
        ("/tp Ana 1 1e9 2", unexpected("/tp Ana 1 ", "1e9", " 2")),
        ("/give stone x", unexpected("ive stone ", "x", "")),
        ("/give stone 0", CommandError::TooSmall { value: 0, min: 1 }),
        (
            "/give stone 65",
            CommandError::TooBig { value: 65, max: 64 },
        ),
        ("/nope", CommandError::Unknown("nope".to_owned())),
        ("/", CommandError::Unknown(String::new())),
        ("", CommandError::Unknown(String::new())),
        ("/ñandú 你好", CommandError::Unknown("ñandú".to_owned())),
    ] {
        assert_eq!(read(line), Err(expected), "{line}");
    }
    assert_eq!(
        read("/gm ñññññññññññññ creative 你好你好你好你好你好你好"),
        Err(unexpected("/gm ", "ñññññññññññññ", " creative "))
    );
}

#[test]
fn hides_what_the_caller_may_not_use() {
    let commands = commands();
    assert_eq!(
        commands.parse("/gamemode creative", Access::Player),
        Err(CommandError::Unknown("gamemode".to_owned()))
    );
    assert!(commands.parse("/list", Access::Player).is_ok());
    let items: Arc<[String]> = ["stone".to_owned()].into();
    let names = |access| -> Vec<String> {
        let available = commands.available(access, &items);
        available.into_iter().map(|command| command.name).collect()
    };
    assert_eq!(names(Access::Player), ["list", "tell"]);
    assert_eq!(
        names(Access::Operator),
        ["gamemode", "list", "tell", "tp", "give"]
    );
    let available = commands.available(Access::Operator, &items);
    let give = &available[4].overloads[0];
    assert_eq!(
        give[0].kind,
        CommandParameterType::Suggested {
            name: "Item".to_owned(),
            values: items,
        }
    );
    assert!(!give[0].is_optional && give[1].is_optional);
    assert_eq!(
        commands
            .commands(Access::Operator)
            .next()
            .map(Command::usages),
        Some(vec![
            "/gamemode <mode: survival|creative> [player: target]".to_owned()
        ])
    );
}

#[test]
fn refuses_definitions_that_cannot_work() {
    let word = |is_optional| Parameter {
        name: "word",
        kind: ParameterKind::Word,
        is_optional,
    };
    let text = Parameter::required("text", ParameterKind::Text);
    let choice = |values| {
        let kind = ParameterKind::Choice {
            name: "State",
            values,
        };
        Parameter::required("state", kind)
    };
    let one = |name| command(name, Access::Player, vec![vec![]]);
    let with = |overload| vec![command("a", Access::Player, vec![overload])];
    let misplaced = |parameter| CommandSetError::MisplacedParameter {
        command: "a",
        parameter,
    };
    for (commands, expected) in [
        (vec![one("a"), one("a")], CommandSetError::RepeatedName("a")),
        (vec![one("A")], CommandSetError::InvalidName("A")),
        (vec![one("")], CommandSetError::InvalidName("")),
        (with(vec![word(true), word(false)]), misplaced("word")),
        (with(vec![text, word(false)]), misplaced("text")),
        (
            with(vec![choice(&["on", "off"]), choice(&["red"])]),
            CommandSetError::RepeatedChoice("State"),
        ),
    ] {
        assert_eq!(CommandSet::new(commands), Err(expected));
    }
}

#[test]
fn a_command_without_parameters_is_called_alone() {
    let hub = Command::new("hub", "Goes back").aliases(&["lobby"]);
    let set = CommandSet::new(vec![hub]).unwrap();
    assert!(set.parse("lobby", Access::Player).is_ok());
    assert!(set.parse("hub now", Access::Player).is_err());
}
