//! Registry writers acquire the automation lock last. Readers see complete immutable snapshots.
use super::{
    config::Snapshot,
    history::Entry,
    plan::{Change, Decision, Outcome, Record, Slot},
    Extra,
};
use crate::{
    registry::RegistryStore,
    store::{json_file, paths::registry_json},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const VERSION: u64 = 1;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Data {
    pub version: u64,
    pub automations: BTreeMap<Uuid, Record>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            version: VERSION,
            automations: BTreeMap::new(),
            extra: Extra::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

pub(crate) fn sync_parent(file: &Path) -> Result<()> {
    let dir = file.parent().context("missing parent directory")?;
    fs::File::open(dir)?
        .sync_all()
        .with_context(|| format!("syncing {}", dir.display()))
}

impl Store {
    pub fn new(config: impl Into<PathBuf>) -> Self {
        Self { dir: config.into() }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("automations/automations.json")
    }

    /// The output of `run`'s attempt `n`, one stamped line after another.
    pub fn log(&self, id: Uuid, run: Uuid, n: u32) -> PathBuf {
        let logs = self
            .dir
            .join("automations")
            .join(id.to_string())
            .join("logs");
        logs.join(format!("{run}-try{n}.log"))
    }

    pub fn history(&self, id: Uuid) -> super::history::History {
        super::history::History::new(&self.dir, id)
    }

    pub fn load(&self) -> Result<Data> {
        let path = self.path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Data::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        #[derive(Deserialize)]
        struct Header {
            version: u64,
        }
        let version = serde_json::from_slice::<Header>(&bytes)
            .context("reading automations.json version")?
            .version;
        ensure!(
            version == VERSION,
            "unsupported automations.json version {version}, expected {VERSION}"
        );
        let data: Data = serde_json::from_slice(&bytes).context("parsing automations.json")?;
        for (id, record) in &data.automations {
            ensure!(
                !record.enabled || record.applied.is_some(),
                "enabled automation {id} has no applied configuration"
            );
        }
        Ok(data)
    }

    pub fn check_idle(&self, id: Uuid) -> Result<()> {
        ensure!(
            self.load()?
                .automations
                .get(&id)
                .is_none_or(|record| record.active.is_none()),
            "automation {id} has an active run"
        );
        Ok(())
    }

    pub fn contains(&self, id: Uuid) -> Result<bool> {
        Ok(self.load()?.automations.contains_key(&id))
    }

    fn update<T>(&self, change: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
        let path = self.path();
        json_file::locked(&path, || {
            let mut data = self.load()?;
            let before = data.clone();
            let result = change(&mut data)?;
            if before != data {
                json_file::save(&path, &data)?;
                sync_parent(&path)?;
            }
            Ok(result)
        })
    }

    pub(crate) fn draft(&self, id: Uuid) -> Result<()> {
        self.update(|data| {
            ensure!(
                data.automations.insert(id, Record::default()).is_none(),
                "duplicate automation {id}"
            );
            Ok(())
        })
    }

    pub fn clean_orphans(&self) -> Result<usize> {
        json_file::locked(&registry_json(&self.dir), || {
            let registry = RegistryStore::new(&self.dir).load()?;
            self.update(|data| {
                let before = data.automations.len();
                data.automations
                    .retain(|id, _| registry.workspaces.contains_key(id));
                Ok(before - data.automations.len())
            })
        })
    }

    pub(crate) fn enabled(&self, id: Uuid) -> Result<bool> {
        Ok(self.load()?.automations.get(&id).is_some_and(|r| r.enabled))
    }

    pub(crate) fn archive(&self, id: Uuid, pause: bool) -> Result<()> {
        if !self.path().try_exists()? {
            return Ok(());
        }
        self.update(|data| {
            if let Some(record) = data.automations.get_mut(&id) {
                ensure!(record.active.is_none(), "automation {id} has an active run");
                ensure!(
                    !record.enabled || pause,
                    "automation {id} is enabled. Use --force to pause and archive"
                );
                record.pause();
            }
            Ok(())
        })
    }

    pub(crate) fn unarchive(&self, id: Uuid, now: i64) -> Result<()> {
        if !self.path().try_exists()? {
            return Ok(());
        }
        self.update(|data| {
            if let Some(record) = data.automations.get_mut(&id) {
                record.unarchive(now);
            }
            Ok(())
        })
    }

    pub fn admitted<T>(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut Record) -> Result<T>,
    ) -> Result<T> {
        json_file::locked(&registry_json(&self.dir), || {
            let reg = RegistryStore::new(&self.dir).load()?;
            reg.admit_workspace(id)?;
            self.update(|data| {
                let record = data
                    .automations
                    .get_mut(&id)
                    .with_context(|| format!("{id} is not an automation"))?;
                change(record)
            })
        })
    }

    /// A transition on the current attempt never takes an earlier lock inside the callback.
    pub fn transition<T>(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut Record) -> Result<T>,
    ) -> Result<T> {
        self.update(|data| {
            change(
                data.automations
                    .get_mut(&id)
                    .context("unknown automation")?,
            )
        })
    }

    pub fn apply(&self, id: Uuid, snapshot: Snapshot, now: i64) -> Result<Record> {
        self.admitted(id, |record| {
            record.apply(snapshot, now)?;
            Ok(record.clone())
        })
    }

    pub fn enable(&self, id: Uuid, now: i64) -> Result<()> {
        self.admitted(id, |record| record.enable(now))
    }

    pub fn claim(&self, id: Uuid, slot: Slot, run: Uuid, now: i64) -> Result<Change> {
        self.admitted(id, |record| {
            let before = record.active.as_ref().map(|a| a.run_id);
            let change = record.offer(id, slot.clone(), run, now)?;
            let after = record.active.as_ref().map(|a| a.run_id);
            if let Some(slot) = change.superseded.clone() {
                // Either the pending run gave way, or a replacement that had no run yet.
                let run = before
                    .filter(|_| before != after)
                    .unwrap_or_else(Uuid::now_v7);
                let missed = Entry::unrun(run, slot, Outcome::Missed, now);
                record.unwritten.push(missed);
            }
            let outcome = match change.decision {
                Decision::Missed => Some(Outcome::Missed),
                Decision::Skipped => Some(Outcome::Skipped),
                Decision::Ignored | Decision::Claimed | Decision::CancelPrevious => None,
            };
            let row = outcome.map(|outcome| Entry::unrun(run, slot, outcome, now));
            record.unwritten.extend(row);
            Ok(change)
        })
    }

    /// Moves the rows `claim` left into the history, forgetting them only once they are on disk there.
    pub fn write_history(&self, id: Uuid) -> Result<()> {
        self.transition(id, |record| {
            let history = self.history(id);
            for row in &record.unwritten {
                history.append(row)?;
            }
            record.unwritten.clear();
            Ok(())
        })
    }

    pub fn claim_manual(&self, id: Uuid, run: Uuid) -> Result<()> {
        self.admitted(id, |record| record.manual(run))
    }
}
