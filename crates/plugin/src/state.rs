use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    static KEPT: RefCell<BTreeMap<TypeId, Box<dyn Any>>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn with_state<S: Default + 'static, R>(work: impl FnOnce(&mut S) -> R) -> R {
    let kind = TypeId::of::<S>();
    let kept = KEPT.with_borrow_mut(|kept| kept.remove(&kind));
    let mut state = kept
        .and_then(|kept| kept.downcast::<S>().ok())
        .unwrap_or_default();
    let done = work(&mut state);
    KEPT.with_borrow_mut(|kept| kept.insert(kind, state));
    done
}

pub trait Once<Kind>: 'static {
    fn run(self);
}

impl<F: FnOnce() + 'static> Once<()> for F {
    fn run(self) {
        self();
    }
}

impl<S: Default + 'static, F: FnOnce(&mut S) + 'static> Once<(S,)> for F {
    fn run(self) {
        with_state(self);
    }
}

pub trait Repeated<Kind>: 'static {
    fn run(&mut self);
}

impl<F: FnMut() + 'static> Repeated<()> for F {
    fn run(&mut self) {
        self();
    }
}

impl<S: Default + 'static, F: FnMut(&mut S) + 'static> Repeated<(S,)> for F {
    fn run(&mut self) {
        with_state(|state| self(state));
    }
}
