//! The source file is strict. Applied snapshots carry additional JSON fields through older readers.
use super::{cron::Cron, Extra};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use toml_edit::{Document, Item, Table};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub command: Vec<String>,
    #[serde(default)]
    pub schedule: Vec<Schedule>,
    #[serde(default)]
    pub policy: Policy,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub cron: String,
    pub name: Option<String>,
    pub timezone: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Schedule {
    pub fn clock(&self) -> Result<Cron> {
        Cron::parse(&self.cron, self.timezone.as_deref())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missed {
    Latest,
    Skip,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overlap {
    Skip,
    CancelPrevious,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wake {
    Full,
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub missed: Missed,
    pub max_lateness_ms: Option<i64>,
    pub overlap: Overlap,
    pub timeout_ms: i64,
    pub wake: Wake,
    pub prevent_sleep: bool,
    pub retries: u32,
    pub retry_delay_ms: i64,
    pub stale_after_ms: Option<i64>,
    #[serde(flatten)]
    pub extra: Extra,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            missed: Missed::Latest,
            max_lateness_ms: None,
            overlap: Overlap::Skip,
            timeout_ms: 3_600_000,
            wake: Wake::Full,
            prevent_sleep: true,
            retries: 0,
            retry_delay_ms: 900_000,
            stale_after_ms: None,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub config: Config,
    pub sha256: String,
    #[serde(flatten)]
    pub extra: Extra,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn line(text: &str, at: usize) -> usize {
    text.as_bytes()
        .iter()
        .take(at)
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

struct Section<'a> {
    text: &'a str,
    table: &'a Table,
    prefix: String,
}

impl Section<'_> {
    fn error(&self, key: &str, reason: impl std::fmt::Display) -> anyhow::Error {
        let at = self
            .table
            .key(key)
            .and_then(|k| k.span())
            .or_else(|| self.table.span())
            .map_or(0, |s| s.start);
        anyhow!(
            "automation.toml line {} ({}{key}): {reason}",
            line(self.text, at),
            self.prefix
        )
    }

    fn string(&self, key: &str) -> Result<Option<String>> {
        self.table
            .get(key)
            .map(|v| {
                v.as_str()
                    .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
                    .map(str::to_owned)
                    .ok_or_else(|| self.error(key, "expected a nonempty string"))
            })
            .transpose()
    }

    fn policy(&self) -> Result<Policy> {
        let mut p = Policy::default();
        for (key, value) in self.table.iter() {
            let duration = || {
                value
                    .as_str()
                    .and_then(duration_ms)
                    .ok_or_else(|| self.error(key, "expected a duration such as 15m or 1h"))
            };
            match key {
                "missed" => {
                    p.missed = match value.as_str() {
                        Some("latest") => Missed::Latest,
                        Some("skip") => Missed::Skip,
                        _ => return Err(self.error(key, "expected latest or skip")),
                    }
                }
                "overlap" => {
                    p.overlap = match value.as_str() {
                        Some("skip") => Overlap::Skip,
                        Some("cancel_previous") => Overlap::CancelPrevious,
                        _ => return Err(self.error(key, "expected skip or cancel_previous")),
                    }
                }
                "wake" => {
                    p.wake = match value.as_str() {
                        Some("any") => Wake::Any,
                        Some("full") => Wake::Full,
                        _ => return Err(self.error(key, "expected full or any")),
                    }
                }
                "prevent_sleep" => {
                    p.prevent_sleep = value
                        .as_bool()
                        .ok_or_else(|| self.error(key, "expected true or false"))?
                }
                "retries" => {
                    p.retries = value
                        .as_integer()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|&n| n < u32::MAX)
                        .ok_or_else(|| self.error(key, "expected a nonnegative retry count"))?
                }
                "timeout" => {
                    p.timeout_ms = duration()?;
                    if p.timeout_ms == 0 {
                        return Err(self.error(key, "timeout must be positive"));
                    }
                }
                "max_lateness" => p.max_lateness_ms = Some(duration()?),
                "retry_delay" => p.retry_delay_ms = duration()?,
                "stale_after" => p.stale_after_ms = Some(duration()?),
                _ => return Err(self.error(key, "unknown policy key")),
            }
        }
        Ok(p)
    }

    fn schedule(&self, now: DateTime<Utc>) -> Result<Schedule> {
        for (key, _) in self.table.iter() {
            if !matches!(key, "cron" | "timezone" | "name") {
                return Err(self.error(key, "unknown schedule key"));
            }
        }
        let s = Schedule {
            cron: self
                .string("cron")?
                .ok_or_else(|| self.error("cron", "missing cron"))?,
            name: self.string("name")?,
            timezone: self.string("timezone")?,
            extra: Extra::new(),
        };
        if let Some(zone) = &s.timezone {
            zone.parse::<chrono_tz::Tz>()
                .map_err(|_| self.error("timezone", format!("unknown IANA timezone {zone:?}")))?;
        }
        let clock = s
            .clock()
            .map_err(|e| self.error("cron", format!("{e:#}")))?;
        if clock.next(now, 1)?.is_empty() {
            return Err(self.error("cron", "no slot in the next ten years"));
        }
        Ok(s)
    }
}

fn duration_ms(mut s: &str) -> Option<i64> {
    let mut sum = 0i64;
    if s.is_empty() {
        return None;
    }
    while !s.is_empty() {
        let i = s.find(|c: char| !c.is_ascii_digit())?;
        let n = s[..i].parse::<i64>().ok()?;
        let (scale, size) = match &s[i..] {
            rest if rest.starts_with("ms") => (1, 2),
            rest => (
                match rest.as_bytes().first()? {
                    b's' => 1000,
                    b'm' => 60_000,
                    b'h' => 3_600_000,
                    b'd' => 86_400_000,
                    b'w' => 604_800_000,
                    _ => return None,
                },
                1,
            ),
        };
        sum = sum.checked_add(n.checked_mul(scale)?)?;
        s = s[i + size..].trim_start();
    }
    Some(sum)
}

impl Snapshot {
    pub fn parse(text: &str, now: DateTime<Utc>) -> Result<Self> {
        let doc = Document::parse(text).map_err(|e| {
            let at = e.span().map_or(0, |s| s.start);
            let n = line(text, at);
            let key = text
                .lines()
                .take(n)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .find_map(|s| s.split_once('=').map(|(k, _)| k.trim()))
                .unwrap_or("document");
            anyhow!("automation.toml line {n} ({key}): {}", e.message())
        })?;
        let root = Section {
            text,
            table: doc.as_table(),
            prefix: String::new(),
        };
        for (key, _) in root.table.iter() {
            if !matches!(key, "command" | "policy" | "schedule") {
                return Err(root.error(key, "unknown key"));
            }
        }
        let command = root
            .table
            .get("command")
            .and_then(Item::as_array)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| root.error("command", "expected a nonempty array of strings"))?;
        let command = command
            .iter()
            .enumerate()
            .map(|(i, value)| {
                value
                    .as_str()
                    .filter(|s| !s.contains('\0') && (i != 0 || !s.trim().is_empty()))
                    .map(str::to_owned)
                    .ok_or_else(|| root.error("command", format!("invalid argument {i}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut schedule = Vec::new();
        if let Some(item) = root.table.get("schedule") {
            let sections = item
                .as_array_of_tables()
                .ok_or_else(|| root.error("schedule", "expected [[schedule]]"))?;
            for (i, table) in sections.iter().enumerate() {
                schedule.push(
                    Section {
                        text,
                        table,
                        prefix: format!("schedule[{i}]."),
                    }
                    .schedule(now)?,
                );
            }
        }
        let policy = match root.table.get("policy") {
            None => Policy::default(),
            Some(item) => Section {
                text,
                table: item
                    .as_table()
                    .ok_or_else(|| root.error("policy", "expected [policy]"))?,
                prefix: "policy.".into(),
            }
            .policy()?,
        };
        Ok(Self {
            config: Config {
                command,
                schedule,
                policy,
                extra: Extra::new(),
            },
            sha256: digest(text.as_bytes()),
            extra: Extra::new(),
        })
    }
}

impl Config {
    pub fn summary(&self) -> Result<String> {
        if self.schedule.is_empty() {
            return Ok("Manual runs only".into());
        }
        self.schedule
            .iter()
            .map(|s| {
                let summary = s.clock()?.summary();
                Ok(match &s.name {
                    Some(name) => format!("{name} — {summary}"),
                    None => summary,
                })
            })
            .collect::<Result<Vec<_>>>()
            .map(|rows| rows.join("\n"))
    }
}

impl Config {
    /// Each schedule in a sentence, after its name.
    pub fn sentences(&self) -> Result<Vec<String>> {
        let named = |s: &Schedule| {
            let says = s.clock()?.sentence();
            Ok(match &s.name {
                Some(name) if self.schedule.len() > 1 => format!("{name}: {says}"),
                _ => says,
            })
        };
        self.schedule.iter().map(named).collect()
    }

    /// The whole schedule in a few words.
    pub fn brief(&self) -> Result<String> {
        match self.schedule.as_slice() {
            [] => Ok("manual".into()),
            [only] => Ok(only.clock()?.brief()),
            all => Ok(format!("{} schedules", all.len())),
        }
    }

    /// Only the newest due instant can catch up. The first matching schedule owns its name.
    pub fn latest_slot(
        &self,
        id: uuid::Uuid,
        generation: u64,
        after: DateTime<Utc>,
        through: DateTime<Utc>,
    ) -> Result<Option<super::plan::Slot>> {
        let mut latest: Option<super::plan::Slot> = None;
        for schedule in &self.schedule {
            if let Some(at) = schedule.clock()?.latest(after, through)? {
                if latest
                    .as_ref()
                    .is_none_or(|prior| prior.at_ms < at.timestamp_millis())
                {
                    latest = Some(super::plan::Slot::new(
                        id,
                        generation,
                        at.timestamp_millis(),
                        schedule.name.clone(),
                    ));
                }
            }
        }
        Ok(latest)
    }

    pub fn next_slots(
        &self,
        id: uuid::Uuid,
        generation: u64,
        after: DateTime<Utc>,
        count: usize,
    ) -> Result<Vec<super::plan::Slot>> {
        let mut all = Vec::new();
        for schedule in &self.schedule {
            for at in schedule.clock()?.next(after, count)? {
                all.push(super::plan::Slot::new(
                    id,
                    generation,
                    at.timestamp_millis(),
                    schedule.name.clone(),
                ));
            }
        }
        let mut slots = super::plan::coalesce(all);
        slots.truncate(count);
        Ok(slots)
    }
}
