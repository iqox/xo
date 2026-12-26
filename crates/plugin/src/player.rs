use xo_contract::{Order, PlayerNumber, Question, Reply};

use crate::bot::Steering;
use crate::combat::{Armour, Effect, Projectile};
use crate::item::{Item, SlotItem};
use crate::menu::{self, Menu};
use crate::show::{GameMode, MAX_SIDEBAR_LINES, Title};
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

    pub fn title(self, text: impl Into<String>) {
        self.show_title(&Title::new(text));
    }

    pub fn show_title(self, title: &Title) {
        order(Order::Title(self.0, title.wire()));
    }

    pub fn action_bar(self, text: impl Into<String>) {
        order(Order::ActionBar(self.0, text.into()));
    }

    pub fn sidebar<T: AsRef<str>>(
        self,
        title: impl Into<String>,
        lines: impl IntoIterator<Item = T>,
    ) {
        let lines = lines
            .into_iter()
            .take(MAX_SIDEBAR_LINES)
            .map(|line| line.as_ref().to_owned())
            .collect();
        order(Order::Sidebar(self.0, title.into(), lines));
    }

    pub fn hide_sidebar(self) {
        order(Order::HideSidebar(self.0));
    }

    pub fn show_menu(self, menu: Menu) {
        menu::show(self, menu);
    }

    pub fn sound(self, name: impl Into<String>) {
        order(Order::Sound(self.0, name.into()));
    }

    pub fn set_game_mode(self, mode: GameMode) {
        order(Order::SetGameMode(self.0, mode.into()));
    }

    #[must_use]
    pub fn game_mode(self) -> Option<GameMode> {
        match ask(Question::GameMode(self.0)) {
            Reply::GameMode(mode) => Some(mode.into()),
            _ => None,
        }
    }

    pub fn keep_state(self) {
        order(Order::KeepState(self.0));
    }

    pub fn restore_state(self) {
        order(Order::RestoreState(self.0));
    }

    pub fn heal(self, amount: impl Into<f64>) {
        order(Order::Heal(self.0, amount.into() as f32));
    }

    pub fn teleport(self, place: impl Into<Position>) {
        let Position { x, y, z } = place.into();
        order(Order::Teleport(self.0, [x, y, z]));
    }

    pub fn give(self, item: impl Into<Item>) {
        order(Order::Give(self.0, item.into().0));
    }

    pub fn set_item(self, slot: u8, item: impl SlotItem) {
        order(Order::SetItem(self.0, slot, item.into_slot()));
    }

    pub fn hold(self, slot: u8) {
        order(Order::Hold(self.0, slot));
    }

    pub fn clear_items(self) {
        order(Order::ClearItems(self.0));
    }

    #[must_use]
    pub fn held_item(self) -> Option<Item> {
        match ask(Question::HeldItem(self.0)) {
            Reply::Item(item) => Some(Item(item)),
            _ => None,
        }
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

    pub fn set_armour(self, piece: Armour, item: impl SlotItem) {
        order(Order::SetArmour(self.0, piece as u8, item.into_slot()));
    }

    pub fn add_effect(self, effect: Effect, level: u8, ticks: u32) {
        order(Order::AddEffect(
            self.0,
            effect.name().to_owned(),
            level,
            ticks,
        ));
    }

    pub fn clear_effects(self) {
        order(Order::ClearEffects(self.0));
    }

    pub fn set_food(self, food: u8) {
        order(Order::SetFood(self.0, food));
    }

    pub fn push(self, velocity: [f32; 3]) {
        order(Order::Push(self.0, velocity));
    }

    pub fn hurt(self, amount: impl Into<f64>) {
        order(Order::Hurt(self.0, amount.into() as f32));
    }

    pub fn take_item(self, item: impl Into<String>, count: u32) -> bool {
        matches!(
            ask(Question::TakeItem(self.0, item.into(), count)),
            Reply::Bool(true)
        )
    }

    #[must_use]
    pub fn count_item(self, item: impl Into<String>) -> u32 {
        match ask(Question::CountItem(self.0, item.into())) {
            Reply::Count(count) => count,
            _ => 0,
        }
    }

    pub fn cool_down(self, item: impl Into<String>, ticks: u32) {
        order(Order::CoolDown(self.0, item.into(), ticks));
    }

    #[must_use]
    pub fn is_cooling_down(self, item: impl Into<String>) -> bool {
        matches!(
            ask(Question::IsCoolingDown(self.0, item.into())),
            Reply::Bool(true)
        )
    }

    pub fn throw(self, projectile: Projectile, speed: impl Into<f64>) {
        order(Order::Throw(self.0, projectile.wire(), speed.into() as f32));
    }

    pub fn set_score(self, score: i32) {
        order(Order::SetScore(self.0, score));
    }

    #[must_use]
    pub fn look_direction(self) -> Option<[f32; 3]> {
        match ask(Question::LookDirection(self.0)) {
            Reply::Direction(direction) => Some(direction),
            _ => None,
        }
    }

    pub fn steer(self, steering: Steering) {
        order(Order::Steer(self.0, steering));
    }

    pub fn swing(self) {
        order(Order::Swing(self.0));
    }

    pub fn remove_bot(self) {
        order(Order::RemoveBot(self.0));
    }

    #[must_use]
    pub fn is_bot(self) -> bool {
        matches!(ask(Question::IsBot(self.0)), Reply::Bool(true))
    }

    #[must_use]
    pub fn rotation(self) -> Option<[f32; 2]> {
        match ask(Question::Rotation(self.0)) {
            Reply::Rotation(rotation) => Some(rotation),
            _ => None,
        }
    }

    pub fn pause_hunger(self, is_paused: bool) {
        order(Order::PauseHunger(self.0, is_paused));
    }
}
