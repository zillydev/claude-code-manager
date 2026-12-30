use super::{
    decode, json_file,
    model::{self, FileRef},
    paths, tags, Claim, Data, Note, RegistryStore, Todo, TodoStore, Version,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Bug,
    Feature,
}

impl Kind {
    pub(super) fn tags(self, mut values: Vec<String>) -> Result<Vec<String>> {
        values.push(
            match self {
                Self::Bug => "bug",
                Self::Feature => "feature",
            }
            .into(),
        );
        tags(&values)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct V1 {
    version: u64,
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    space: String,
    repo: Option<Uuid>,
    workspace: Option<Uuid>,
    kind: Kind,
    title: String,
    body: Option<String>,
    claimed_by: Option<Uuid>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    blocked_by: Vec<String>,
    #[serde(default)]
    attachments: Vec<String>,
    #[serde(default)]
    notes: Vec<OldNote>,
    #[serde(deserialize_with = "model::utc")]
    created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldNote {
    #[serde(deserialize_with = "model::utc")]
    at: DateTime<Utc>,
    text: String,
}

#[derive(Default, Debug, Serialize)]
pub struct Migration {
    pub migrated: bool,
    pub count: usize,
    pub released: Vec<String>,
}

fn backup(dir: &Path, bytes: &[u8]) -> Result<()> {
    let path = dir.join("todos.v1.json");
    if path.try_exists()? {
        ensure!(path.symlink_metadata()?.is_file() && fs::read(&path)?==bytes,"todos.v1.json differs from the source. Preserve both files and inspect before retrying");
    } else {
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path)?;
    }
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

impl TodoStore {
    pub fn migrate_v2(&self) -> Result<Migration> {
        let path = paths::todos_json(&self.dir);
        json_file::locked(&paths::registry_json(&self.dir), || {
            json_file::locked(&path, || {
                let reg = RegistryStore::new(&self.dir).load()?;
                if !path.try_exists()? {
                    return Ok(Migration::default());
                }
                let bytes = fs::read(&path)?;
                if serde_json::from_slice::<Version>(&bytes)?.version != 1 {
                    let mut data = decode(&bytes)?;
                    self.reconcile(&reg, &mut data)?;
                    return Ok(Migration {
                        count: data.items.len(),
                        ..Migration::default()
                    });
                }
                let source: V1 = serde_json::from_slice(&bytes).context("invalid v1 todos.json")?;
                ensure!(source.version == 1, "expected version 1");
                let now = Utc::now();
                let mut result = Migration {
                    migrated: true,
                    count: source.items.len(),
                    released: vec![],
                };
                let mut data = Data {
                    version: 2,
                    items: Vec::with_capacity(result.count),
                };
                for old in source.items {
                    ensure!(tags(&old.tags)? == old.tags, "invalid v1 tags");
                    let updated_at = old
                        .notes
                        .iter()
                        .map(|n| n.at)
                        .fold(old.created_at, Ord::max);
                    let mut t = Todo {
                        id: old.id,
                        space: old.space,
                        repo: old.repo,
                        workspace: old.workspace,
                        title: old.title,
                        body: old.body,
                        tags: old.kind.tags(old.tags)?,
                        blocked_by: old.blocked_by,
                        parent: None,
                        claimed_by: None,
                        done_by: None,
                        done_at: None,
                        completion: None,
                        ownership: Uuid::new_v4(),
                        revision: Uuid::new_v4(),
                        updated_by: None,
                        attachments: old
                            .attachments
                            .into_iter()
                            .map(|name| FileRef {
                                display_name: name.clone(),
                                name,
                            })
                            .collect(),
                        notes: old
                            .notes
                            .into_iter()
                            .map(|n| Note {
                                at: n.at,
                                text: n.text,
                                author: None,
                            })
                            .collect(),
                        created_at: old.created_at,
                        updated_at,
                    };
                    if let Some(workspace) = old.claimed_by {
                        let claim = Claim {
                            workspace,
                            session: None,
                            at: now,
                        };
                        if t.eligible(&reg, &claim) {
                            t.claimed_by = Some(claim);
                        } else {
                            result.released.push(t.id.clone());
                        }
                    }
                    data.items.push(t);
                }
                data.validate()?;
                backup(&self.dir, &bytes)?;
                json_file::save(&path, &data)?;
                Ok(result)
            })
        })
    }
}
