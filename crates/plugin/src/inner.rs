use std::vec::IntoIter;

pub use xo_contract::Event;
use xo_contract::{BlockAt, Blueprint, Happening, Kind, Parameter, PlayerNumber, Value, Verdict};

pub use crate::item::SlotItem;
use crate::menu;
pub use crate::options::{
    OptionDefault, OptionKind, describe_options, option_default, option_entry, read_options,
    take_option,
};
use crate::player::Player;
use crate::saved;
pub use crate::state::with_state;
use crate::timer;
use crate::wire::{decide, happening};
use crate::world::{Answer, Block, Position};

pub trait Known<T> {
    fn know(self) -> T;
}

impl Known<Player> for PlayerNumber {
    fn know(self) -> Player {
        Player(self)
    }
}

impl Known<Block> for BlockAt {
    fn know(self) -> Block {
        Block(self)
    }
}

impl Known<Self> for String {
    fn know(self) -> Self {
        self
    }
}

impl Known<Self> for f32 {
    fn know(self) -> Self {
        self
    }
}

impl Known<Self> for u32 {
    fn know(self) -> Self {
        self
    }
}

impl Known<Self> for [f32; 3] {
    fn know(self) -> Self {
        self
    }
}

impl Known<Position> for [f32; 3] {
    fn know(self) -> Position {
        self.into()
    }
}

impl<T, U> Known<Option<U>> for Option<T>
where
    T: Known<U>,
{
    fn know(self) -> Option<U> {
        self.map(Known::know)
    }
}

pub fn event(work: impl FnOnce(Event) -> Answer) {
    match happening() {
        Happening::Event(event) => {
            if let Event::Leave { player, .. } = &event {
                menu::forget(*player);
            }
            decide(work(event).into());
        }
        Happening::Due(due) => timer::run(due),
        Happening::Menu {
            menu,
            player,
            button,
        } => menu::answer(menu, player, button),
        Happening::Data { request, answer } => saved::answer(request, answer),
        Happening::Command { .. } | Happening::Describe => {}
    }
}

pub struct Call {
    caller: Option<PlayerNumber>,
    arguments: IntoIter<Value>,
}

impl Call {
    pub fn caller(&self) -> Result<Player, String> {
        let caller = self.caller.map(Player);
        caller.ok_or_else(|| "Only a player can use this command".to_owned())
    }

    pub fn argument<T: Argument>(&mut self) -> Result<T, String> {
        T::read(self.arguments.next()).ok_or_else(|| "That value does not fit".to_owned())
    }
}

pub fn command(
    description: &str,
    for_operators: bool,
    parameters: impl FnOnce() -> Vec<Parameter>,
    work: impl FnOnce(Call) -> Result<Verdict, String>,
) {
    match happening() {
        Happening::Command { caller, arguments } => {
            let arguments = arguments.into_iter();
            let done = work(Call { caller, arguments });
            decide(done.unwrap_or_else(Verdict::Fail));
        }
        Happening::Describe => decide(Verdict::Blueprint(Blueprint {
            description: description.to_owned(),
            for_operators,
            parameters: parameters(),
        })),
        Happening::Due(due) => timer::run(due),
        Happening::Menu {
            menu,
            player,
            button,
        } => menu::answer(menu, player, button),
        Happening::Data { request, answer } => saved::answer(request, answer),
        Happening::Event(_) => {}
    }
}

#[must_use]
pub fn parameter<T: Argument>(name: &str) -> Parameter {
    Parameter {
        name: name.to_owned(),
        kind: T::KIND,
        is_optional: T::IS_OPTIONAL,
    }
}

pub trait Argument: Sized {
    const KIND: Kind;
    const IS_OPTIONAL: bool = false;
    fn read(value: Option<Value>) -> Option<Self>;
}

impl<T: Argument> Argument for Option<T> {
    const KIND: Kind = T::KIND;
    const IS_OPTIONAL: bool = true;

    fn read(value: Option<Value>) -> Option<Self> {
        match value {
            Some(value) => T::read(Some(value)).map(Some),
            None => Some(None),
        }
    }
}

macro_rules! whole_numbers {
    ($($number:ty: $min:expr, $max:expr;)*) => {$(
        impl Argument for $number {
            const KIND: Kind = Kind::Integer { min: $min, max: $max };

            fn read(value: Option<Value>) -> Option<Self> {
                match value? {
                    Value::Integer(number) => number.try_into().ok(),
                    _ => None,
                }
            }
        }
    )*};
}

whole_numbers! {
    u8: 0, 255;
    u16: 0, 65_535;
    u32: 0, i32::MAX;
    i32: i32::MIN, i32::MAX;
}

impl Argument for f32 {
    const KIND: Kind = Kind::Decimal;

    fn read(value: Option<Value>) -> Option<Self> {
        match value? {
            Value::Decimal(number) => Some(number),
            _ => None,
        }
    }
}

impl Argument for Player {
    const KIND: Kind = Kind::Player;

    fn read(value: Option<Value>) -> Option<Self> {
        match value? {
            Value::Player(player) => Some(Self(player)),
            _ => None,
        }
    }
}

impl Argument for String {
    const KIND: Kind = Kind::Word;

    fn read(value: Option<Value>) -> Option<Self> {
        match value? {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }
}

pub trait Outcome {
    fn verdict(self) -> Verdict;
}

impl Outcome for () {
    fn verdict(self) -> Verdict {
        Verdict::Allow
    }
}

impl Outcome for String {
    fn verdict(self) -> Verdict {
        Verdict::Say(self)
    }
}

impl Outcome for &str {
    fn verdict(self) -> Verdict {
        Verdict::Say(self.to_owned())
    }
}

impl<T: Outcome> Outcome for Option<T> {
    fn verdict(self) -> Verdict {
        match self {
            Some(done) => done.verdict(),
            None => Verdict::Allow,
        }
    }
}

impl<T: Outcome, E: ToString> Outcome for Result<T, E> {
    fn verdict(self) -> Verdict {
        match self {
            Ok(done) => done.verdict(),
            Err(error) => Verdict::Fail(error.to_string()),
        }
    }
}
