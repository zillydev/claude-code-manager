//! Moments as a todo says them, on a 24-hour clock: a finish's or a note's day and time, and the heads a dated list
//! groups under.

use ccm_domain::find::query::LocalDateTime;

use crate::search::calendar::{Day, month_long, month_short};

fn local(at_ms: i64, offset: &dyn Fn(i64) -> i32) -> Option<LocalDateTime> {
    LocalDateTime::from_epoch_secs(at_ms.div_euclid(1000), offset(at_ms))
}

pub fn day_of(at_ms: i64, offset: &dyn Fn(i64) -> i32) -> Option<Day> {
    Day::at(at_ms, offset(at_ms))
}

/// When `day` starts, in epoch milliseconds.
pub fn midnight(day: Day, offset: &dyn Fn(i64) -> i32) -> i64 {
    let at = |minutes| LocalDateTime::new(day.year, day.month, day.day, 0, 0).map_or(0, |d| d.to_epoch_secs(minutes) * 1000);
    at(offset(at(0)))
}

/// `14:02`.
pub fn clock(at_ms: i64, offset: &dyn Fn(i64) -> i32) -> String {
    local(at_ms, offset).map(|at| format!("{:02}:{:02}", at.hour, at.minute)).unwrap_or_default()
}

/// `Dec 28, 14:02`, with the year once it is not `now_ms`'s.
pub fn dated(at_ms: i64, now_ms: i64, offset: &dyn Fn(i64) -> i32) -> String {
    let Some(at) = local(at_ms, offset) else { return String::new() };
    let year = if local(now_ms, offset).is_some_and(|now| now.year == at.year) { String::new() } else { format!(" {}", at.year) };
    format!("{} {}{year}, {:02}:{:02}", month_short(at.month), at.day, at.hour, at.minute)
}

/// `Today`, `Yesterday`, else `Dec 26`.
pub fn day_head(day: Day, today: Option<Day>) -> String {
    if today == Some(day) {
        "Today".to_owned()
    } else if today.and_then(Day::before) == Some(day) {
        "Yesterday".to_owned()
    } else {
        format!("{} {}", month_short(day.month), day.day)
    }
}

/// `November`, with the year once it is not this one.
pub fn month_head(year: i32, month: u8, today: Option<Day>) -> String {
    let name = month_long(month);
    if today.is_none_or(|t| t.year == year) { name.to_owned() } else { format!("{name} {year}") }
}
