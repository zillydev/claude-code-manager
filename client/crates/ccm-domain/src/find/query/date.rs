//! `before:`/`after:` values: a local calendar minute, validated field by field so an out-of-range month, day, hour
//! or minute is an error rather than rolling over into the next one.

const SECS_PER_DAY: i64 = 86_400;

/// A validated local wall-clock minute in the proleptic Gregorian calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

impl LocalDateTime {
    /// The minute, or `None` when any field is out of range (month 1–12, day within that month, hour 0–23,
    /// minute 0–59).
    pub fn new(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Option<LocalDateTime> {
        let valid = (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month) && hour <= 23 && minute <= 59;
        valid.then_some(LocalDateTime { year, month, day, hour, minute })
    }

    /// Exactly `yyyy-mm-dd` (local midnight) or `yyyy-mm-ddThh:mm`, ASCII digits only.
    pub fn parse(value: &str) -> Option<LocalDateTime> {
        let b = value.as_bytes();
        let (date, time) = match b.len() {
            10 => (b, None),
            16 if b[10] == b'T' && b[13] == b':' => (&b[..10], Some(&b[11..])),
            _ => return None,
        };
        if date[4] != b'-' || date[7] != b'-' {
            return None;
        }
        let year = digits(&date[..4])?;
        let (month, day) = (digits(&date[5..7])?, digits(&date[8..])?);
        let (hour, minute) = match time {
            Some(t) => (digits(&t[..2])?, digits(&t[3..])?),
            None => (0, 0),
        };
        let small = |n: u32| u8::try_from(n).ok();
        LocalDateTime::new(i32::try_from(year).ok()?, small(month)?, small(day)?, small(hour)?, small(minute)?)
    }

    /// Epoch seconds of this local minute, where local time is UTC plus `tz_offset_minutes`.
    pub fn to_epoch_secs(self, tz_offset_minutes: i32) -> i64 {
        let days = days_from_civil(i64::from(self.year), self.month, self.day);
        days * SECS_PER_DAY + i64::from(self.hour) * 3600 + i64::from(self.minute) * 60 - i64::from(tz_offset_minutes) * 60
    }

    /// The local minute containing `epoch_secs` (seconds dropped), or `None` when its year does not fit an `i32`.
    pub fn from_epoch_secs(epoch_secs: i64, tz_offset_minutes: i32) -> Option<LocalDateTime> {
        let local = epoch_secs.checked_add(i64::from(tz_offset_minutes) * 60)?;
        let (days, secs) = (local.div_euclid(SECS_PER_DAY), local.rem_euclid(SECS_PER_DAY));
        let (year, month, day) = civil_from_days(days)?;
        let (hour, minute) = (u8::try_from(secs / 3600).ok()?, u8::try_from(secs % 3600 / 60).ok()?);
        LocalDateTime::new(i32::try_from(year).ok()?, month, day, hour, minute)
    }
}

fn digits(b: &[u8]) -> Option<u32> {
    b.iter().try_fold(0u32, |n, &c| c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0')))
}

fn is_leap(year: i32) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

/// Days in `month` (1–12) of `year`; 0 for a month outside 1–12.
pub(super) fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`); `month` and `day` are already validated.
fn days_from_civil(year: i64, month: u8, day: u8) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of `days_from_civil`; `None` only when `days` is near `i64`'s limits.
fn civil_from_days(days: i64) -> Option<(i64, u8, u8)> {
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u8::try_from(doy - (153 * mp + 2) / 5 + 1).ok()?;
    let month = u8::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).ok()?;
    let year = yoe.checked_add(era.checked_mul(400)?)?;
    Some((if month <= 2 { year + 1 } else { year }, month, day))
}
