//! What each provider's CLI says of the account's limits, normalized to `% used`: the snapshots a fetch or a running
//! CLI reports, the state every window shows for each provider, and the severities and labels the views draw.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Provider;
use crate::find::query::LocalDateTime;

/// A provider is fetched again on hover once its last answer is this old.
pub const STALE_MS: i64 = 5 * 60 * 1000;
pub const HOUR_MS: i64 = 60 * 60 * 1000;
pub const DAY_MS: i64 = 24 * HOUR_MS;
pub const WEEK_MS: i64 = 7 * DAY_MS;

/// One limit, as the share of it used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageBucket {
    /// Stable across fetches (`five_hour`, `gemini-5h`, `codex/primary`), so a partial update replaces its own bucket.
    pub id: String,
    pub label: String,
    /// 0–100.
    pub used_percent: u8,
    pub resets_at_ms: Option<i64>,
    /// How long the limit's window runs, when the CLI says: a daemon that predates it sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_ms: Option<i64>,
}

/// Where `% used` turns amber and red.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meter {
    pub warning: u8,
    pub critical: u8,
}

impl Default for Meter {
    fn default() -> Meter {
        Meter { warning: 75, critical: 90 }
    }
}

impl Meter {
    pub fn severity(self, used_percent: u8) -> Severity {
        if used_percent >= self.critical {
            Severity::Critical
        } else if used_percent >= self.warning {
            Severity::Warning
        } else {
            Severity::Normal
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Severity {
    #[default]
    Normal,
    Warning,
    Critical,
}

/// One provider's limits at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSnapshot {
    /// The subscription as the provider names it to people (`Max`, `Pro Lite`).
    pub plan: Option<String>,
    pub buckets: Vec<UsageBucket>,
    #[serde(default)]
    pub meter: Meter,
}

impl UsageSnapshot {
    /// `update`, holding only what a rolling notification named, folded over this snapshot: its buckets replace theirs
    /// by id in place (new ones follow), and a plan it leaves out stays. A bucket that names no window keeps the known
    /// one with its label, which the parser would otherwise word as an unknown window's.
    pub fn merged(&self, update: UsageSnapshot) -> UsageSnapshot {
        let mut buckets = self.buckets.clone();
        for bucket in update.buckets {
            match buckets.iter_mut().find(|b| b.id == bucket.id) {
                Some(old) if bucket.window_ms.is_none() && old.window_ms.is_some() => {
                    *old = UsageBucket { label: std::mem::take(&mut old.label), window_ms: old.window_ms, ..bucket }
                }
                Some(old) => *old = bucket,
                None => buckets.push(bucket),
            }
        }
        UsageSnapshot { plan: update.plan.or_else(|| self.plan.clone()), buckets, meter: self.meter }
    }

    /// The worst limit's severity at `now_ms`; one whose reset has passed warns of nothing.
    pub fn severity(&self, now_ms: i64) -> Severity {
        let running = self.buckets.iter().filter(|b| b.resets_at_ms.is_none_or(|at| at > now_ms));
        running.map(|b| self.meter.severity(b.used_percent)).max().unwrap_or_default()
    }
}

/// What `Event::Usage` says of one provider.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UsageUpdate {
    /// A fetch is running (a second ask joins it).
    Refreshing,
    /// A fetch ended at `at_ms` with the provider's limits, or why there are none; `no_limits` when the CLI said its
    /// sign-in has none, which clears the limits known before (a daemon that predates it never says so).
    Fetched {
        at_ms: i64,
        usage: Result<UsageSnapshot, String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_limits: bool,
    },
    /// A running CLI said its limits changed (Codex's `account/rateLimits/updated`): only what it named, so it never
    /// stands for a fetch.
    Heard { usage: UsageSnapshot },
    /// The provider's CLI is not installed here, or this copy may not run it; or OpenCode's service does not run.
    Missing,
}

/// One provider's usage as the windows show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProviderUsage {
    /// The last known limits, kept when a later fetch fails.
    pub limits: Option<UsageSnapshot>,
    /// Why the last fetch gave no limits.
    pub error: Option<String>,
    /// When a fetch last gave limits.
    pub fetched_at_ms: Option<i64>,
    /// When a fetch last ended, with limits or without.
    pub answered_at_ms: Option<i64>,
    pub refreshing: bool,
    pub missing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UsageStatus<'a> {
    Idle,
    Loading,
    Ready(&'a UsageSnapshot),
    /// The last known limits, and why the fetch after them failed.
    Outdated(&'a UsageSnapshot, &'a str),
    Error(&'a str),
}

impl ProviderUsage {
    pub fn status(&self) -> UsageStatus<'_> {
        match (&self.limits, &self.error) {
            (Some(limits), None) => UsageStatus::Ready(limits),
            (Some(limits), Some(why)) => UsageStatus::Outdated(limits, why),
            (None, Some(why)) => UsageStatus::Error(why),
            (None, None) if self.refreshing => UsageStatus::Loading,
            (None, None) => UsageStatus::Idle,
        }
    }

    /// Whether a hover fetches it: known installed, not being fetched, and never asked, last answered (or failed) over
    /// `STALE_MS` ago, or up to date but for a limit whose reset has passed.
    pub fn stale(&self, now_ms: i64) -> bool {
        let old = self.answered_at_ms.is_none_or(|at| now_ms - at > STALE_MS);
        let reset =
            matches!(self.status(), UsageStatus::Ready(s) if s.buckets.iter().any(|b| b.resets_at_ms.is_some_and(|at| at <= now_ms)));
        !self.missing && !self.refreshing && (old || reset)
    }
}

/// Every provider's usage; a provider absent from it has not answered yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageBoard {
    providers: BTreeMap<Provider, ProviderUsage>,
}

