//! The sessions the user archived in the app: whether a scope reads them, and when one counts as back.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use chrono::DateTime;
use claude_code_manager_core::store::session_meta::Marks;
use rusqlite::Connection;

use crate::out::plural;

/// What a scope makes of the sessions the user archived. A spawned worker goes with the session it works for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Archived {
    #[default]
    Included,
    /// But for one named in `Scope::sessions`.
    LeftOut,
    Only,
}

impl Archived {
    /// The SQL that narrows `x_sessions`, sparing the sessions whose keys `named` lists.
    pub(crate) fn narrow(self, named: &str) -> String {
        match self {
            Archived::Included => String::new(),
            Archived::LeftOut => format!("update x_sessions set in_scope = 0, put_away = 1 where in_scope and archived and session not in ({named});"),
            Archived::Only => "update x_sessions set in_scope = 0 where in_scope and not archived;".to_owned(),
        }
    }
}

/// How many sessions that loaded `Archived::LeftOut` took out.
pub(crate) fn left_out(conn: &Connection) -> Result<usize> {
    let count = "select count(*) from x_sessions x join s_sessions s on s.key = x.session where x.put_away and s.error is null";
    Ok(conn.query_row(count, [], |r| r.get::<_, i64>(0))? as usize)
}

/// The line that says how many were left out, and how to have them.
pub(crate) fn coverage(left_out: usize) -> String {
    match left_out {
        0 => String::new(),
        n => format!("left out: {} · include them: --all\n", plural(n, "archived session", "archived sessions")),
    }
}

/// Each session's newest turn, epoch milliseconds, by the kinds the app's own list counts as one: what was typed or run, sent
/// by an agent, answered, stopped or failed. A recap, a system line or a summary is no news.
fn last_turns(conn: &Connection) -> Result<HashMap<i64, i64>> {
    let mut q = conn.prepare(
        "select session, max(ts) from s_turns
         where kind in ('user', 'assistant', 'command', 'bash', 'task', 'peer', 'interrupt', 'error') and ts is not null group by session",
    )?;
    let mut last = HashMap::new();
    for row in q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (session, ts) = row?;
        if let Ok(at) = DateTime::parse_from_rfc3339(&ts) {
            last.insert(session, at.timestamp_millis());
        }
    }
    Ok(last)
}

/// The newest turn of each owner and the workers that hide with it, by the owner's id; nothing with nothing archived.
/// `sessions` gives each stored session's key and id.
pub(crate) fn owners_turns<'a>(
    conn: &Connection,
    sessions: impl Iterator<Item = (i64, &'a str)>,
    marks: &Marks,
    parents: &'a BTreeMap<String, String>,
) -> Result<HashMap<&'a str, i64>> {
    let mut newest = HashMap::new();
    if marks.archived.is_empty() {
        return Ok(newest);
    }
    let last = last_turns(conn)?;
    for (key, id) in sessions {
        if let Some(&turn) = last.get(&key) {
            let at = newest.entry(marks.owner(id, parents)).or_insert(turn);
            *at = turn.max(*at);
        }
    }
    Ok(newest)
}
