use crate::access::MAX_LISTED_PLAYERS;

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ConfigError {
    #[error("{0}")]
    Syntax(#[from] toml::de::Error),
    #[error("`{option}` is {value}, but it must be from {min} to {max}")]
    OutOfRange {
        option: &'static str,
        value: i64,
        min: i64,
        max: i64,
    },
    #[error("`{option}` has {length} characters, but it must have from {min} to {max}")]
    WrongLength {
        option: &'static str,
        length: usize,
        min: usize,
        max: usize,
    },
    #[error("`{0}` contains a line break or another control character")]
    ControlCharacter(&'static str),
    #[error("`world.file` is empty")]
    NoWorldFile,
    #[error(
        "`world.game_mode` is \"{0}\", but it must be \"creative\", \"survival\", \"adventure\", or \"spectator\""
    )]
    UnknownGameMode(String),
    #[error(
        "\"{0}\" is not a world name, which has from 1 to 32 lowercase letters, digits, `-`, or `_`"
    )]
    InvalidWorldName(String),
    #[error("the world \"{0}\" is written twice")]
    RepeatedWorld(String),
    #[error("the world \"main\" is the one in `[world]`, choose another name in `[[worlds]]`")]
    MainWorldName,
    #[error("the module \"{0}\" is written twice in the same world")]
    RepeatedModule(String),
    #[error("the XUID \"{0}\" is not the number of an Xbox account")]
    InvalidXuid(String),
    #[error("the player with {player} is written twice in `{list}`")]
    RepeatedPlayer { list: &'static str, player: String },
    #[error("`{0}` has more than {MAX_LISTED_PLAYERS} players")]
    TooManyPlayers(&'static str),
}
