use xo_contract::{Order, PlayerNumber, Question, Reply};

use crate::wire::{ask, order};
use crate::world::Position;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Player(pub(crate) PlayerNumber);

#[must_use]
pub fn players() -> Vec<Player> {
    match ask(Question::Players) {
        Reply::Players(players) => players.into_iter().map(Player).collect(),
        _ => Vec::new(),
    }
}

impl Player {
    pub fn message(self, text: impl Into<String>) {
        order(Order::Message(self.0, text.into()));
    }

    pub fn heal(self, amount: impl Into<f64>) {
        order(Order::Heal(self.0, amount.into() as f32));
    }

    pub fn teleport(self, place: impl Into<Position>) {
        let Position { x, y, z } = place.into();
        order(Order::Teleport(self.0, [x, y, z]));
    }

    pub fn give(self, item: impl Into<String>, count: u16) {
        order(Order::Give(self.0, item.into(), count));
    }

    #[must_use]
    pub fn name(self) -> String {
        match ask(Question::Name(self.0)) {
            Reply::Text(name) => name,
            _ => String::new(),
        }
    }

    #[must_use]
    pub fn is_here(self) -> bool {
        self.position().is_some()
    }

    #[must_use]
    pub fn position(self) -> Option<Position> {
        match ask(Question::Position(self.0)) {
            Reply::Position(place) => Some(place.into()),
            _ => None,
        }
    }

    #[must_use]
    pub fn health(self) -> f32 {
        match ask(Question::Health(self.0)) {
            Reply::Number(health) => health,
            _ => 0.0,
        }
    }
}
