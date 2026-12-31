//! The daemon's memory on disk, so read-only queries work while it is stopped and a restart knows what it left: an
//! append-only journal per session (`<state>/journal/<id>.jsonl`, one `machine::Record` per line, each append opened
//! and closed on its own) and the live-hosting index (`<state>/live.json`), rewritten whole on each change.

mod prune;

use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use ccm_domain::session::Provider;
use serde::{Deserialize, Serialize};

use crate::machine::{Entry, Histories, Millis, Record, Recovered, listing};
use crate::protocol::{Listing, LsSpec, State};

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
        // Only the folder itself, since a state dir deleted under the daemon must stay deleted.
        match DirBuilder::new().mode(0o700).create(&self.dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let mut line = crate::protocol::line(&Record { at_ms, entry });
        line.push('\n');
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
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

    pub fn records(&self, session: &str) -> Vec<Record> {
        self.read(session)
            .map(|(records, _)| records)
            .unwrap_or_default()
    }

    fn read(&self, session: &str) -> io::Result<(Vec<Record>, bool)> {
        let text = std::fs::read_to_string(self.file(session))?;
        let mut complete = true;
        let records = text
            .lines()
            .filter_map(|line| {
                let parsed = serde_json::from_str(line);
                complete &= parsed.is_ok();
                parsed.ok()
            })
            .collect();
        Ok((records, complete))
    }

    pub fn load(&self) -> Vec<Recovered> {
        self.scan(None).resolve()
    }

    fn scan(&self, mut retention: Option<&mut prune::Retention>) -> Histories {
        let mut histories = Histories::default();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return histories;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                if let Some(plan) = &mut retention {
                    plan.incomplete = true;
                }
                continue;
            };
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|s| s.strip_suffix(".jsonl")) else {
                continue;
            };
            let Ok((records, complete)) = self.read(id) else {
                if let Some(plan) = &mut retention {
                    plan.incomplete = true;
                }
                continue;
            };
            if let Some(plan) = &mut retention {
                plan.observe(
                    id,
                    &records,
                    complete && entry.file_type().is_ok_and(|kind| kind.is_file()),
                );
            }
            histories.add(id.to_owned(), &records);
        }
        histories
    }

    pub fn offline(&self, now_ms: Millis, spec: LsSpec) -> Listing {
        let sessions = if spec.live {
            Vec::new()
        } else {
            self.load()
                .into_iter()
                .map(Recovered::into_session)
                .collect()
        };
        let mut list = listing(sessions.iter(), now_ms, spec);
        list.offline = true;
        list.free_disk_bytes = self
            .dir
            .ancestors()
            .skip(1)
            .find_map(crate::daemon::disk::free_bytes);
        list
    }

    pub fn write_index(&self, index: &Index) -> io::Result<()> {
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
            automation: None,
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
            .offline(0, Default::default())
            .sessions
            .into_iter()
            .map(|row| (row.session, row.state))
            .collect();
        let want = [
            ("failed", State::Failed),
            ("running", State::Failed),
            ("done", State::Cold),
            ("reaped", State::Cold),
        ];
        assert_eq!(states, want.map(|(id, s)| (id.to_owned(), s)));
    }
}
