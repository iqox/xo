pub use xo_contract::Steering;
use xo_contract::{BotData, BotSkin, Question, Reply};

use crate::player::Player;
use crate::wire::ask;
use crate::world::Position;

const SKIN_SIDE: usize = 64;
const SKIN_BYTES: usize = SKIN_SIDE * SKIN_SIDE * 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Bot(BotData);

impl Bot {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(BotData {
            name: name.into(),
            name_tag: None,
            skin: BotSkin::Default,
            position: None,
            yaw: 0.0,
            delay: 0,
        })
    }

    #[must_use]
    pub fn name_tag(mut self, text: impl Into<String>) -> Self {
        self.0.name_tag = Some(text.into());
        self
    }

    #[must_use]
    pub fn skin(self, pixels: &[u8]) -> Self {
        self.with_skin(pixels, false)
    }

    #[must_use]
    pub fn slim_skin(self, pixels: &[u8]) -> Self {
        self.with_skin(pixels, true)
    }

    fn with_skin(mut self, pixels: &[u8], slim: bool) -> Self {
        self.0.skin = if pixels.len() == SKIN_BYTES {
            BotSkin::Pixels {
                pixels: pixels.to_vec(),
                slim,
            }
        } else {
            BotSkin::Invalid
        };
        self
    }

    #[must_use]
    pub fn at(mut self, position: impl Into<Position>) -> Self {
        let Position { x, y, z } = position.into();
        self.0.position = Some([x, y, z]);
        self
    }

    #[must_use]
    pub fn facing(mut self, yaw: f32) -> Self {
        self.0.yaw = yaw;
        self
    }

    #[must_use]
    pub fn delay(mut self, ticks: u32) -> Self {
        self.0.delay = ticks;
        self
    }

    pub fn spawn(self) -> Option<Player> {
        match ask(Question::SpawnBot(self.0)) {
            Reply::Player(player) => Some(Player(player)),
            _ => None,
        }
    }
}
