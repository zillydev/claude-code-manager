use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{ensure, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;

use super::{migrate::Kind, title, Imported, Locks, Note, Target, Todo, TodoStore, Views};
use crate::store::paths::todos_json;

#[derive(Deserialize)]
struct Legacy {
    version: u64,
    #[serde(alias = "todos")]
    items: Vec<Item>,
}

#[derive(Deserialize, Hash, Eq, PartialEq)]
#[serde(untagged)]
enum Id {
    Text(String),
    Number(u64),
}

#[derive(Deserialize)]
struct Item {
    id: Id,
    #[serde(alias = "type")]
    kind: Kind,
    title: String,
    body: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    after: Vec<Id>,
    created: Option<String>,
    #[serde(default)]
    notes: Vec<LegacyNote>,
    wip: Option<String>,
}

#[derive(Deserialize)]
struct LegacyNote {
    date: Option<String>,
    text: String,
}

fn date(value: Option<&str>) -> DateTime<Utc> {
    let s = value.unwrap_or_default();
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc())
        .or_else(|| DateTime::parse_from_rfc3339(s).ok().map(|d| d.to_utc()))
        .unwrap_or_else(Utc::now)
}

fn key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn reaches(items: &[Todo], index: &HashMap<String, usize>, start: usize, end: usize) -> bool {
    let mut stack = vec![start];
    let mut seen = HashSet::new();
    while let Some(i) = stack.pop() {
        if i == end {
            return true;
        }
        if seen.insert(i) {
            stack.extend(items[i].blocked_by.iter().filter_map(|id| index.get(id)));
        }
    }
    false
}

impl TodoStore {
    pub fn import(&self, file: &Path, target: Target) -> Result<Imported> {
        let (result, _) = self.update(Locks::Both, |reg, data, blobs| {
            let (space, repo, workspace) = target.resolve(reg)?;
            let destination = todos_json(&self.dir);
            if destination.try_exists()? {
                ensure!(
                    destination.canonicalize()?
                        != file
                            .canonicalize()
                            .with_context(|| format!("resolving {}", file.display()))?,
                    "legacy input must be a different file from {}",
                    destination.display()
                );
            }
            let raw = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
            let input: serde_json::Value = serde_json::from_slice(&raw)
                .with_context(|| format!("parsing {}", file.display()))?;
            let centralized = ["items", "todos"]
                .iter()
                .filter_map(|key| input[*key].as_array())
                .flatten()
                .any(|item| item.get("space").is_some() || item.get("created_at").is_some());
            ensure!(
                input["version"] != 2 && !centralized,
                "{} looks like a centralized todos.json. Import expects a legacy .git/todos.json file.",
                file.display()
            );
            let legacy: Legacy = serde_json::from_value(input)
                .with_context(|| format!("parsing {}", file.display()))?;
            ensure!(
                legacy.version == 1,
                "unsupported legacy todos version {}",
                legacy.version
            );
            let mut titles = HashMap::new();
            for (i, t) in data.items.iter().enumerate() {
                if t.space == space && t.repo == repo && t.workspace == workspace {
                    titles.entry(key(&t.title)).or_insert(i);
                }
            }
            let mut ids = HashMap::new();
            let mut edges = vec![];
            let mut skipped = 0;
            let mut noted_legacy_claims = 0;
            let first = data.items.len();
            for item in legacy.items {
                ensure!(!ids.contains_key(&item.id), "duplicate legacy todo id");
                let name = key(&item.title);
                if let Some(&i) = titles.get(&name) {
                    ids.insert(item.id, i);
                    skipped += 1;
                    continue;
                }
                let i = data.items.len();
                titles.insert(name, i);
                ids.insert(item.id, i);
                edges.push(item.after);
                let mut notes: Vec<_> = item
                    .notes
                    .into_iter()
                    .filter(|n| !n.text.trim().is_empty())
                    .map(|n| Note {
                        author: None,
                        at: date(n.date.as_deref()),
                        text: n.text.trim().to_owned(),
                    })
                    .collect();
                if let Some(branch) = item.wip.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    notes.push(Note {
                        author: None,
                        at: Utc::now(),
                        text: format!("imported: legacy wip branch {branch}"),
                    });
                    noted_legacy_claims += 1;
                }
                data.items.push(Todo {
                    id: data.mint()?,
                    space: space.clone(),
                    repo,
                    workspace,
                    done_at: None,
                    done_by: None,
                    completion: None,
                    updated_at: Utc::now(),
                    updated_by: None,
                    ownership: uuid::Uuid::new_v4(),
                    revision: uuid::Uuid::new_v4(),
                    title: title(&item.title)?,
                    body: item.body,
                    tags: item.kind.tags(item.tags)?,
                    blocked_by: vec![],
                    parent: None,
                    claimed_by: None,
                    notes,
                    attachments: vec![],
                    created_at: date(item.created.as_deref()),
                });
            }
            let index = data
                .items
                .iter()
                .enumerate()
                .map(|(i, t)| (t.id.clone(), i))
                .collect();
            let mut remapped_edges = 0;
            for (i, after) in (first..).zip(edges) {
                for b in after {
                    let Some(&j) = ids.get(&b) else { continue };
                    if !data.items[i].blocked_by.contains(&data.items[j].id)
                        && !reaches(&data.items, &index, j, i)
                    {
                        let id = data.items[j].id.clone();
                        data.items[i].blocked_by.push(id);
                        remapped_edges += 1;
                    }
                }
            }
            let views = Views::new(reg, &blobs.dir, data);
            let added = data.items[first..].iter().map(|t| views.get(t)).collect();
            Ok(Imported {
                added,
                skipped,
                remapped_edges,
                noted_legacy_claims,
            })
        })?;
        Ok(result)
    }
}
