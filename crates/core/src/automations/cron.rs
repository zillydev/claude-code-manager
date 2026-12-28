//! Calendar matching and UTC slot generation. The caller supplies the search window.
use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::{
    DateTime, Datelike, Duration, Local, Months, NaiveDate, NaiveDateTime, TimeZone, Utc,
};
use chrono_tz::Tz;
use std::collections::BTreeSet;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

#[derive(Debug)]
struct Field {
    values: BTreeSet<u32>,
    any: bool,
}

impl Field {
    fn parse(raw: &str, lo: u32, hi: u32, names: &[&str]) -> Result<Self> {
        let number = |v: &str| -> Result<u32> {
            let n = names
                .iter()
                .position(|s| s.eq_ignore_ascii_case(v))
                .map(|i| i as u32 + lo)
                .or_else(|| {
                    v.bytes()
                        .all(|c| c.is_ascii_digit())
                        .then(|| v.parse().ok())
                        .flatten()
                })
                .with_context(|| format!("invalid value {v:?}"))?;
            ensure!((lo..=hi).contains(&n), "{v} outside {lo}..{hi}");
            Ok(n)
        };
        let mut values = BTreeSet::new();
        for term in raw.split(',') {
            let (range, step) = match term.split_once('/') {
                Some((range, s)) => {
                    let step = s.parse::<u32>().context("invalid step")?;
                    ensure!(
                        step > 0 && s.bytes().all(|c| c.is_ascii_digit()),
                        "expected a positive step"
                    );
                    (range, step)
                }
                None => (term, 1),
            };
            let (first, last) = match range {
                "*" => (lo, hi),
                _ => match range.split_once('-') {
                    Some((a, b)) => (number(a)?, number(b)?),
                    None => {
                        let n = number(range)?;
                        (n, if term.contains('/') { hi } else { n })
                    }
                },
            };
            ensure!(first <= last, "reversed range {range}");
            values.extend((first..=last).step_by(step as usize));
        }
        Ok(Self {
            values,
            any: raw == "*",
        })
    }

