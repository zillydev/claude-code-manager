use super::{json_file, paths, Claim, Data, Registry, TodoStore};
use crate::registry::{ArchiveBlocker, Held};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    workspace: Uuid,
    archived_at: DateTime<Utc>,
    releases: Vec<Release>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    id: String,
    claim: Claim,
    ownership: Uuid,
    revision: Uuid,
    updated_at: DateTime<Utc>,
}

fn blockers(reg: &Registry, data: &Data, id: Uuid) -> Vec<ArchiveBlocker> {
    let mut result = vec![];
    for t in data.items.iter().filter(|t| t.done_at.is_none()) {
        let held = if t.workspace == Some(id) {
            Held::Scoped
        } else if let Some(c) = t.claimed_by.as_ref().filter(|c| c.workspace == id) {
            Held::Claimed {
                repo: t.repo.map(|id| {
                    reg.repos
                        .get(&id)
                        .map(|r| r.name.clone())
                        .unwrap_or_else(|| id.to_string())
                }),
                session: c.session.clone(),
            }
        } else {
            continue;
        };
        result.push(ArchiveBlocker {
            id: t.id.clone(),
            title: t.title.clone(),
            held,
        });
    }
    result.sort_by_key(|b| matches!(b.held, Held::Claimed { .. }));
    result
}

impl TodoStore {
    pub fn archive_blockers(&self, id: Uuid) -> Result<Vec<ArchiveBlocker>> {
        self.read(|reg, data, _| {
            // A forced archive keeps its own todos open, so an archived workspace has nothing left to refuse.
            let archived = reg.workspaces.get(&id).is_some_and(|w| w.archived_at.is_some());
            Ok(if archived { Vec::new() } else { blockers(reg, data, id) })
        })
    }

    pub(super) fn intent(&self) -> PathBuf {
        self.dir.join("todos.archive.json")
    }

    pub(super) fn project_releases(&self, reg: &Registry, data: &mut Data) -> Result<bool> {
        if !self.intent().try_exists()? {
            return Ok(false);
        }
        let intent: Intent = serde_json::from_slice(&fs::read(self.intent())?)?;
        if reg
            .workspaces
            .get(&intent.workspace)
            .is_some_and(|w| w.archived_at != Some(intent.archived_at))
        {
            return Ok(false);
        }
        let mut changed = false;
        for release in intent.releases {
            if let Some(t) = data
                .items
                .iter_mut()
                .find(|t| t.id == release.id && t.claimed_by.as_ref() == Some(&release.claim))
            {
                t.claimed_by = None;
                t.updated_at = t.updated_at.max(release.updated_at);
                t.updated_by = None;
                t.ownership = release.ownership;
                t.revision = release.revision;
                changed = true;
            }
        }
        Ok(changed)
    }

    pub(super) fn reconcile(&self, reg: &Registry, data: &mut Data) -> Result<()> {
        if self.intent().try_exists()? {
            if self.project_releases(reg, data)? {
                data.validate()?;
                json_file::save(&paths::todos_json(&self.dir), data)?;
            }
            fs::remove_file(self.intent())?;
        }
        Ok(())
    }

    // The registry lock keeps a restore from reviving an interrupted archive's claims.
    pub(crate) fn recover(&self, reg: &Registry) -> Result<()> {
        if self.intent().try_exists()? {
            json_file::locked(&paths::todos_json(&self.dir), || {
                self.reconcile(reg, &mut self.load()?)
            })?;
        }
        Ok(())
    }

    pub(crate) fn archive(
        &self,
        reg: &Registry,
        id: Uuid,
        at: DateTime<Utc>,
        force: bool,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<Vec<ArchiveBlocker>> {
        let path = paths::todos_json(&self.dir);
        json_file::locked(&path, || {
            let mut data = self.load()?;
            self.reconcile(reg, &mut data)?;
            if !force {
                let held = blockers(reg, &data, id);
                if !held.is_empty() {
                    return Ok(held);
                }
            }
            let mut releases = vec![];
            for t in &mut data.items {
                if let Some(claim) = t.claimed_by.take_if(|c| c.workspace == id) {
                    t.ownership = Uuid::new_v4();
                    t.touch(None);
                    releases.push(Release {
                        id: t.id.clone(),
                        claim,
                        ownership: t.ownership,
                        revision: t.revision,
                        updated_at: t.updated_at,
                    });
                }
            }
            if releases.is_empty() {
                commit()?;
                return Ok(vec![]);
            }
            data.validate()?;
            json_file::save(
                &self.intent(),
                &Intent {
                    workspace: id,
                    archived_at: at,
                    releases,
                },
            )?;
            commit()?;
            json_file::save(&path, &data)
                .and_then(|()| Ok(fs::remove_file(self.intent())?))
                .context("workspace archived. Retry archive to finish releasing claims")?;
            Ok(vec![])
        })
    }
}