impl UsageBoard {
    pub fn apply(&mut self, provider: Provider, update: UsageUpdate) {
        if matches!(&update, UsageUpdate::Heard { usage } if usage.buckets.is_empty()) {
            return;
        }
        let entry = self.providers.entry(provider).or_default();
        match update {
            UsageUpdate::Refreshing => {
                entry.refreshing = true;
                // Asked again at each hover, OpenCode's row would come and go with every ask.
                entry.missing &= provider == Provider::OpenCode;
            }
            UsageUpdate::Fetched { at_ms, usage, no_limits } => {
                match usage {
                    Ok(mut next) => {
                        // A fetch whose optional tier lookup missed names no plan: the known one stays.
                        next.plan = next.plan.or_else(|| entry.limits.take().and_then(|old| old.plan));
                        (entry.limits, entry.error, entry.fetched_at_ms) = (Some(next), None, Some(at_ms));
                    }
                    Err(why) => {
                        if no_limits {
                            (entry.limits, entry.fetched_at_ms) = (None, None);
                        }
                        entry.error = Some(why);
                    }
                }
                (entry.answered_at_ms, entry.refreshing, entry.missing) = (Some(at_ms), false, false);
            }
            // A patch shows at once, yet leaves both times to the last full fetch, so staleness still asks for one.
            UsageUpdate::Heard { usage } => {
                let known = entry.limits.take().unwrap_or_default();
                // A failed fetch still outdates any limit the patch does not name.
                if known.buckets.iter().all(|old| usage.buckets.iter().any(|b| b.id == old.id)) {
                    entry.error = None;
                }
                (entry.limits, entry.missing) = (Some(known.merged(usage)), false);
            }
            UsageUpdate::Missing => *entry = ProviderUsage { missing: true, ..ProviderUsage::default() },
        }
    }

    /// A refresh of `provider` was asked: it reads refreshing until its answer, so a second hover before then asks
    /// nothing.
    pub fn asking(&mut self, provider: Provider) {
        self.providers.entry(provider).or_default().refreshing = true;
    }

    /// The connection every running fetch would have answered on was lost: none still reads as refreshing, so a hover
    /// asks again.
    pub fn reconnected(&mut self) {
        for entry in self.providers.values_mut() {
            entry.refreshing = false;
        }
    }

    pub fn get(&self, provider: Provider) -> Option<&ProviderUsage> {
        self.providers.get(&provider)
    }

    /// The providers the popover lists, in `Provider::ALL` order: every one that answered and is installed.
    pub fn shown(&self) -> impl Iterator<Item = (Provider, &ProviderUsage)> {
        Provider::ALL.into_iter().filter_map(|p| self.providers.get(&p).filter(|u| !u.missing).map(|u| (p, u)))
    }

    /// What a hover fetches: every provider never heard from, every installed one whose answer is stale, and OpenCode
    /// while its service did not run, which it may by now.
    pub fn stale(&self, now_ms: i64) -> Vec<Provider> {
        let asks =
            |p: &Provider| self.providers.get(p).is_none_or(|u| u.stale(now_ms) || *p == Provider::OpenCode && u.missing && !u.refreshing);
        Provider::ALL.into_iter().filter(asks).collect()
    }

    /// The highest severity of any installed provider's last limits at `now_ms`.
    pub fn severity(&self, now_ms: i64) -> Severity {
        self.shown().filter_map(|(_, u)| u.limits.as_ref().map(|l| l.severity(now_ms))).max().unwrap_or_default()
    }

