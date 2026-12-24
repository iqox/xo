use std::time::SystemTime;

use time::{Date, Month, OffsetDateTime};

pub(crate) fn day(now: SystemTime) -> String {
    let now = OffsetDateTime::from(now);
    let (year, month, day) = now.to_calendar_date();
    format!("{year:04}-{:02}-{day:02}", u8::from(month))
}

pub(crate) fn moment(now: SystemTime) -> String {
    let (hour, minute, second) = OffsetDateTime::from(now).to_hms();
    format!("{}_{hour:02}-{minute:02}-{second:02}", day(now))
}

pub(crate) fn read_moment(text: &str) -> Option<SystemTime> {
    let (date, time) = text.split_once('_')?;
    let [year, month, day] = numbers(date)?;
    let [hour, minute, second] = numbers(time)?;
    let small = |number: u16| u8::try_from(number).ok();
    let month = Month::try_from(small(month)?).ok()?;
    let date = Date::from_calendar_date(i32::from(year), month, small(day)?).ok()?;
    let moment = date.with_hms(small(hour)?, small(minute)?, small(second)?);
    let known = SystemTime::from(moment.ok()?.assume_utc());
    (moment_is(known, text)).then_some(known)
}

pub(crate) fn is_day(text: &str) -> bool {
    read_moment(&format!("{text}_00-00-00")).is_some()
}

fn moment_is(known: SystemTime, text: &str) -> bool {
    moment(known) == text
}

fn numbers(text: &str) -> Option<[u16; 3]> {
    let numbers: Option<Vec<u16>> = text.split('-').map(|part| part.parse().ok()).collect();
    numbers?.try_into().ok()
}
