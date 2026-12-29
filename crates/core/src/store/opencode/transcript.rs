//! A session as the app opens it, global find and previews over the same render, and where a fork of it is cut.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use rusqlite::OptionalExtension;
use uuid::Uuid;

use super::call::Media;
use super::ids::message_uuid;
use super::{db, read, Locator};
use crate::session::render::RenderedSession;
use crate::store::{turn_find, Generating, Hits, MessageFilters, MessagePreview, SearchFile};

/// The session at `path` with its pictures from `media`, the calls OpenCode is still running drawn or left out as
/// `generating` says.
pub fn open(path: &Path, project_label: String, generating: Generating, media: &Media) -> Result<RenderedSession> {
    let session = Locator::parse(path).ok_or_else(|| anyhow!("{} is not an OpenCode session (<database>/<session id>)", path.display()))?;
    let rendered = read::read_as(&session, generating, media)?.rendered;
    Ok(RenderedSession { project_label, ..rendered })
}

/// Global find over a session's turns as `open` draws them; `false` once the page is full.
pub(crate) fn search(sf: &SearchFile, f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let Some(session) = Locator::parse(&sf.path).filter(|s| may_hold(s, query_lower)) else { return true };
    let Ok(read) = read::read(&session) else { return true };
    turn_find::search(&sf.session_id, &read.rendered.turns, sf.only_uuids.as_deref(), f, query_lower, hits)
}

/// Whether a stored message or part of the session can hold `query_lower`, so that a session without it is not read.
fn may_hold(session: &Locator, query_lower: &str) -> bool {
    // A command draws with a slash its row lacks.
    let query = query_lower.trim_start_matches('/');
    // JSON escapes the first three, and SQLite ignores the case of ASCII letters alone.
    if query.is_empty() || !query.is_ascii() || query.contains(['"', '\\']) || query.contains(|c: char| c.is_control()) {
        return true;
    }
    // Nor does a compaction's row spell out the command it draws as.
    const HOLDS: &str = "select exists (select 1 from session_message where session_id = ?1 and data like ?2)
        or exists (select 1 from session_part where session_id = ?1 and data like ?2)
        or '/compact' like ?2 and exists (select 1 from session_message where session_id = ?1 and type = 'compaction')";
    // `%` and `_` in it match more than themselves, and the search proper sorts that out.
    let like = format!("%{query}%");
    db::snapshot(&session.db, |conn| conn.query_row(HOLDS, [&session.id, &like], |r| r.get(0))).unwrap_or(true)
}

/// Previews of the turns holding `wanted`.
pub(crate) fn previews(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, MessagePreview> {
    match Locator::parse(path).map(|session| read::read(&session)) {
        Some(Ok(read)) => turn_find::previews(&read.rendered.turns, wanted),
        _ => HashMap::new(),
    }
}

/// The message OpenCode forks `session` before, to keep the turn whose end is `point` (a reply's `fork_uuid`) and nothing
/// after it; `None` forks the whole session.
pub fn fork_before(session: &Locator, point: &str) -> Result<Option<String>> {
    const ENDS: &str = "select id, seq from session_message where session_id = ?1 and type = 'idle' order by seq desc";
    const AFTER: &str = "select id from session_message where session_id = ?1 and seq > ?2 order by seq limit 1";
    let found = db::snapshot(&session.db, |conn| {
        let ends = conn.prepare(ENDS)?.query_map([&session.id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
        let Some((_, seq)) = ends.into_iter().find(|(id, _)| message_uuid(id).to_string() == point) else { return Ok(None) };
        conn.query_row(AFTER, rusqlite::params![session.id, seq], |r| r.get(0)).optional().map(Some)
    })?;
    found.with_context(|| format!("no turn of {} ends at {point}", session.id))
}
