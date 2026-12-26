#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde::{Deserialize, Serialize, de::DeserializeOwned};

pub const EXPORT_PREFIX: &str = "xo1:";
pub const EVENT: &str = "event:";
pub const COMMAND: &str = "command:";
pub const OPTIONS: &str = "options";
pub const WIRE: &str = "/xo";
pub const MAX_MESSAGE_BYTES: usize = 65_536;

pub type PlayerNumber = u64;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BlockAt {
    pub position: [i32; 3],
    pub name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Mode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TitleText {
    pub text: String,
    pub subtitle: String,
    pub times: [u16; 3],
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ItemData {
    pub name: String,
    pub count: u16,
    pub display_name: Option<String>,
    pub unbreakable: bool,
    pub enchantments: Vec<(String, u8)>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MenuButton {
    pub text: String,
    pub image: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MenuData {
    pub menu: u32,
    pub title: String,
    pub text: String,
    pub buttons: Vec<MenuButton>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DataOwner {
    Player(PlayerNumber),
    Server,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DataKind {
    Number,
    Bool,
    Text,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DataValue {
    Number(i64),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DataAction {
    Get(DataKind),
    Add(i64),
    Take(u32),
    Set(DataValue),
    Remove,
    Top(u8),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DataOrder {
    pub request: u32,
    pub owner: DataOwner,
    pub key: String,
    pub is_ranked: bool,
    pub action: DataAction,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DataPlace {
    pub name: String,
    pub value: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DataAnswer {
    Done,
    Number(i64),
    Bool(bool),
    Text(String),
    Top(Vec<DataPlace>),
    Failed,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Happening {
    Event(Event),
    Command {
        caller: Option<PlayerNumber>,
        arguments: Vec<Value>,
    },
    Describe,
    Due(u32),
    Menu {
        menu: u32,
        player: PlayerNumber,
        button: Option<u32>,
    },
    Data {
        request: u32,
        answer: DataAnswer,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Event {
    Start,
    Join {
        player: PlayerNumber,
    },
    Leave {
        player: PlayerNumber,
        name: String,
    },
    Chat {
        player: PlayerNumber,
        message: String,
    },
    BreakBlock {
        player: PlayerNumber,
        block: BlockAt,
    },
    PlaceBlock {
        player: PlayerNumber,
        block: BlockAt,
    },
    ClickBlock {
        player: PlayerNumber,
        block: BlockAt,
    },
    DropItem {
        player: PlayerNumber,
        item: String,
    },
    Hurt {
        player: PlayerNumber,
        attacker: Option<PlayerNumber>,
        amount: f32,
    },
    Moved {
        player: PlayerNumber,
        position: [f32; 3],
    },
    Death {
        player: PlayerNumber,
        killer: Option<PlayerNumber>,
    },
    Respawn {
        player: PlayerNumber,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Value {
    Integer(i32),
    Decimal(f32),
    Player(PlayerNumber),
    Text(String),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Kind {
    Integer { min: i32, max: i32 },
    Decimal,
    Player,
    Word,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Parameter {
    pub name: String,
    pub kind: Kind,
    pub is_optional: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Blueprint {
    pub description: String,
    pub for_operators: bool,
    pub parameters: Vec<Parameter>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum OptionValue {
    Bool(bool),
    U8(u8),
    U16(u16),
    U32(u32),
    I32(i32),
    F32(f32),
    Text(String),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct OptionEntry {
    pub name: String,
    pub comment: String,
    pub default: OptionValue,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Ask {
    Order(Order),
    Question(Question),
    Verdict(Verdict),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Verdict {
    Allow,
    Deny(String),
    Say(String),
    Fail(String),
    Blueprint(Blueprint),
    AllowWithoutDrops,
    Options(Vec<OptionEntry>),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Order {
    Message(PlayerNumber, String),
    Broadcast(String),
    Heal(PlayerNumber, f32),
    Teleport(PlayerNumber, [f32; 3]),
    Give(PlayerNumber, ItemData),
    SetBlock([i32; 3], String),
    Wake { timer: u32, ticks: u32 },
    Title(PlayerNumber, TitleText),
    ActionBar(PlayerNumber, String),
    Sidebar(PlayerNumber, String, Vec<String>),
    HideSidebar(PlayerNumber),
    Sound(PlayerNumber, String),
    SetGameMode(PlayerNumber, Mode),
    KeepState(PlayerNumber),
    RestoreState(PlayerNumber),
    SetItem(PlayerNumber, u8, Option<ItemData>),
    Hold(PlayerNumber, u8),
    ClearItems(PlayerNumber),
    Fill([i32; 3], [i32; 3], String),
    Menu(PlayerNumber, MenuData),
    Sleep(u32),
    Data(DataOrder),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Question {
    Players,
    Name(PlayerNumber),
    Position(PlayerNumber),
    Health(PlayerNumber),
    Block([i32; 3]),
    World,
    GameMode(PlayerNumber),
    HeldItem(PlayerNumber),
    IsMainWorld,
    Options,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Reply {
    Nothing,
    Players(Vec<PlayerNumber>),
    Text(String),
    Position([f32; 3]),
    Number(f32),
    GameMode(Mode),
    Item(ItemData),
    Bool(bool),
    Options(Vec<(String, OptionValue)>),
}

pub fn write<T: Serialize>(message: &T) -> Option<Vec<u8>> {
    postcard::to_stdvec(message)
        .ok()
        .filter(|bytes| bytes.len() <= MAX_MESSAGE_BYTES)
}

pub fn read<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let (message, rest) = postcard::take_from_bytes(bytes).ok()?;
    rest.is_empty().then_some(message)
}
