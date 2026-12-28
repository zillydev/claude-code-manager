//! What an automation is doing, read without owning the scheduler and never changing it.
use super::{
    config::digest,
    history::Entry,
    plan::{Record, Slot},
    store::{Data, Store},
};
use crate::registry::Registry;
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{collections::BTreeSet, fs, path::PathBuf};
use uuid::Uuid;

/// What the scheduler marks a cancel that has not ended its processes within its grace.
pub const STUCK_CANCEL: &str = "stuck_cancel";

#[derive(Clone, Debug, Serialize)]
pub struct Automation {
    pub id: Uuid,
    pub name: String,
    pub space: String,
    pub path: PathBuf,
    pub record: Record,
    pub linked_repo: Option<Uuid>,
    pub next_slot: Option<Slot>,
    pub clock_error: bool,
    pub stale: bool,
    pub unapplied_edits: bool,
}

impl Automation {
    pub fn stuck_cancel(&self) -> bool {
        let active = self.record.active.as_ref();
        active.is_some_and(|run| run.extra.contains_key(STUCK_CANCEL))
    }
}

/// Every automation of `data` whose workspace is not archived.
pub fn snapshot(reg: &Registry, data: &Data, now: i64) -> Result<Vec<Automation>> {
    let mut automations = Vec::new();
    for (&id, record) in &data.automations {
        let Some(w) = reg.workspaces.get(&id).filter(|w| w.archived_at.is_none()) else {
            continue;
        };
        let unapplied_edits = record.applied.as_ref().is_some_and(|applied| {
            fs::read(w.path.join("automation.toml"))
                .map_or(true, |bytes| digest(&bytes) != applied.sha256)
        });
        let next_slot = match &record.applied {
            Some(applied) if record.enabled => {
                let from = record.consumed.unwrap_or(now).max(now);
                let from = chrono::DateTime::from_timestamp_millis(from)
                    .context("invalid schedule cursor")?;
                applied
                    .config
                    .next_slots(id, record.generation, from, 1)?
                    .pop()
            }
            _ => None,
        };
        automations.push(Automation {
            linked_repo: w.linked_repo,
            next_slot,
            id,
            name: w.name.clone(),
            space: w.space.clone(),
            path: w.path.clone(),
            clock_error: record.clock_error(now),
            stale: record.stale(now),
            unapplied_edits,
            record: record.clone(),
        });
    }
    Ok(automations)
}

pub fn runs(db: &Store, id: Uuid, limit: usize) -> Result<Vec<Entry>> {
    ensure!(db.contains(id)?, "not an automation");
    let mut seen = BTreeSet::new();
    let newest = db.history(id).entries()?.into_iter().rev();
    Ok(newest
        .filter(|e| seen.insert(e.run_id))
        .take(limit)
        .collect())
}

pub fn logs(db: &Store, run: Uuid, attempt: Option<u32>) -> Result<String> {
    for (id, r) in db.load()?.automations {
        let active = r.active.filter(|a| a.run_id == run).map(|a| a.attempt);
        let latest = match active {
            Some(n) => Some(n),
            None => {
                let entries = db.history(id).entries()?;
                entries
                    .iter()
                    .rev()
                    .find(|e| e.run_id == run)
                    .map(|e| e.attempt)
            }
        };
        if let Some(n) = latest {
            let log = db.log(id, run, attempt.unwrap_or(n));
            let bytes = fs::read(&log).with_context(|| format!("reading {}", log.display()))?;
            return Ok(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    anyhow::bail!("unknown run {run}")
}
