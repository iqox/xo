use std::cell::RefCell;
use std::collections::BTreeMap;

use xo_contract::Order;

use crate::state;
use crate::wire::order;

enum Work {
    Once(Box<dyn FnOnce()>),
    Repeated(u32, Box<dyn FnMut()>),
}

#[derive(Default)]
struct Timers {
    last: u32,
    waiting: BTreeMap<u32, Work>,
    running: Option<u32>,
}

thread_local! {
    static TIMERS: RefCell<Timers> = RefCell::default();
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timer(u32);

impl Timer {
    pub fn cancel(self) {
        let is_waiting = TIMERS.with_borrow_mut(|timers| {
            timers.running.take_if(|running| *running == self.0);
            timers.waiting.remove(&self.0).is_some()
        });
        if is_waiting {
            order(Order::Sleep(self.0));
        }
    }
}

#[must_use]
pub const fn seconds(count: u32) -> u32 {
    count.saturating_mul(20)
}

#[must_use]
pub const fn minutes(count: u32) -> u32 {
    seconds(count.saturating_mul(60))
}

pub fn after<Kind>(ticks: u32, work: impl state::Once<Kind>) -> Timer {
    add(ticks, Work::Once(Box::new(move || work.run())))
}

pub fn every<Kind>(ticks: u32, mut work: impl state::Repeated<Kind>) -> Timer {
    add(ticks, Work::Repeated(ticks, Box::new(move || work.run())))
}

fn add(ticks: u32, work: Work) -> Timer {
    let timer = TIMERS.with_borrow_mut(|timers| {
        timers.last = timers.last.wrapping_add(1);
        timers.waiting.insert(timers.last, work);
        timers.last
    });
    order(Order::Wake { timer, ticks });
    Timer(timer)
}

pub(crate) fn run(timer: u32) {
    let work = TIMERS.with_borrow_mut(|timers| {
        timers.running = Some(timer);
        timers.waiting.remove(&timer)
    });
    match work {
        Some(Work::Once(work)) => work(),
        Some(Work::Repeated(ticks, mut work)) => {
            work();
            let goes_on = TIMERS.with_borrow_mut(|timers| {
                let goes_on = timers.running == Some(timer);
                if goes_on {
                    timers.waiting.insert(timer, Work::Repeated(ticks, work));
                }
                goes_on
            });
            if goes_on {
                order(Order::Wake { timer, ticks });
            }
        }
        None => {}
    }
}
