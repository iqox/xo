#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize, Serializer, de::DeserializeOwned};

pub const EXPORT_PREFIX: &str = "xo1:";
pub const EVENT: &str = "event:";
pub const COMMAND: &str = "command:";
pub const OPTIONS: &str = "options";
pub const PACK: &str = "xo1:pack";
pub const WIRE: &str = "/xo";
pub const MAX_MESSAGE_BYTES: usize = 65_536;
pub const MAX_BLOCK_POSITIONS: usize = 64;

pub type PlayerNumber = u64;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Feature {
    Combat,
    Projectiles,
    Hunger,
    Hazards,
    Meals,
    Experience,
    Crafting,
    Furnaces,
    Enchanting,
    Anvils,
    Liquids,
    Gravity,
    Plants,
    Beds,
    Frames,
    Paintings,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum BlockValue {
    Flag(bool),
    Number(i32),
    Text(String),
}

impl From<bool> for BlockValue {
    fn from(value: bool) -> Self {
        Self::Flag(value)
    }
}

impl From<i32> for BlockValue {
    fn from(value: i32) -> Self {
        Self::Number(value)
    }
}

impl From<&str> for BlockValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for BlockValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&String> for BlockValue {
    fn from(value: &String) -> Self {
        Self::Text(value.clone())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomItemData {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub max_stack: u8,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct BlockLookData {
    pub light: Option<u8>,
    pub texture: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct CustomBlockData {
    pub id: String,
    pub name: String,
    pub look: BlockLookData,
    pub seconds_to_break: f32,
    pub properties: Vec<(String, Vec<BlockValue>)>,
    pub looks: Vec<(String, BlockValue, BlockLookData)>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BlockAt {
    pub position: [i32; 3],
    pub name: String,
    pub positions: Vec<[i32; 3]>,
    pub properties: BTreeMap<String, BlockValue>,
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

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ProjectileData {
    pub kind: String,
    pub gravity: f32,
    pub drag: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct CombatRules {
    pub delay: Option<u32>,
    pub push: Option<[f32; 2]>,
    pub reach: Option<f32>,
    pub has_fall_damage: Option<bool>,
    pub falls: Option<[f32; 2]>,
    pub keeps_items: Option<bool>,
    pub respawns_at_once: Option<bool>,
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum BotSkin {
    Default,
    Invalid,
    Pixels {
        #[serde(serialize_with = "at_once")]
        pixels: Vec<u8>,
        slim: bool,
    },
}

fn at_once<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bytes(bytes)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BotData {
    pub name: String,
    pub name_tag: Option<String>,
    pub skin: BotSkin,
    pub position: Option<[f32; 3]>,
    pub yaw: f32,
    pub delay: u32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Steering {
    pub forward: f32,
    pub sideways: f32,
    pub jump: bool,
    pub sprint: bool,
    pub sneak: bool,
    pub pitch: f32,
    pub yaw: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct AllowChanges {
    pub without_drops: bool,
    pub damage: Option<f32>,
    pub without_critical: bool,
    pub keep_items: bool,
    pub respawn_at: Option<[f32; 3]>,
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
    UseItem {
        player: PlayerNumber,
        item: String,
    },
    ReleaseItem {
        player: PlayerNumber,
        item: String,
        ticks: u32,
    },
    Consume {
        player: PlayerNumber,
        item: String,
    },
    ClickPlayer {
        player: PlayerNumber,
        other: PlayerNumber,
    },
    ProjectileHit {
        projectile: String,
        thrower: Option<PlayerNumber>,
        player: Option<PlayerNumber>,
        block: Option<BlockAt>,
        position: [f32; 3],
        velocity: [f32; 3],
    },
    Prepare,
    Tick,
    Swing {
        player: PlayerNumber,
    },
    WasHurt {
        player: PlayerNumber,
        attacker: Option<PlayerNumber>,
        amount: f32,
    },
    Dying {
        player: PlayerNumber,
        killer: Option<PlayerNumber>,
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
    AllowWith(AllowChanges),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Order {
    Message(PlayerNumber, String),
    Broadcast(String),
    Heal(PlayerNumber, f32),
    Teleport(PlayerNumber, [f32; 3]),
    Give(PlayerNumber, ItemData),
    SetBlock([i32; 3], String, BTreeMap<String, BlockValue>),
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
    SetArmour(PlayerNumber, u8, Option<ItemData>),
    AddEffect(PlayerNumber, String, u8, u32),
    ClearEffects(PlayerNumber),
    SetFood(PlayerNumber, u8),
    Push(PlayerNumber, [f32; 3]),
    Hurt(PlayerNumber, f32),
    CoolDown(PlayerNumber, String, u32),
    Throw(PlayerNumber, ProjectileData, f32),
    SetScore(PlayerNumber, i32),
    Explode([f32; 3], f32),
    ShowHealthBelowNames(String),
    ShowScoresInList(String),
    SetCombat(Option<CombatRules>),
    TurnOff(Feature),
    AddItem(CustomItemData),
    AddBlock(CustomBlockData),
    Steer(PlayerNumber, Steering),
    Swing(PlayerNumber),
    RemoveBot(PlayerNumber),
    PauseHunger(PlayerNumber, bool),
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
    TakeItem(PlayerNumber, String, u32),
    CountItem(PlayerNumber, String),
    IsCoolingDown(PlayerNumber, String),
    LookDirection(PlayerNumber),
    SpawnBot(BotData),
    IsBot(PlayerNumber),
    Rotation(PlayerNumber),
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
    Count(u32),
    Direction([f32; 3]),
    Block(BlockAt),
    Player(PlayerNumber),
    Rotation([f32; 2]),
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
