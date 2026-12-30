//! Each newline commits one transition. A torn suffix cannot absorb the next append.
use super::{
    plan::{Outcome, SessionLink, Slot},
    store::sync_parent,
    Extra,
};
use crate::store::json_file;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const KEEP: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Which run of its automation this is, from 1. `append` numbers it.
    #[serde(default)]
    pub number: u64,
    pub run_id: Uuid,
    pub attempt: u32,
    pub transition: String,
    pub at_ms: i64,
    pub slot: Option<Slot>,
    pub outcome: Option<Outcome>,
    #[serde(default)]
    pub sessions: Vec<SessionLink>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Entry {
    /// The one row of a slot that never ran.
    pub fn unrun(run_id: Uuid, slot: Slot, outcome: Outcome, at_ms: i64) -> Self {
        Self {
            number: 0,
            run_id,
            attempt: 1,
            transition: "settled".into(),
            at_ms,
            slot: Some(slot),
            outcome: Some(outcome),
            sessions: vec![],
            extra: Extra::new(),
        }
    }

    fn key(&self) -> (Uuid, u32, &str) {
        (self.run_id, self.attempt, &self.transition)
    }
}

/// The number `run` has in `entries`, or the next one while it has none.
pub fn number_of(entries: &[Entry], run: Uuid) -> u64 {
    let known = entries.iter().rev().find(|e| e.run_id == run);
    let next = || entries.iter().map(|e| e.number).max().unwrap_or_default() + 1;
    known.map_or_else(next, |e| e.number)
}

/// Rows written without a number take the next one, by run.
fn number(rows: &mut [Entry]) {
    let mut seen = HashMap::new();
    let mut last = 0;
    for row in rows {
        if row.number == 0 {
            row.number = *seen.entry(row.run_id).or_insert(last + 1);
        } else {
            seen.insert(row.run_id, row.number);
        }
        last = last.max(row.number);
    }
}

pub struct History {
    path: PathBuf,
}
impl History {
    pub fn new(config: &Path, id: Uuid) -> Self {
        Self {
            path: config
                .join("automations")
                .join(id.to_string())
                .join("runs.jsonl"),
        }
    }

    fn read(&self) -> Result<(Vec<Entry>, u64)> {
        let bytes = match fs::read(&self.path) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok((vec![], 0)),
            Err(e) => return Err(e.into()),
        };
        let valid = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
        let mut rows = Vec::new();
        for (i, line) in bytes[..valid].split_inclusive(|&b| b == b'\n').enumerate() {
            rows.push(
                serde_json::from_slice(line)
                    .with_context(|| format!("runs.jsonl line {}", i + 1))?,
            );
        }
        number(&mut rows);
        Ok((rows, valid as u64))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn entries(&self) -> Result<Vec<Entry>> {
        Ok(self.read()?.0)
    }

    /// The row is on disk once this answers, false when it was there already.
    pub fn append(&self, entry: &Entry) -> Result<bool> {
        json_file::locked(&self.path, || {
            let (entries, valid) = self.read()?;
            let mut file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?;
            let new = !entries.iter().any(|old| old.key() == entry.key());
            if new {
                let mut entry = entry.clone();
                entry.number = number_of(&entries, entry.run_id);
                let mut bytes = serde_json::to_vec(&entry)?;
                bytes.push(b'\n');
                if file.metadata()?.len() != valid {
                    file.set_len(valid)?;
                }
                file.write_all(&bytes)?;
            }
            // A row found here can be one whose writer died before its sync.
            file.sync_data()?;
            sync_parent(&self.path)?;
            Ok(new)
        })
    }

    fn rewrite(&self, rows: impl IntoIterator<Item = Entry>) -> Result<()> {
        let mut bytes = Vec::new();
        for row in rows {
            serde_json::to_writer(&mut bytes, &row)?;
            bytes.push(b'\n');
        }
        json_file::write_atomic(&self.path, &bytes)?;
        sync_parent(&self.path)
    }

    /// Rekey every transition of one attempt, including sessions whose provider ID arrives after settlement.
    pub fn rekey(&self, run_id: Uuid, attempt: u32, from: &str, to: &str) -> Result<bool> {
        json_file::locked(&self.path, || {
            let (mut rows, _) = self.read()?;
            let mut changed = false;
            for row in &mut rows {
                if row.run_id == run_id && row.attempt == attempt {
                    for link in &mut row.sessions {
                        changed |= link.rekey(attempt, from, to);
                    }
                }
            }
            if changed {
                self.rewrite(rows)?;
            }
            Ok(changed)
        })
    }

    pub fn compact(
        &self,
        unresolved: &HashSet<Uuid>,
        transcript_exists: impl Fn(&str) -> bool,
    ) -> Result<()> {
        json_file::locked(&self.path, || {
            let (rows, _) = self.read()?;
            let mut keep = HashSet::new();
            for entry in rows.iter().rev() {
                keep.insert(entry.run_id);
                if keep.len() == KEEP {
                    break;
                }
            }
            keep.extend(unresolved);
            for row in &rows {
                if !keep.contains(&row.run_id)
                    && row
                        .sessions
                        .iter()
                        .any(|s| transcript_exists(s.canonical_id.as_deref().unwrap_or(&s.session)))
                {
                    keep.insert(row.run_id);
                }
            }
            self.rewrite(rows.into_iter().filter(|row| keep.contains(&row.run_id)))
        })
    }
}
