//! OpenCode's subagents: each is a session of its own whose row names the one that spawned it.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use rusqlite::OptionalExtension;

use super::call::{subagent, tool_name};
use super::ids::part_uuid;
use super::{db, is_plain, Locator};

/// A subagent's session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subagent {
    pub session: Locator,
    /// The session that spawned it: the one asked about, or another of its subagents.
    pub parent: String,
    pub title: Option<String>,
    /// The kind of agent it ran as.
    pub agent: Option<String>,
    /// The id the transcript gives the call that spawned it.
    pub call: Option<String>,
}

/// Every subagent below `session`, in the order they were spawned.
pub fn descendants(session: &Locator) -> Result<Vec<Subagent>> {
    // `union` drops a session met twice, so rows naming each other end.
    const BELOW: &str = "with recursive below(id) as (
            select id from session_v2 where parent_id = ?1 union select s.id from session_v2 s join below b on s.parent_id = b.id
        ) select s.id, s.parent_id, s.title, s.agent from session_v2 s join below b on b.id = s.id where s.id <> ?1 order by s.time_created, s.id";
    db::snapshot(&session.db, |conn| {
        let mut found: Vec<Subagent> = conn
            .prepare(BELOW)?
            .query_map([&session.id], |r| {
                let session = Locator { db: session.db.clone(), id: r.get(0)? };
                Ok(Subagent { session, parent: r.get(1)?, title: r.get(2)?, agent: r.get(3)?, call: None })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut calls: HashMap<String, HashMap<String, String>> = HashMap::new();
        for child in &mut found {
            if !calls.contains_key(&child.parent) {
                calls.insert(child.parent.clone(), spawning_calls(&db::messages(conn, &child.parent)?.0));
            }
            child.call = calls[&child.parent].get(&child.session.id).cloned();
        }
        Ok(found)
    })
}

/// A session a user can name, for a cache of what was read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub session: Locator,
    /// Epoch milliseconds.
    pub created: i64,
    /// Its own id and each of its subagents' with [`Locator::stamp`], by id: whatever changes in one of them moves them.
    pub stamps: Vec<(String, Option<i64>)>,
}

/// Every session of `db` a user can name, from one snapshot. None where OpenCode has not made the database yet.
pub fn listing(db: &Path) -> Result<Vec<Listed>> {
    const STAMPS: &str = "with recursive family(top, id) as (
            select id, id from session_v2 where parent_id is null
            union select f.top, s.id from session_v2 s join family f on s.parent_id = f.id
        ) select f.top, f.id, e.seq from family f left join event_sequence e on e.aggregate_id = f.id order by f.id";
    if !db.exists() {
        return Ok(Vec::new());
    }
    db::snapshot(db, |conn| {
        let mut stamps: HashMap<String, Vec<(String, Option<i64>)>> = HashMap::new();
        let mut stored = conn.prepare(STAMPS)?;
        let mut found = stored.query([])?;
        while let Some(r) = found.next()? {
            stamps.entry(r.get(0)?).or_default().push((r.get(1)?, r.get(2)?));
        }
        let listed = db::listed(conn)?.into_iter().map(|row| Listed {
            stamps: stamps.remove(&row.id).unwrap_or_default(),
            session: Locator { db: db.to_path_buf(), id: row.id },
            created: row.created,
        });
        Ok(listed.collect())
    })
}

/// The sessions of `db` whose turn is recorded as unfinished, each with when that turn began: what a service that starts
/// runs again. None where OpenCode has not made the database yet.
pub fn unfinished(db: &Path) -> Result<Vec<(String, i64)>> {
    if !db.exists() {
        return Ok(Vec::new());
    }
    const CLAIMED: &str = "select id, coalesce(time_busy, time_suspended) from session_v2 where time_suspended is not null order by id";
    db::snapshot(db, |conn| conn.prepare(CLAIMED)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
}

/// The call that spawned each subagent among a session's `messages`, by the subagent's session. A later call that names
/// the same one sent it a follow-up.
fn spawning_calls(messages: &[db::Message]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (m, part) in messages.iter().flat_map(|m| m.parts.iter().map(move |p| (m, p))) {
        let tool = tool_name(part.data["name"].as_str().unwrap_or_default());
        if let Some(child) = subagent(tool, &part.data["state"]) {
            out.entry(child.to_owned()).or_insert_with(|| part_uuid(&m.id, part.index).to_string());
        }
    }
    out
}

/// The session at the top of the chain that spawned `session`: itself when the user started it, or when that can't be read.
pub fn top_of(session: &Locator) -> Locator {
    // A parent that was deleted ends the chain at what it left.
    const PARENT: &str = "select p.id from session_v2 s join session_v2 p on p.id = s.parent_id where s.id = ?1";
    let top = db::snapshot(&session.db, |conn| {
        let mut chain = vec![session.id.clone()];
        while let Some(parent) = conn.query_row(PARENT, [&chain[chain.len() - 1]], |r| r.get::<_, String>(0)).optional()? {
            if chain.contains(&parent) {
                break;
            }
            chain.push(parent);
        }
        Ok(chain.pop())
    });
    let id = top.ok().flatten().unwrap_or_else(|| session.id.clone());
    Locator { db: session.db.clone(), id }
}

/// Every subagent of `db`, for a user who names one by its own id. None when it can't be read.
pub(crate) fn subagents(db: &Path) -> Vec<Locator> {
    let ids = db::snapshot(db, |conn| {
        conn.prepare("select id from session_v2 where parent_id is not null")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()
    });
    ids.unwrap_or_default().into_iter().filter(|id| is_plain(id)).map(|id| Locator { db: db.to_path_buf(), id }).collect()
}
