//! The MiniCalendar's dates and a find card's timestamp: a day, a month and its grid of six weeks from the Sunday on or
//! before the 1st (a fixed height while browsing), and the optional `hh:mm` a value carries. Today is passed in;
//! nothing here reads a clock.

use ccm_domain::find::query::LocalDateTime;

const DAY_SECS: i64 = 86_400;
/// Weekday of 1970-01-01 (a Thursday), counting from Sunday.
const EPOCH_WEEKDAY: i64 = 4;
pub const WEEKDAYS: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MONTHS_LONG: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn named(names: [&'static str; 12], month: u8) -> &'static str {
    names.get(usize::from(month.saturating_sub(1))).copied().unwrap_or("")
}

/// `Dec`, for month 12.
pub fn month_short(month: u8) -> &'static str {
    named(MONTHS, month)
}

pub fn month_long(month: u8) -> &'static str {
    named(MONTHS_LONG, month)
}

/// The grid's cells: six weeks.
pub const CELLS: usize = 42;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct Day {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Day {
    /// The local day containing `at_ms`, in a zone `offset_min` minutes ahead of UTC.
    pub fn at(at_ms: i64, offset_min: i32) -> Option<Day> {
        LocalDateTime::from_epoch_secs(at_ms.div_euclid(1000), offset_min).map(Day::of)
    }

    /// A typed `before:`/`after:` value's day (`yyyy-mm-dd`, with or without `Thh:mm`).
    pub fn parse(value: &str) -> Option<Day> {
        LocalDateTime::parse(value).map(Day::of)
    }

    fn of(at: LocalDateTime) -> Day {
        Day { year: at.year, month: at.month, day: at.day }
    }

    pub fn before(self) -> Option<Day> {
        Day::from_index(self.index() - 1)
    }

    pub fn after(self) -> Option<Day> {
        Day::from_index(self.index() + 1)
    }

    /// Days since 1970-01-01.
    pub fn index(self) -> i64 {
        LocalDateTime::new(self.year, self.month, self.day, 0, 0).map_or(0, |at| at.to_epoch_secs(0).div_euclid(DAY_SECS))
    }

    fn from_index(days: i64) -> Option<Day> {
        LocalDateTime::from_epoch_secs(days.checked_mul(DAY_SECS)?, 0).map(Day::of)
    }

    /// `yyyy-mm-dd`, as the query reads it.
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Month {
    pub year: i32,
    /// 1–12.
    pub month: u8,
}

impl Month {
    pub fn of(day: Day) -> Month {
        Month { year: day.year, month: day.month }
    }

    pub fn prev(self) -> Month {
        if self.month == 1 { Month { year: self.year - 1, month: 12 } } else { Month { month: self.month - 1, ..self } }
    }

    pub fn next(self) -> Month {
        if self.month == 12 { Month { year: self.year + 1, month: 1 } } else { Month { month: self.month + 1, ..self } }
    }

    /// `Dec 2026`.
    pub fn label(self) -> String {
        format!("{} {}", month_short(self.month), self.year)
    }

    pub fn contains(self, day: Day) -> bool {
        Month::of(day) == self
    }

    /// The six weeks shown: from the Sunday on or before the 1st, the days of the months either side included.
    pub fn grid(self) -> Vec<Day> {
        let first = Day { year: self.year, month: self.month, day: 1 }.index();
        let start = first - (first + EPOCH_WEEKDAY).rem_euclid(7);
        (0..CELLS as i64).filter_map(|at| Day::from_index(start + at)).collect()
    }
}

/// A message's moment as a find card shows it, `Oct 20, 07:19 PM`: the short month and day, then a 12-hour time.
pub fn stamp(at: LocalDateTime) -> String {
    format!("{} {}, {}", month_short(at.month), at.day, clock(at))
}

/// A turn's time as the transcript shows it, `07:19 PM`: a 12-hour clock with two-digit hour and minute.
pub fn clock(at: LocalDateTime) -> String {
    let (hour, half) = match at.hour {
        0 => (12, "AM"),
        h @ 1..12 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{hour:02}:{:02} {half}", at.minute)
}

/// `typed` as a value's time, `hh:mm` on a 24-hour clock (a single-digit hour padded); `None` when it is not one.
pub fn time(typed: &str) -> Option<String> {
    let (h, m) = typed.trim().split_once(':')?;
    let ok = |part: &str, len: std::ops::RangeInclusive<usize>| len.contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    if !ok(h, 1..=2) || !ok(m, 2..=2) {
        return None;
    }
    let (h, m): (u8, u8) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then(|| format!("{h:02}:{m:02}"))
}

/// The `Thh:mm` a typed `before:`/`after:` value already carries.
pub fn typed_time(value: &str) -> Option<String> {
    time(value.split_once(['T', 't'])?.1)
}
