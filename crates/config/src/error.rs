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
    #[error(
        "`server.listen_address` is \"{0}\", but it must be an IPv4 or IPv6 address, not a name"
    )]
    InvalidListenAddress(String),
    #[error(
        "`server.public_address` is \"{0}\", but it must be an IPv4 or IPv6 address, not a name"
    )]
    InvalidPublicAddress(String),
    #[error(
        "`server.peer_ports` is \"{0}\", but it must be a range of ports from 1 to 65535, like \"20000-20099\""
    )]
    InvalidPeerPorts(String),
    #[error(
        "`server.peer_ports` starts at {start} and ends at {end}, but the first port must not be after the last"
    )]
    PeerPortsOrder { start: u16, end: u16 },
    #[error("`server.peer_ports` has {count} ports, but it can have at most {max}")]
    TooManyPeerPorts { count: usize, max: usize },
    #[error("`server.peer_ports` must not contain `server.port` ({0})")]
    PeerPortsContainServerPort(u16),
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
    #[error("the XUID \"{0}\" is not the number of an Xbox account")]
    InvalidXuid(String),
    #[error("the player with {player} is written twice in `{list}`")]
    RepeatedPlayer { list: &'static str, player: String },
    #[error("`{0}` has more than {MAX_LISTED_PLAYERS} players")]
    TooManyPlayers(&'static str),
}
