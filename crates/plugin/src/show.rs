use xo_contract::{Mode, TitleText};

pub(crate) const MAX_SIDEBAR_LINES: usize = 15;
const DEFAULT_TIMES: [u16; 3] = [10, 70, 20];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Title(TitleText);

impl Title {
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(TitleText {
            text: text.into(),
            subtitle: String::new(),
            times: DEFAULT_TIMES,
        })
    }

    #[must_use]
    pub fn subtitle(mut self, text: impl Into<String>) -> Self {
        self.0.subtitle = text.into();
        self
    }

    #[must_use]
    pub fn times(mut self, fade_in: u16, stay: u16, fade_out: u16) -> Self {
        self.0.times = [fade_in, stay, fade_out];
        self
    }

    pub(crate) fn wire(&self) -> TitleText {
        self.0.clone()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl From<GameMode> for Mode {
    fn from(mode: GameMode) -> Self {
        match mode {
            GameMode::Survival => Self::Survival,
            GameMode::Creative => Self::Creative,
            GameMode::Adventure => Self::Adventure,
            GameMode::Spectator => Self::Spectator,
        }
    }
}

impl From<Mode> for GameMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Survival => Self::Survival,
            Mode::Creative => Self::Creative,
            Mode::Adventure => Self::Adventure,
            Mode::Spectator => Self::Spectator,
        }
    }
}
