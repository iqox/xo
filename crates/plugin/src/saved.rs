use std::cell::RefCell;
use std::collections::BTreeMap;
use std::marker::PhantomData;

use xo_contract::{DataAction, DataAnswer, DataOrder, DataOwner, Order};

use crate::state::with_state;
use crate::wire::order;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Server;

pub const SERVER: Server = Server;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    pub name: String,
    pub value: i64,
}

mod sealed {
    use xo_contract::{DataAnswer, DataKind, DataOwner, DataPlace, DataValue};

    use super::{Place, Server};
    use crate::player::Player;

    pub trait Owner {
        fn data_owner(self) -> DataOwner;
    }

    impl Owner for Player {
        fn data_owner(self) -> DataOwner {
            DataOwner::Player(self.0)
        }
    }

    impl Owner for Server {
        fn data_owner(self) -> DataOwner {
            DataOwner::Server
        }
    }

    pub trait Value: Sized + 'static {
        const KIND: DataKind;
        fn into_wire(self) -> DataValue;
    }

    impl Value for i64 {
        const KIND: DataKind = DataKind::Number;

        fn into_wire(self) -> DataValue {
            DataValue::Number(self)
        }
    }

    impl Value for bool {
        const KIND: DataKind = DataKind::Bool;

        fn into_wire(self) -> DataValue {
            DataValue::Bool(self)
        }
    }

    impl Value for String {
        const KIND: DataKind = DataKind::Text;

        fn into_wire(self) -> DataValue {
            DataValue::Text(self)
        }
    }

    pub trait Input<T> {
        fn into_saved(self) -> T;
    }

    impl Input<i64> for i64 {
        fn into_saved(self) -> i64 {
            self
        }
    }

    impl Input<bool> for bool {
        fn into_saved(self) -> bool {
            self
        }
    }

    impl Input<String> for String {
        fn into_saved(self) -> String {
            self
        }
    }

    impl Input<String> for &str {
        fn into_saved(self) -> String {
            self.to_owned()
        }
    }

    impl Input<String> for &String {
        fn into_saved(self) -> String {
            self.clone()
        }
    }

    pub trait AnswerValue: Sized + 'static {
        fn from_answer(answer: DataAnswer) -> Option<Self>;
    }

    impl AnswerValue for () {
        fn from_answer(answer: DataAnswer) -> Option<Self> {
            match answer {
                DataAnswer::Done => Some(()),
                _ => None,
            }
        }
    }

    impl AnswerValue for i64 {
        fn from_answer(answer: DataAnswer) -> Option<Self> {
            match answer {
                DataAnswer::Number(value) => Some(value),
                _ => None,
            }
        }
    }

    impl AnswerValue for bool {
        fn from_answer(answer: DataAnswer) -> Option<Self> {
            match answer {
                DataAnswer::Bool(value) => Some(value),
                _ => None,
            }
        }
    }

    impl AnswerValue for String {
        fn from_answer(answer: DataAnswer) -> Option<Self> {
            match answer {
                DataAnswer::Text(value) => Some(value),
                _ => None,
            }
        }
    }

    impl AnswerValue for Vec<Place> {
        fn from_answer(answer: DataAnswer) -> Option<Self> {
            match answer {
                DataAnswer::Top(places) => Some(
                    places
                        .into_iter()
                        .map(|DataPlace { name, value }| Place { name, value })
                        .collect(),
                ),
                _ => None,
            }
        }
    }
}

pub trait Owner: sealed::Owner {}
impl<T: sealed::Owner> Owner for T {}

pub trait SavedValue: sealed::Value {}
impl<T: sealed::Value> SavedValue for T {}

pub trait SavedInput<T>: sealed::Input<T> {}
impl<T, U: sealed::Input<T>> SavedInput<T> for U {}

pub trait AnswerValue: sealed::AnswerValue {}
impl<T: sealed::AnswerValue> AnswerValue for T {}

type Work = Box<dyn FnOnce(DataAnswer)>;

#[derive(Default)]
struct Waiting {
    last: u32,
    requests: BTreeMap<u32, Work>,
}

thread_local! {
    static WAITING: RefCell<Waiting> = RefCell::default();
}

pub struct Pending<T> {
    id: u32,
    kind: PhantomData<fn() -> T>,
}

impl<T: AnswerValue> Pending<T> {
    pub fn then_with<S: Default + 'static>(self, work: impl FnOnce(T, &mut S) + 'static) {
        self.then(move |value| with_state(|state| work(value, state)));
    }

    pub fn then(self, work: impl FnOnce(T) + 'static) {
        let run: Work = Box::new(move |answer| {
            if let Some(value) = T::from_answer(answer) {
                work(value);
            }
        });
        WAITING.with_borrow_mut(|waiting| {
            waiting.requests.insert(self.id, run);
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Saved<T> {
    key: &'static str,
    is_ranked: bool,
    kind: PhantomData<fn() -> T>,
}

#[must_use]
pub const fn saved<T: SavedValue>(key: &'static str) -> Saved<T> {
    Saved {
        key,
        is_ranked: false,
        kind: PhantomData,
    }
}

#[must_use]
pub const fn ranked(key: &'static str) -> Saved<i64> {
    Saved {
        key,
        is_ranked: true,
        kind: PhantomData,
    }
}

impl<T: SavedValue> Saved<T> {
    pub fn get(&self, owner: impl Owner) -> Pending<T> {
        send(
            owner.data_owner(),
            self.key,
            self.is_ranked,
            DataAction::Get(T::KIND),
        )
    }

    pub fn set(&self, owner: impl Owner, value: impl SavedInput<T>) -> Pending<()> {
        let value = value.into_saved().into_wire();
        send(
            owner.data_owner(),
            self.key,
            self.is_ranked,
            DataAction::Set(value),
        )
    }

    pub fn remove(&self, owner: impl Owner) -> Pending<()> {
        send(
            owner.data_owner(),
            self.key,
            self.is_ranked,
            DataAction::Remove,
        )
    }
}

impl Saved<i64> {
    pub fn add(&self, owner: impl Owner, amount: i64) -> Pending<i64> {
        send(
            owner.data_owner(),
            self.key,
            self.is_ranked,
            DataAction::Add(amount),
        )
    }

    pub fn take(&self, owner: impl Owner, amount: u32) -> Pending<bool> {
        send(
            owner.data_owner(),
            self.key,
            self.is_ranked,
            DataAction::Take(amount),
        )
    }

    pub fn top(&self, count: u8) -> Pending<Vec<Place>> {
        send(
            DataOwner::Server,
            self.key,
            self.is_ranked,
            DataAction::Top(count),
        )
    }
}

fn send<T>(owner: DataOwner, key: &str, is_ranked: bool, action: DataAction) -> Pending<T> {
    let request = WAITING.with_borrow_mut(|waiting| {
        waiting.last = waiting.last.wrapping_add(1);
        waiting.last
    });
    order(Order::Data(DataOrder {
        request,
        owner,
        key: key.to_owned(),
        is_ranked,
        action,
    }));
    Pending {
        id: request,
        kind: PhantomData,
    }
}

pub(crate) fn answer(request: u32, answer: DataAnswer) {
    let work = WAITING.with_borrow_mut(|waiting| waiting.requests.remove(&request));
    if let Some(work) = work {
        work(answer);
    }
}