    fn describe(&self, names: &[&str], base: u32) -> String {
        self.values
            .iter()
            .map(|&n| {
                names
                    .get((n - base) as usize)
                    .map_or_else(|| n.to_string(), |s| s.to_string())
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug)]
pub struct Cron {
    minutes: Field,
    hours: Field,
    days: Field,
    months: Field,
    weekdays: Field,
    elapsed_step: Option<u32>,
    zone: Option<Tz>,
}

impl Cron {
    pub fn parse(expr: &str, zone: Option<&str>) -> Result<Self> {
        let fields = expr.split_whitespace().collect::<Vec<_>>();
        let [minute, hour, day, month, weekday] = fields.as_slice() else {
            bail!("expected five cron fields")
        };
        let hours = Field::parse(hour, 0, 23, &[]).context("hour")?;
        let elapsed_step = match *hour {
            "*" => Some(1),
            s => s.strip_prefix("*/").and_then(|n| n.parse().ok()),
        };
        let mut weekdays = Field::parse(weekday, 0, 7, &DAYS).context("day of week")?;
        if weekdays.values.remove(&7) {
            weekdays.values.insert(0);
        }
        Ok(Self {
            minutes: Field::parse(minute, 0, 59, &[]).context("minute")?,
            hours,
            days: Field::parse(day, 1, 31, &[]).context("day of month")?,
            months: Field::parse(month, 1, 12, &MONTHS).context("month")?,
            weekdays,
            elapsed_step,
            zone: zone
                .map(|s| {
                    s.parse::<Tz>()
                        .map_err(|_| anyhow!("unknown IANA timezone {s:?}"))
                })
                .transpose()?,
        })
    }

    fn matches(&self, day: NaiveDate) -> bool {
        if !self.months.values.contains(&day.month()) {
            return false;
        }
        let dom = self.days.values.contains(&day.day());
        let dow = self
            .weekdays
            .values
            .contains(&day.weekday().num_days_from_sunday());
        if self.days.any || self.weekdays.any {
            dom && dow
        } else {
            dom || dow
        }
    }

    /// The times of day it fires at on every day it matches, when it has a fixed few.
    fn times(&self) -> Option<Vec<String>> {
        let minute = self
            .minutes
            .values
            .first()
            .filter(|_| self.minutes.values.len() == 1)?;
        let hours = self.hours.values.iter();
        self.elapsed_step
            .is_none()
            .then(|| hours.map(|h| format!("{h:02}:{minute:02}")).collect())
    }

    fn every_day(&self) -> bool {
        self.days.any && self.weekdays.any && self.months.any
    }

    /// A few words for a list row: `daily 09:00`, `2×/day`, `Sun 09:00`, `every 2h`.
    pub fn brief(&self) -> String {
        let days = if self.every_day() {
            None
        } else if self.days.any && self.months.any {
            Some(self.weekdays.describe(&DAYS, 0))
        } else {
            return self.sentence();
        };
        match (self.times().as_deref(), self.elapsed_step, days) {
            (Some([time]), _, None) => format!("daily {time}"),
            (Some(times), _, None) => format!("{}×/day", times.len()),
            (Some([time]), _, Some(days)) => format!("{days} {time}"),
            (Some(times), _, Some(days)) => format!("{days} {}×/day", times.len()),
            (None, Some(1), None) if self.minutes.any => "every minute".into(),
            (None, Some(1), None) if self.minutes.values.len() == 1 => "hourly".into(),
            (None, Some(1), None) => format!("{}×/hour", self.minutes.values.len()),
            (None, Some(step), None) if self.minutes.values.len() == 1 => format!("every {step}h"),
            _ => self.sentence(),
        }
    }

    /// `summary` as a sentence of its own, naming a zone only when it is not the local one.
    pub fn sentence(&self) -> String {
        if let Some(times) = self.times().filter(|_| self.every_day()) {
            let zone = self.zone.map(|tz| format!(" ({})", tz.name()));
            return format!("Daily at {}{}", times.join(", "), zone.unwrap_or_default());
        }
        let says = self.summary();
        says.strip_suffix(" (local time)")
            .map_or(says.clone(), str::to_owned)
    }

    pub fn summary(&self) -> String {
        let minutes = self.minutes.describe(&[], 0);
        let at = match self.elapsed_step {
            Some(1) if self.minutes.any => "Every minute".to_owned(),
            Some(step) => {
                let hours = if step == 1 {
                    "every hour".into()
                } else {
                    format!("every {step} hours")
                };
                if self.minutes.any {
                    format!("Every minute of {hours}")
                } else {
                    format!("At minute {minutes} of {hours}")
                }
            }
            None if self.minutes.values.len() == 1 => {
                let times = self
                    .hours
                    .values
                    .iter()
                    .map(|h| format!("{h:02}:{minutes:0>2}"))
                    .collect::<Vec<_>>();
                format!("At {}", times.join(", "))
            }
            None => {
                let hours = self.hours.describe(&[], 0);
                if self.minutes.any {
                    format!("Every minute during hours {hours}")
                } else {
                    format!("At minutes {minutes} during hours {hours}")
                }
            }
        };
        let mut dates = Vec::new();
        if !self.days.any {
            dates.push(format!("day {} of the month", self.days.describe(&[], 0)));
        }
        if !self.weekdays.any {
            dates.push(self.weekdays.describe(&DAYS, 0));
        }
        let days = if dates.is_empty() {
            "every day".into()
        } else {
            format!("on {}", dates.join(" or "))
        };
        let months = if self.months.any {
            String::new()
        } else {
            format!(" in {}", self.months.describe(&MONTHS, 1))
        };
        format!(
            "{at} {days}{months} ({})",
            self.zone.map_or("local time", |tz| tz.name())
        )
    }

    pub fn next(&self, after: DateTime<Utc>, count: usize) -> Result<Vec<DateTime<Utc>>> {
        let mut cursor = after;
        let mut out = Vec::new();
        while out.len() < count {
            let end = cursor
                .checked_add_months(Months::new(120))
                .context("date outside supported range")?;
            let dates = self.window(cursor, end, count - out.len(), false)?;
            let Some(last) = dates.last() else { break };
            cursor = *last;
            out.extend(dates);
        }
        Ok(out)
    }

    pub fn latest(
        &self,
        after: DateTime<Utc>,
        through: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>> {
        Ok(self.window(after, through, 1, true)?.pop())
    }

    fn window(
        &self,
        after: DateTime<Utc>,
        through: DateTime<Utc>,
        count: usize,
        reverse: bool,
    ) -> Result<Vec<DateTime<Utc>>> {
        match self.zone {
            Some(tz) => self.search(tz, after, through, count, reverse),
            None => self.search(Local, after, through, count, reverse),
        }
    }

    fn search<T: TimeZone>(
        &self,
        tz: T,
        after: DateTime<Utc>,
        through: DateTime<Utc>,
        count: usize,
        reverse: bool,
    ) -> Result<Vec<DateTime<Utc>>> {
        let start = after.with_timezone(&tz).date_naive();
        let end = through.with_timezone(&tz).date_naive();
        let mut day = if reverse { end } else { start };
        let mut out = Vec::new();
        while day >= start && day <= end {
            if self.matches(day) {
                let mut slots = BTreeSet::new();
                let mut take = |instant: DateTime<Utc>| {
                    if instant > after && instant <= through {
                        slots.insert(instant);
                    }
                };
                if let Some(step) = self.elapsed_step {
                    let midnight =
                        first_valid(&tz, day.and_hms_opt(0, 0, 0).context("invalid midnight")?)?;
                    for hour in (0..48).step_by(step as usize) {
                        let base = midnight + Duration::hours(hour);
                        if base.with_timezone(&tz).date_naive() != day {
                            break;
                        }
                        for &minute in &self.minutes.values {
                            let time = base + Duration::minutes(i64::from(minute));
                            if time.with_timezone(&tz).date_naive() == day {
                                take(time);
                            }
                        }
                    }
                } else {
                    for &h in &self.hours.values {
                        for &m in &self.minutes.values {
                            take(first_valid(
                                &tz,
                                day.and_hms_opt(h, m, 0).context("invalid time")?,
                            )?);
                        }
                    }
                }
                if reverse {
                    out.extend(slots.into_iter().rev().take(count - out.len()));
                } else {
                    out.extend(slots.into_iter().take(count - out.len()));
                }
                if out.len() == count {
                    break;
                }
            }
            day = if reverse {
                day.pred_opt()
            } else {
                day.succ_opt()
            }
            .context("date outside supported range")?;
        }
        Ok(out)
    }
}

fn first_valid<T: TimeZone>(tz: &T, mut local: NaiveDateTime) -> Result<DateTime<Utc>> {
    // A fixed wall time belongs to the first occurrence in a fold and the end of a gap.
    for _ in 0..=1440 {
        if let Some(at) = tz.from_local_datetime(&local).earliest() {
            return Ok(at.with_timezone(&Utc));
        }
        local = local
            .checked_add_signed(Duration::minutes(1))
            .context("time outside supported range")?;
    }
    bail!("no valid local time within a day")
}
