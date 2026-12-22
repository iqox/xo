use bytes::BytesMut;
use xo_protocol::{
    AuthoredText, AvailableCommand, CommandMessage, CommandOrigin, CommandOutput, CommandParameter,
    CommandParameterType, CommandRequest, GameMode, GamePacket, ProtocolError, Text,
};

const UUID: [u8; 16] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];

fn encoded(packet: &GamePacket) -> String {
    let mut out = BytesMut::new();
    assert_eq!(packet.encode(&mut out), Ok(()));
    out.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decoded(hex: &str) -> Result<GamePacket, ProtocolError> {
    let pairs = (0..hex.len()).step_by(2).filter_map(|i| hex.get(i..i + 2));
    let bytes: Vec<u8> = pairs
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect();
    GamePacket::decode(&bytes)
}

fn authored() -> AuthoredText {
    AuthoredText {
        name: "Ana".to_owned(),
        xuid: "42".to_owned(),
        message: "hola".to_owned(),
    }
}

fn origin() -> CommandOrigin {
    CommandOrigin {
        kind: "player".to_owned(),
        uuid: UUID,
        request_id: "r1".to_owned(),
        player_id: 7,
    }
}

#[test]
fn texts_match_gophertunnel() {
    let joined = Text::Translation {
        key: "multiplayer.player.joined",
        parameters: vec!["Ana".to_owned()],
    };
    for (text, expected) in [
        (
            Text::Chat(authored()),
            "0900010103416e6104686f6c610234320000",
        ),
        (
            Text::Whisper(authored()),
            "0900010703416e6104686f6c610234320000",
        ),
        (Text::System("hola".to_owned()), "0900000604686f6c61000000"),
        (
            joined,
            "09010202196d756c7469706c617965722e706c617965722e6a6f696e65640103416e6100000000",
        ),
    ] {
        assert_eq!(encoded(&GamePacket::Text(text)), expected);
    }
}

#[test]
fn client_texts_are_read_and_bounded() {
    let chat = Ok(GamePacket::Text(Text::Chat(authored())));
    assert_eq!(decoded("0900010103416e6104686f6c610234320000"), chat);
    assert_eq!(decoded("0900010103416e6104686f6c610234320170010168"), chat);
    let system = GamePacket::Text(Text::System("hola".to_owned()));
    assert_eq!(decoded("0900000604686f6c61000000"), Ok(system));
    for (layout, kind) in [(0, 1), (1, 0), (2, 2), (1, 12), (3, 1)] {
        assert_eq!(
            decoded(&format!("0900{layout:02x}{kind:02x}0000000000")),
            Err(ProtocolError::UnexpectedTextType { layout, kind })
        );
    }
    let long = format!("0900010100{}{}000000", "8120", "61".repeat(4_097));
    assert!(decoded(&long).is_err());
    assert!(decoded("0900010103416e6104686f6c61023432000000").is_err());
}

#[test]
fn command_requests_are_read() {
    let hex = "4d052f6c69737406706c617965727766554433221100ffeeddccbbaa9988027231070000000000000000066c6174657374";
    let request = CommandRequest {
        line: "/list".to_owned(),
        origin: origin(),
        is_internal: false,
    };
    assert_eq!(
        decoded(hex),
        Ok(GamePacket::CommandRequest(Box::new(request.clone())))
    );
    for end in (4..hex.len()).step_by(2) {
        assert!(decoded(&hex[..end]).is_err());
    }
    let mut out = BytesMut::new();
    let packet = GamePacket::CommandRequest(Box::new(request));
    assert!(packet.encode(&mut out).is_err());
}

#[test]
fn command_answers_match_gophertunnel() {
    let output = CommandOutput {
        origin: origin(),
        messages: vec![CommandMessage {
            is_success: true,
            text: "commands.x".to_owned(),
            parameters: vec!["a".to_owned(), "b".to_owned()],
        }],
    };
    assert_eq!(
        encoded(&GamePacket::CommandOutput(Box::new(output))),
        "4f06706c617965727766554433221100ffeeddccbbaa9988027231070000000000000009616c6c6f757470757401000000010a636f6d6d616e64732e780102016101620000"
    );
    assert_eq!(
        encoded(&GamePacket::SetPlayerGameType(GameMode::Creative)),
        "3e02"
    );
}

fn command(kinds: Vec<(&str, CommandParameterType, bool)>, aliases: &[&str]) -> GamePacket {
    let parameters = kinds
        .into_iter()
        .map(|(name, kind, is_optional)| CommandParameter {
            name: name.to_owned(),
            kind,
            is_optional,
        });
    GamePacket::AvailableCommands(vec![AvailableCommand {
        name: "time".to_owned(),
        aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
        description: "d".to_owned(),
        overloads: vec![parameters.collect()],
    }])
}

#[test]
fn available_commands_match_gophertunnel() {
    let time = CommandParameterType::OneOf {
        name: "Time".to_owned(),
        values: vec!["day".to_owned(), "night".to_owned()],
    };
    let integer = CommandParameterType::Integer;
    assert_eq!(
        encoded(&command(
            vec![("value", time, false), ("amount", integer, true)],
            &[]
        )),
        "4c0203646179056e696768740000010454696d6502000000000100000000010474696d650164000003616e79ffffffff000100020576616c756500003000000006616d6f756e740100100001000000"
    );
}

#[test]
fn suggested_values_and_aliases_share_their_lists() {
    let item = || CommandParameterType::Suggested {
        name: "Item".to_owned(),
        values: ["stone".to_owned()].into(),
    };
    assert_eq!(
        encoded(&command(
            vec![("a", item(), false), ("b", item(), false)],
            &["t"]
        )),
        concat!(
            "4c",
            "02",
            "0174",
            "0474696d65",
            "0000",
            "01",
            "0b74696d65416c6961736573",
            "02",
            "00000000",
            "01000000",
            "00",
            "01",
            "0474696d65",
            "0164",
            "0000",
            "03616e79",
            "00000000",
            "00",
            "01",
            "00",
            "02",
            "0161",
            "00001004",
            "00",
            "00",
            "0162",
            "00001004",
            "00",
            "00",
            "01",
            "044974656d",
            "01",
            "0573746f6e65",
            "00"
        )
    );
}
