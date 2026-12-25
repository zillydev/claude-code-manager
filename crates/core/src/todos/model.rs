use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::blobs;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bug,
    Feature,
}

impl FromStr for Kind {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        match value {
            "bug" => Ok(Self::Bug),
            "feature" => Ok(Self::Feature),
            _ => bail!("expected bug or feature"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    #[serde(deserialize_with = "utc")]
    pub at: DateTime<Utc>,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Data {
    pub version: u64,
    pub items: Vec<Todo>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Todo {
    pub id: String,
    pub space: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Uuid>,
    pub kind: Kind,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    #[serde(deserialize_with = "utc")]
    pub created_at: DateTime<Utc>,
}

fn utc<'de, D: serde::Deserializer<'de>>(input: D) -> Result<DateTime<Utc>, D::Error> {
    use serde::de::Error;
    let raw = String::deserialize(input)?;
    let value = DateTime::parse_from_rfc3339(&raw).map_err(D::Error::custom)?;
    if value.offset().local_minus_utc() != 0 {
        return Err(D::Error::custom("todo timestamps must be UTC"));
    }
    Ok(value.to_utc())
}

pub(super) fn title(text: &str) -> Result<String> {
    ensure!(
        !text.chars().any(char::is_control) && !text.trim().is_empty(),
        "title must be non-empty and contain no control characters"
    );
    Ok(text.trim().to_owned())
}

pub(super) fn tags(values: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for raw in values {
        let tag = raw.trim().trim_start_matches('#').to_lowercase();
        ensure!(
            !tag.is_empty()
                && !raw.chars().any(char::is_control)
                && !tag.chars().any(|c| c == ',' || c.is_whitespace()),
            "invalid tag {raw:?}"
        );
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    Ok(out)
}

pub(super) fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(super) fn reference(s: &str) -> Result<String> {
    let raw = s
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .unwrap_or(s);
    ensure!(
        (4..=6).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid todo reference {s:?}, use 4–6 hex digits"
    );
    Ok(raw.to_ascii_lowercase())
}

impl Todo {
    fn validate(&self) -> Result<()> {
        ensure!(lower_hex(&self.id, 6), "invalid todo id {:?}", self.id);
        ensure!(
            self.repo.is_none() || self.workspace.is_none(),
            "choose either repo or workspace"
        );
        crate::registry::validate_space_name(&self.space)?;
        ensure!(title(&self.title)? == self.title, "untrimmed title");
        if let Some(body) = &self.body {
            ensure!(
                !body
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
                "invalid control character in body"
            );
        }
        ensure!(tags(&self.tags)? == self.tags, "invalid or duplicate tags");
        for n in &self.notes {
            ensure!(
                !n.text.is_empty() && n.text.trim() == n.text,
                "note must be non-empty and trimmed"
            );
        }
        let mut seen = HashSet::new();
        for name in &self.attachments {
            ensure!(
                blobs::valid_name(name) && seen.insert(name),
                "invalid or duplicate attachment {name:?}"
            );
        }
        seen.clear();
        for id in &self.blocked_by {
            ensure!(id != &self.id, "todo cannot block itself");
            ensure!(
                lower_hex(id, 6) && seen.insert(id),
                "invalid or duplicate blocker {id:?}"
            );
        }
        Ok(())
    }
}

impl Data {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "unsupported todos.json version {}",
            self.version
        );
        let mut incoming = HashMap::new();
        for task in &self.items {
            task.validate()
                .with_context(|| format!("invalid todo [{}]", task.id))?;
            ensure!(
                incoming.insert(&task.id, 0usize).is_none(),
                "duplicate todo id {}",
                task.id
            );
        }
        // Count edges toward blockers. Missing endpoints have no edges to drain.
        for task in &self.items {
            for id in &task.blocked_by {
                if let Some(n) = incoming.get_mut(id) {
                    *n += 1;
                }
            }
        }
        let by_id: HashMap<_, _> = self.items.iter().map(|t| (&t.id, t)).collect();
        let mut queue: Vec<_> = self.items.iter().filter(|t| incoming[&t.id] == 0).collect();
        let mut drained = 0;
        while let Some(task) = queue.pop() {
            drained += 1;
            for id in &task.blocked_by {
                if let Some(n) = incoming.get_mut(id) {
                    *n -= 1;
                    if *n == 0 {
                        queue.push(by_id[id]);
                    }
                }
            }
        }
        ensure!(drained == self.items.len(), "todo blockers form a cycle");
        Ok(())
    }

    pub fn resolve(&self, query: &str) -> Result<usize> {
        let key = reference(query)?;
        let hits: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, t)| t.id.starts_with(&key))
            .collect();
        match hits.as_slice() {
            [] => bail!("todo {query:?} not found"),
            [(i, _)] => Ok(*i),
            _ => {
                let rows = hits
                    .iter()
                    .map(|(_, t)| {
                        format!(
                            "[{}] space={} target={} {}",
                            t.id,
                            t.space,
                            t.repo
                                .or(t.workspace)
                                .map_or_else(|| "null".into(), |p| p.to_string()),
                            t.title
                        )
                    })
                    .collect::<Vec<_>>();
                bail!("ambiguous todo {query:?}:\n{}", rows.join("\n"))
            }
        }
    }

    pub fn mint(&self) -> Result<String> {
        for _ in 0..1000 {
            let id = Uuid::new_v4().simple().to_string()[..6].to_owned();
            if !self
                .items
                .iter()
                .any(|t| t.id == id || t.blocked_by.contains(&id))
            {
                return Ok(id);
            }
        }
        bail!("failed to generate a unique todo id")
    }

    pub fn blockers(&self, refs: &[String]) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for r in refs {
            let id = &self.items[self.resolve(r)?].id;
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        Ok(ids)
    }
}
