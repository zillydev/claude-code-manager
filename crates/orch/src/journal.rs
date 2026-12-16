//! The daemon's memory on disk, so read-only queries work while it is stopped and a restart knows what it left: an
//! append-only journal per session (`<state>/journal/<id>.jsonl`, one `machine::Record` per line, each append opened
//! and closed on its own) and the live-hosting index (`<state>/live.json`), rewritten whole on each change.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ccm_domain::session::Provider;
use serde::{Deserialize, Serialize};

use crate::machine::{Entry, Millis, Record, Recovered, fold};
use crate::protocol::{Listing, Row, State};

pub struct Journal {
    dir: PathBuf,
    index: PathBuf,
}

/// One warm session in the live-hosting index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Live {
    pub session: String,
    pub provider: Provider,
    pub state: State,
    pub pgid: Option<i32>,
}

/// The index: which daemon hosts what.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    pub pid: u32,
    pub sessions: Vec<Live>,
}

impl Journal {
    pub fn new(state_dir: &Path) -> Journal {
        Journal {
            dir: state_dir.join("journal"),
            index: state_dir.join("live.json"),
        }
    }

    fn file(&self, session: &str) -> PathBuf {
        self.dir.join(format!("{session}.jsonl"))
    }

    pub fn append(&self, session: &str, at_ms: Millis, entry: Entry) -> io::Result<()> {
        let rekey = matches!(entry, Entry::Rekeyed { .. } | Entry::RekeyedFrom { .. });
        std::fs::create_dir_all(&self.dir)?;
        let mut line = crate::protocol::line(&Record { at_ms, entry });
        line.push('\n');
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.file(session))?;
        file.write_all(line.as_bytes())?;
        if rekey {
            file.sync_data()?;
        }
        Ok(())
    }

    /// The rename commits the history and its alias together. Before it, the alias points to itself.
    pub fn rekey(&self, from: &str, to: &str, at_ms: Millis) -> io::Result<()> {
        if from == to {
            return Ok(());
        }
        if self.file(to).try_exists()? {
            // Keep both histories when the native id already has a journal.
            return self.append(from, at_ms, Entry::Rekeyed { to: to.to_owned() });
        }
        let entry = Entry::RekeyedFrom {
            from: from.to_owned(),
        };
        self.append(from, at_ms, entry)?;
        std::fs::rename(self.file(from), self.file(to))
    }

    /// Every session's records, oldest first; a line that does not parse is skipped.
    pub fn records(&self, session: &str) -> Vec<Record> {
        let text = std::fs::read_to_string(self.file(session)).unwrap_or_default();
        text.lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// Every journaled session's last known shape.
    pub fn load(&self) -> Vec<Recovered> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let ids = entries.filter_map(Result::ok).filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".jsonl")
                .map(str::to_owned)
        });
        fold(ids.map(|id| {
            let records = self.records(&id);
            (id, records)
        }))
    }

    /// `ls` with no daemon running: every journaled session, cold; one whose turn or question its daemon cut off, or
    /// whose last turn failed while its host still ran, reads as failed.
    pub fn offline(&self, now_ms: Millis) -> Listing {
        let sessions = self
            .load()
            .into_iter()
            .map(|r| Row {
                // A reaped or closed failed session reads cold, as a live `ls` lists it.
                state: if r.cut_off().is_some()
                    || r.last == State::Failed
                    || (r.last == State::BackgroundWork && r.failure.is_some())
                {
                    State::Failed
                } else {
                    State::Cold
                },
                session: r.session,
                parent: r.parent,
                provider: r.provider,
                model: r.model,
                effort: r.effort,
                elapsed_ms: now_ms.saturating_sub(r.at_ms),
                step: None,
                background: 0,
                rss_bytes: None,
                cwd: r.cwd,
                branch: None,
            })
            .collect();
        Listing {
            sessions,
            worker_bytes: 0,
            free_disk_bytes: None,
            offline: true,
        }
    }

    pub fn write_index(&self, index: &Index) -> io::Result<()> {
        std::fs::create_dir_all(self.index.parent().unwrap_or(Path::new(".")))?;
        let tmp = ccm_core::persist::tmp_path(&self.index, std::process::id());
        ccm_core::persist::write_via(&tmp, &self.index, crate::protocol::line(index).as_bytes())
    }

    pub fn read_index(&self) -> Index {
        std::fs::read_to_string(&self.index)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn offline_ls_reads_a_failed_turn_behind_background_work_as_failed() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::new(dir.path());
        let spawned = || Entry::Spawned {
            provider: Provider::Claude,
            cwd: "/w".into(),
            model: None,
            effort: None,
            parent: None,
        };
        let state = |state| Entry::State { state };
        let failed = || Entry::Failed {
            why: "rate limited".into(),
        };
        let sessions = [
            (
                "done",
                vec![state(State::Running), state(State::BackgroundWork)],
            ),
            (
                "failed",
                vec![
                    state(State::Running),
                    failed(),
                    state(State::BackgroundWork),
                ],
            ),
            (
                "reaped",
                vec![
                    state(State::Running),
                    failed(),
                    state(State::Failed),
                    Entry::Reaped,
                    state(State::Cold),
                ],
            ),
            ("running", vec![state(State::Running)]),
        ];
        for (id, entries) in sessions {
            for entry in std::iter::once(spawned()).chain(entries) {
                journal.append(id, 0, entry).unwrap();
            }
        }
        let states: Vec<(String, State)> = journal
            .offline(0)
            .sessions
            .into_iter()
            .map(|row| (row.session, row.state))
            .collect();
        let want = [
            ("done", State::Cold),
            ("failed", State::Failed),
            ("reaped", State::Cold),
            ("running", State::Failed),
        ];
        assert_eq!(states, want.map(|(id, s)| (id.to_owned(), s)));
    }
}
