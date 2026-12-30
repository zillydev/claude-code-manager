use std::collections::{HashMap, HashSet};

use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::blobs;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

pub(super) fn check_session(s: Option<&str>) -> Result<()> {
    ensure!(
        s.is_none_or(|s| !s.is_empty() && s.trim() == s && !s.chars().any(char::is_control)),
        "invalid session ID"
    );
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub workspace: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(deserialize_with = "utc")]
    pub at: DateTime<Utc>,
}

impl Claim {
    pub fn actor(&self) -> Actor {
        Actor {
            workspace: Some(self.workspace),
            session: self.session.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FileRef {
    pub name: String,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<Actor>,
    #[serde(deserialize_with = "utc")]
    pub at: DateTime<Utc>,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Data {
    pub version: u64,
    pub items: Vec<Todo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Todo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub space: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Uuid>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<Claim>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_utc"
    )]
    pub done_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_by: Option<Actor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion: Option<Uuid>,
    pub ownership: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<Actor>,
    pub revision: Uuid,
    #[serde(deserialize_with = "utc")]
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<FileRef>,
    #[serde(deserialize_with = "utc")]
    pub created_at: DateTime<Utc>,
}

fn optional_utc<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
    #[derive(Deserialize)]
    struct Stamp(#[serde(deserialize_with = "utc")] DateTime<Utc>);
    Ok(Option::<Stamp>::deserialize(d)?.map(|s| s.0))
}

pub(super) fn utc<'de, D: serde::Deserializer<'de>>(input: D) -> Result<DateTime<Utc>, D::Error> {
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
    pub(super) fn touch(&mut self, actor: Option<Actor>) {
        self.revision = Uuid::new_v4();
        self.updated_at = Utc::now().max(
            self.updated_at
                .checked_add_signed(chrono::Duration::nanoseconds(1))
                .unwrap_or(self.updated_at),
        );
        self.updated_by = actor;
    }
    fn validate(&self) -> Result<()> {
        ensure!(lower_hex(&self.id, 6), "invalid todo id {:?}", self.id);
        ensure!(
            self.repo.is_none() || self.workspace.is_none(),
            "choose either repo or workspace"
        );
        ensure!(
            self.done_at.is_some() == self.done_by.is_some()
                && self.done_at.is_some() == self.completion.is_some(),
            "incomplete completion record"
        );
        if let Some(c) = &self.claimed_by {
            ensure!(self.done_at.is_none(), "done todo holds a claim");
            check_session(c.session.as_deref())?;
            ensure!(
                self.workspace
                    .is_none_or(|w| w == c.workspace && c.session.is_some()),
                "workspace claim requires its own session"
            );
        }
        for a in self
            .done_by
            .iter()
            .chain(&self.updated_by)
            .chain(self.notes.iter().filter_map(|n| n.author.as_ref()))
        {
            check_session(a.session.as_deref())?;
        }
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
        for file in &self.attachments {
            let name = &file.name;
            ensure!(
                !file.display_name.is_empty()
                    && !file.display_name.contains('/')
                    && !file.display_name.chars().any(char::is_control),
                "invalid attachment display name"
            );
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
            self.version == 2,
            "unsupported todos.json version {}",
            self.version
        );
        let mut by_id = HashMap::new();
        for (i, task) in self.items.iter().enumerate() {
            task.validate()
                .with_context(|| format!("invalid todo [{}]", task.id))?;
            ensure!(
                by_id.insert(&task.id, i).is_none(),
                "duplicate todo id {}",
                task.id
            );
        }
        for t in &self.items {
            if let Some(id) = &t.parent {
                ensure!(
                    lower_hex(id, 6) && id != &t.id,
                    "invalid parent {id:?} for [{}]",
                    t.id
                );
                let parent = &self.items[*by_id
                    .get(id)
                    .with_context(|| format!("missing parent [{id}] of [{}]", t.id))?];
                ensure!(
                    t.location() == parent.location(),
                    "todo [{}] must share its parent [{id}] scope",
                    t.id
                );
            }
        }
        ensure!(
            self.acyclic(&by_id, |t| t.parent.as_slice()),
            "todo parents form a cycle"
        );
        ensure!(
            self.acyclic(&by_id, |t| &t.blocked_by),
            "todo blockers form a cycle"
        );
        Ok(())
    }

    fn acyclic(&self, by_id: &HashMap<&String, usize>, edges: fn(&Todo) -> &[String]) -> bool {
        // Drain each graph independently. Missing blockers have no incoming edges to count.
        let mut incoming = vec![0usize; self.items.len()];
        let targets = |i: usize| {
            edges(&self.items[i])
                .iter()
                .filter_map(|id| by_id.get(id).copied())
        };
        for i in 0..self.items.len() {
            for j in targets(i) {
                incoming[j] += 1;
            }
        }
        let mut queue: Vec<_> = (0..self.items.len())
            .filter(|&i| incoming[i] == 0)
            .collect();
        let mut drained = 0;
        while let Some(i) = queue.pop() {
            drained += 1;
            for j in targets(i) {
                incoming[j] -= 1;
                if incoming[j] == 0 {
                    queue.push(j);
                }
            }
        }
        drained == self.items.len()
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
