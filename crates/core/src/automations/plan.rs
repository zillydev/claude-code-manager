//! Deterministic transitions over a persisted record. All times are supplied UTC epoch milliseconds.
use super::{
    config::{Missed, Overlap, Policy, Snapshot},
    history::Entry,
    Extra,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub const ON_TIME: i64 = 120_000;
const DAY: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub automation_id: Uuid,
    pub generation: u64,
    pub at_ms: i64,
    pub name: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Slot {
    pub fn key(&self) -> (Uuid, u64, i64) {
        (self.automation_id, self.generation, self.at_ms)
    }
    pub fn new(automation_id: Uuid, generation: u64, at_ms: i64, name: Option<String>) -> Self {
        Self {
            automation_id,
            generation,
            at_ms,
            name,
            extra: Extra::new(),
        }
    }

    pub fn expired(&self, policy: &Policy, now: i64) -> bool {
        let late = now.saturating_sub(self.at_ms);
        late > ON_TIME
            && (policy.missed == Missed::Skip
                || policy.max_lateness_ms.is_some_and(|limit| late > limit))
    }
}

pub fn coalesce(slots: impl IntoIterator<Item = Slot>) -> Vec<Slot> {
    let mut unique = BTreeMap::new();
    for slot in slots {
        unique.entry(slot.key()).or_insert(slot);
    }
    unique.into_values().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Pending,
    Running,
    Waiting,
    Settling,
    RetryWait,
    Canceling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Quiet,
    Attention,
    Failed,
    Canceled,
    Missed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub summary: String,
    pub key: Option<String>,
    pub outcome: Outcome,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub run_id: Uuid,
    pub at_ms: i64,
    pub report: Report,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLink {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_id: Option<String>,
    pub session: String,
    pub attempt: u32,
    #[serde(flatten)]
    pub extra: Extra,
}

impl SessionLink {
    pub fn rekey(&mut self, attempt: u32, from: &str, to: &str) -> bool {
        if self.attempt != attempt
            || self.canonical_id.as_deref() == Some(to)
            || (self.session != from && self.canonical_id.as_deref() != Some(from))
        {
            return false;
        }
        self.canonical_id = Some(to.to_owned());
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Replacement {
    // Scheduled replacements retain the on-disk shape of a slot.
    Scheduled(Slot),
    Manual {
        run_id: Uuid,
        slot: Option<String>,
        #[serde(flatten)]
        extra: Extra,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Active {
    #[serde(default)]
    pub manual_slot: Option<String>,
    #[serde(default)]
    pub settled_at: Option<i64>,
    #[serde(default)]
    pub reason: Option<String>,
    pub run_id: Uuid,
    pub slot: Option<Slot>,
    pub config: Snapshot,
    pub attempt: u32,
    pub phase: Phase,
    pub reports: Vec<Report>,
    pub sessions: Vec<SessionLink>,
    pub retry_at: Option<i64>,
    pub cancel_intent: bool,
    pub replacement: Option<Replacement>,
    pub outcome: Option<Outcome>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Active {
    fn new(run_id: Uuid, slot: Option<Slot>, config: Snapshot) -> Self {
        Self {
            run_id,
            manual_slot: None,
            settled_at: None,
            reason: None,
            slot,
            config,
            attempt: 1,
            phase: Phase::Pending,
            reports: vec![],
            sessions: vec![],
            retry_at: None,
            cancel_intent: false,
            replacement: None,
            outcome: None,
            extra: Extra::new(),
        }
    }
    fn unstarted(&self) -> bool {
        self.phase == Phase::Pending && self.attempt == 1
    }

    pub fn pending_expired(&self, now: i64) -> bool {
        self.unstarted()
            && self
                .slot
                .as_ref()
                .is_some_and(|slot| slot.expired(&self.config.config.policy, now))
    }

    fn cancel_for(&mut self, next: Replacement) -> Option<Replacement> {
        self.cancel_intent = true;
        self.retry_at = None;
        self.phase = Phase::Canceling;
        self.replacement.replace(next)
    }

    pub fn start(&mut self) -> Result<()> {
        ensure!(self.phase == Phase::Pending, "attempt is not pending");
        self.phase = Phase::Running;
        Ok(())
    }

    pub fn waiting(&mut self, waiting: bool) -> Result<()> {
        ensure!(
            matches!(self.phase, Phase::Running | Phase::Waiting),
            "attempt is not running"
        );
        self.phase = if waiting {
            Phase::Waiting
        } else {
            Phase::Running
        };
        Ok(())
    }

    pub fn settle(&mut self, outcome: Outcome) -> Result<()> {
        ensure!(
            !matches!(self.phase, Phase::Settling | Phase::RetryWait),
            "attempt already settled"
        );
        self.outcome = Some(if self.cancel_intent {
            Outcome::Canceled
        } else {
            outcome
        });
        self.phase = Phase::Settling;
        Ok(())
    }

    pub fn retry_due(&mut self, now: i64) -> bool {
        if self.phase != Phase::RetryWait {
            return false;
        }
        let Some(at) = self.retry_at.as_mut() else {
            return false;
        };
        *at = (*at).min(now.saturating_add(self.config.config.policy.retry_delay_ms));
        if now < *at {
            return false;
        }
        self.retry_at = None;
        self.attempt += 1;
        self.reports.clear();
        self.reason = None;
        self.settled_at = None;
        self.phase = Phase::Pending;
        self.outcome = None;
        true
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub enabled: bool,
    pub applied: Option<Snapshot>,
    pub generation: u64,
    pub consumed: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_enabled_at: Option<i64>,
    pub unresolved: Vec<Finding>,
    pub last_resolved_key: Option<String>,
    pub active: Option<Active>,
    /// Rows of slots that never ran, saved with the mark that consumed them until the history holds them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unwritten: Vec<Entry>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Ignored,
    Missed,
    Skipped,
    Claimed,
    CancelPrevious,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub decision: Decision,
    pub superseded: Option<Slot>,
}

impl Record {
    pub fn record_outcome(&mut self, active: &Active, now: i64) {
        let Some(outcome) = active.outcome else {
            return;
        };
        if matches!(outcome, Outcome::Quiet | Outcome::Attention) {
            if let Some(last) = self
                .unresolved
                .iter()
                .rev()
                .find(|f| f.report.outcome == Outcome::Failed)
            {
                self.last_resolved_key.clone_from(&last.report.key);
            }
            self.unresolved
                .retain(|f| f.report.outcome != Outcome::Failed);
        }
        if !matches!(outcome, Outcome::Attention | Outcome::Failed) {
            return;
        }
        let report = active
            .reports
            .iter()
            .rev()
            .find(|r| r.outcome == outcome)
            .cloned()
            .unwrap_or_else(|| Report {
                summary: active
                    .reason
                    .clone()
                    .unwrap_or_else(|| "automation failed".into()),
                outcome,
                key: None,
                extra: Extra::new(),
            });
        if self.unresolved.iter().any(|f| f.run_id == active.run_id)
            || report.key.as_ref().is_some_and(|key| {
                self.last_resolved_key.as_ref() == Some(key)
                    || self
                        .unresolved
                        .iter()
                        .any(|f| f.report.key.as_ref() == Some(key))
            })
        {
            return;
        }
        self.unresolved.push(Finding {
            run_id: active.run_id,
            at_ms: now,
            report,
            extra: Extra::new(),
        });
    }

    pub fn resolve_finding(&mut self, run: Uuid) {
        if let Some(index) = self.unresolved.iter().position(|f| f.run_id == run) {
            self.last_resolved_key = self.unresolved.remove(index).report.key;
        }
    }

    pub fn stale(&self, now: i64) -> bool {
        self.enabled
            && self
                .applied
                .as_ref()
                .and_then(|s| s.config.policy.stale_after_ms)
                .is_some_and(|age| {
                    self.last_success_at
                        .max(self.last_enabled_at)
                        .is_some_and(|last| now.saturating_sub(last) >= age)
                })
    }

    pub fn clock_error(&self, now: i64) -> bool {
        self.consumed.is_some_and(|at| at.saturating_sub(now) > DAY)
    }

    fn advance(&mut self, at: i64) {
        self.consumed = Some(self.consumed.map_or(at, |old| old.max(at)));
    }

    fn new_generation(&mut self) -> Result<()> {
        self.generation = self
            .generation
            .checked_add(1)
            .context("schedule generation exhausted")?;
        Ok(())
    }

    pub fn apply(&mut self, mut snapshot: Snapshot, now: i64) -> Result<()> {
        if let Some(old) = &self.applied {
            snapshot.extra.clone_from(&old.extra);
            snapshot.config.extra.clone_from(&old.config.extra);
            snapshot
                .config
                .policy
                .extra
                .clone_from(&old.config.policy.extra);
            for (entry, prior) in snapshot
                .config
                .schedule
                .iter_mut()
                .zip(&old.config.schedule)
            {
                entry.extra.clone_from(&prior.extra);
            }
        }
        if self
            .applied
            .as_ref()
            .is_none_or(|old| old.config.schedule != snapshot.config.schedule)
        {
            self.new_generation()?;
            self.advance(now);
        }
        self.applied = Some(snapshot);
        Ok(())
    }

    pub fn enable(&mut self, now: i64) -> Result<()> {
        ensure!(
            self.applied.is_some(),
            "apply an automation configuration first"
        );
        if self.clock_error(now) {
            self.new_generation()?;
            self.consumed = Some(now);
        } else {
            self.advance(now);
        }
        self.enabled = true;
        self.last_enabled_at = Some(now);
        Ok(())
    }

    pub fn pause(&mut self) {
        self.enabled = false;
        if let Some(run) = &mut self.active {
            if matches!(run.replacement, Some(Replacement::Scheduled(_))) {
                run.replacement = None;
            }
            if run.unstarted() {
                run.cancel_intent = true;
                run.phase = Phase::Canceling;
            }
        }
    }

    pub fn unarchive(&mut self, now: i64) {
        self.pause();
        self.advance(now);
    }

    pub fn manual(&mut self, run_id: Uuid) -> Result<()> {
        self.manual_with_slot(run_id, None)
    }

    pub fn manual_with_slot(&mut self, run_id: Uuid, slot: Option<String>) -> Result<()> {
        let config = self
            .applied
            .as_ref()
            .context("apply an automation configuration first")?;
        if let Some(active) = &mut self.active {
            ensure!(
                config.config.policy.overlap == Overlap::CancelPrevious
                    && !matches!(active.phase, Phase::Settling | Phase::Canceling),
                "automation has an active run"
            );
            active.cancel_for(Replacement::Manual {
                run_id,
                slot,
                extra: Extra::new(),
            });
        } else {
            let mut run = Active::new(run_id, None, config.clone());
            run.manual_slot = slot;
            self.active = Some(run);
        }
        Ok(())
    }

    /// Offer only the newest due slot. A superseded pending slot is recorded as missed.
    pub fn offer(&mut self, id: Uuid, slot: Slot, run_id: Uuid, now: i64) -> Result<Change> {
        ensure!(
            slot.automation_id == id,
            "slot belongs to another automation"
        );
        let mut change = Change {
            decision: Decision::Ignored,
            superseded: None,
        };
        if !self.enabled
            || self.generation != slot.generation
            || slot.at_ms > now
            || self.consumed.is_some_and(|mark| slot.at_ms <= mark)
        {
            return Ok(change);
        }
        let config = self.applied.clone().context("no applied configuration")?;
        self.advance(slot.at_ms);
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.unstarted() && a.slot.is_some())
        {
            change.superseded = self.active.take().and_then(|run| run.slot);
        }
        let policy = &config.config.policy;
        change.decision = if slot.expired(policy, now) {
            Decision::Missed
        } else if let Some(active) = &mut self.active {
            if policy.overlap == Overlap::Skip
                || active.phase == Phase::Settling
                || matches!(active.replacement, Some(Replacement::Manual { .. }))
            {
                Decision::Skipped
            } else {
                if let Some(Replacement::Scheduled(old)) =
                    active.cancel_for(Replacement::Scheduled(slot))
                {
                    change.superseded = Some(old);
                }
                Decision::CancelPrevious
            }
        } else {
            self.active = Some(Active::new(run_id, Some(slot), config));
            Decision::Claimed
        };
        Ok(change)
    }

    pub fn expire_pending(&mut self, now: i64) -> Result<bool> {
        let Some(active) = self.active.as_mut().filter(|a| a.pending_expired(now)) else {
            return Ok(false);
        };
        active.settle(Outcome::Missed)?;
        active.settled_at = Some(now);
        Ok(true)
    }

    /// Hand off the queued replacement only after the settlement has reached history.
    pub fn finish(&mut self, now: i64) -> Result<Option<Replacement>> {
        let active = self.active.as_mut().context("no active run")?;
        ensure!(active.phase == Phase::Settling, "attempt has no settlement");
        let outcome = active.outcome.context("missing outcome")?;
        let policy = &active.config.config.policy;
        if outcome == Outcome::Failed && active.attempt <= policy.retries && !active.cancel_intent {
            active.retry_at = Some(now.saturating_add(policy.retry_delay_ms));
            active.phase = Phase::RetryWait;
            return Ok(None);
        }
        if matches!(outcome, Outcome::Attention | Outcome::Quiet) {
            self.last_success_at = Some(now);
        }
        Ok(self.active.take().and_then(|a| a.replacement))
    }
}