    /// When the oldest answer shown was fetched: what "Updated … ago" stands for. A failed fetch's time never stands for
    /// limits a running CLI said.
    pub fn updated_at(&self) -> Option<i64> {
        self.shown().filter_map(|(_, u)| if u.limits.is_some() { u.fetched_at_ms } else { u.answered_at_ms }).min()
    }

    pub fn refreshing(&self) -> bool {
        self.shown().any(|(_, u)| u.refreshing)
    }
}

/// When `bucket` resets, as the popover says it from `now_ms` in the zone `offset_at` (UTC offset in minutes at an
/// instant): `Resets Today 23:00`, `Resets Wed, Dec 23, 18:30`; one with no timer says why.
pub fn reset_label(bucket: &UsageBucket, now_ms: i64, offset_at: &dyn Fn(i64) -> i32) -> String {
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some(at_ms) = bucket.resets_at_ms else {
        return if bucket.used_percent == 0 { "Full · no active timer".to_owned() } else { "No active timer".to_owned() };
    };
    if at_ms <= now_ms {
        return "Reset passed".to_owned();
    }
    let at_offset = offset_at(at_ms);
    let local = |ms: i64, offset: i32| LocalDateTime::from_epoch_secs(ms.div_euclid(1000), offset);
    let (Some(at), Some(now)) = (local(at_ms, at_offset), local(now_ms, offset_at(now_ms))) else { return String::new() };
    let time = format!("{:02}:{:02}", at.hour, at.minute);
    if (at.year, at.month, at.day) == (now.year, now.month, now.day) {
        return format!("Resets Today {time}");
    }
    // 1970-01-01 was a Thursday (index 4).
    let local_day = (at_ms.div_euclid(1000) + i64::from(at_offset) * 60).div_euclid(86_400);
    let weekday = WEEKDAYS[(local_day + 4).rem_euclid(7) as usize];
    let month = MONTHS.get(usize::from(at.month.saturating_sub(1))).copied().unwrap_or_default();
    format!("Resets {weekday}, {month} {}, {time}", at.day)
}

/// Where `now_ms` falls in a weekly limit's window: the share of it gone and which of its 7 days it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeeklyPace {
    /// 0–1.
    pub fraction: f32,
    /// 1-indexed.
    pub day: u8,
    pub days: u8,
}

impl WeeklyPace {
    pub fn label(&self) -> String {
        format!("Now: day {} of {}", self.day, self.days)
    }
}

/// The pace of a 7-day limit whose reset is ahead and within a week; any other limit has none.
pub fn weekly_pace(bucket: &UsageBucket, now_ms: i64) -> Option<WeeklyPace> {
    let at_ms = bucket.resets_at_ms.filter(|&at| bucket.window_ms == Some(WEEK_MS) && at > now_ms)?;
    let elapsed_ms = now_ms - (at_ms - WEEK_MS);
    if elapsed_ms < 0 {
        return None;
    }
    let fraction = (elapsed_ms as f64 / WEEK_MS as f64).clamp(0.0, 1.0) as f32;
    let day = (elapsed_ms / DAY_MS + 1).clamp(1, 7) as u8;
    Some(WeeklyPace { fraction, day, days: 7 })
}

/// Epoch milliseconds of an RFC 3339 instant (`2026-12-23T13:00:00+00:00`, `2026-12-19T21:52:07Z`, with or without
/// fractional seconds).
pub fn rfc3339_ms(value: &str) -> Option<i64> {
    let (date, rest) = value.split_once(['T', 't', ' '])?;
    let mut parts = date.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    let zone_at = rest.find(['Z', 'z', '+', '-'])?;
    let (clock, zone) = rest.split_at(zone_at);
    let mut clock = clock.splitn(3, ':');
    let hour = clock.next()?.parse().ok()?;
    let minute = clock.next()?.parse().ok()?;
    let seconds: f64 = clock.next().unwrap_or("0").parse().ok()?;
    if !(0.0..61.0).contains(&seconds) {
        return None;
    }
    let offset_min = match zone {
        "Z" | "z" => 0,
        _ => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let (h, m) = zone.get(1..)?.split_once(':')?;
            sign * (h.parse::<i32>().ok()? * 60 + m.parse::<i32>().ok()?)
        }
    };
    let minute_secs = LocalDateTime::new(year, month, day, hour, minute)?.to_epoch_secs(offset_min);
    Some(minute_secs * 1000 + (seconds * 1000.0).round() as i64)
}

#[cfg(test)]
mod tests;
