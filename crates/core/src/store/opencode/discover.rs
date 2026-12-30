//! OpenCode sessions as sidebar rows, read from its one database: the sessions' own rows on every look, and what a row
//! needs of a session's messages again only once the session changed.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use super::call::tool_name;
use super::db::{self, Row, COPIED};
use super::ids::message_uuid;
use super::{read, registered, Home, Locator};
use crate::session::summary::{pick_title, truncate_title, SessionSummary};
use crate::store::{paths, ActivitySample, External, Found, Provider};

/// What a row needs of one session's messages.
#[derive(Debug, Clone, Default, PartialEq)]
struct Facts {
    latest_prompt: Option<String>,
    /// Epoch milliseconds of the newest sign of life: the last turn's end, or the last thing a running one stored.
    last_event: Option<i64>,
    /// The context the last request filled, unless a compaction emptied it since.
    context: u64,
    /// The last reply's model and effort.
    ran: Option<(String, Option<String>)>,
    tools: HashMap<String, usize>,
    fork: Option<Fork>,
}

/// Where a fork left its parent.
#[derive(Debug, Clone, Default, PartialEq)]
struct Fork {
    /// The last message it copied that draws under its id: that id, and the parent's original's while the parent is there.
    boundary: Option<String>,
    parents: Option<String>,
    /// The first prompt typed after it.
    label: Option<String>,
}

fn load_facts(conn: &Connection, row: &Row) -> rusqlite::Result<Facts> {
    let end = row.end(conn)?;
    let one = |sql: &str| conn.query_row(sql, params![row.id, end], |r| r.get::<_, Option<String>>(0)).optional().map(Option::flatten);
    let json = |found: Option<String>| found.and_then(|text| serde_json::from_str::<Value>(&text).ok()).unwrap_or(Value::Null);
    const PROMPT: &str = "iif(m.type = 'skill', '/' || json_extract(m.data, '$.name'), json_extract(m.data, '$.text'))";
    let latest_prompt = one(&format!(
        "select {PROMPT} from session_message m where m.session_id = ?1 and m.seq < ?2 and m.type in ('user', 'skill')
            and trim({PROMPT}, char(9, 10, 13, 32)) <> '' order by m.seq desc limit 1"
    ))?;
    let model = one("select json_extract(data, '$.model') from session_message where session_id = ?1 and seq < ?2
        and type = 'assistant' order by seq desc limit 1")?;
    let tokens = one("select json_extract(m.data, '$.tokens') from session_message m where m.session_id = ?1 and m.seq < ?2
        and m.type = 'assistant' and json_extract(m.data, '$.tokens.input') + json_extract(m.data, '$.tokens.cache.read')
            + json_extract(m.data, '$.tokens.cache.write') > 0
        and m.seq > coalesce((select max(c.seq) from session_message c where c.session_id = ?1 and c.type = 'compaction'
            and json_extract(c.data, '$.status') = 'completed'), -1) order by m.seq desc limit 1")?;
    let last_event: Option<i64> = match row.idle.filter(|_| !row.running()) {
        Some(idle) => Some(idle),
        None => conn.query_row(
            "select max(m.time_updated, coalesce((select max(p.time_updated) from session_part p where p.message_id = m.id), 0))
                from session_message m where m.session_id = ?1 and m.type in ('user', 'assistant', 'synthetic', 'idle')
                order by m.seq desc limit 1",
            [&row.id],
            |r| r.get(0),
        ).optional()?,
    };
    let fork = row.forked_from.as_deref().map(|parent| load_fork(conn, row, parent, end)).transpose()?;
    Ok(Facts {
        latest_prompt,
        last_event,
        context: read::usage(&json(tokens)).as_ref().map_or(0, read::context),
        ran: read::ran_on(&json(model)),
        tools: tools(conn, &row.id, end)?,
        fork,
    })
}

/// How often the session called each tool, without the calls it copied from its parent.
fn tools(conn: &Connection, id: &str, end: i64) -> rusqlite::Result<HashMap<String, usize>> {
    let mut stored = conn.prepare(&format!(
        "select json_extract(p.data, '$.name') from session_part p join session_message m on m.id = p.message_id
            where p.session_id = ?1 and p.type = 'tool' and m.seq < ?2 and not {COPIED}
        union all
        select json_extract(c.value, '$.name') from session_message m, json_each(m.data, '$.content') c
            where m.session_id = ?1 and m.type = 'assistant' and m.seq < ?2 and json_extract(c.value, '$.type') = 'tool' and not {COPIED}"
    ))?;
    let mut out = HashMap::new();
    for name in stored.query_map(params![id, end], |r| r.get::<_, Option<String>>(0))? {
        if let Some(name) = name? {
            *out.entry(tool_name(&name).to_owned()).or_insert(0) += 1;
        }
    }
    Ok(out)
}

fn load_fork(conn: &Connection, row: &Row, parent: &str, end: i64) -> rusqlite::Result<Fork> {
    let copied: Option<(String, i64)> = conn
        .query_row(
            &format!(
                "select m.id, m.seq from session_message m where m.session_id = ?1 and m.seq < ?2 and {COPIED}
                    and case m.type when 'user' then 1 when 'shell' then 1 when 'skill' then 1
                        when 'assistant' then json_array_length(m.data, '$.content') > 0
                            or exists (select 1 from session_part p where p.message_id = m.id)
                        when 'idle' then json_extract(m.data, '$.outcome') = 'interrupted'
                        when 'compaction' then json_extract(m.data, '$.reason') = 'manual'
                        when 'synthetic' then json_extract(m.data, '$.metadata.state') is not null
                            and trim(json_extract(m.data, '$.description')) <> ''
                            and json_extract(m.data, '$.text') like '<background-result %' end
                    order by m.seq desc limit 1"
            ),
            params![row.id, end],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let original = |seq: i64| {
        let sql = "select id from session_message where session_id = ?1 and seq = ?2";
        conn.query_row(sql, params![parent, seq], |r| r.get::<_, String>(0)).optional()
    };
    let parents = copied.as_ref().map(|(_, seq)| original(*seq)).transpose()?.flatten();
    let label = conn
        .query_row(
            &format!(
                "select json_extract(m.data, '$.text') from session_message m where m.session_id = ?1 and m.seq < ?2 and m.type = 'user'
                    and not {COPIED} order by m.seq limit 1"
            ),
            params![row.id, end],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let uuid = |id: String| message_uuid(&id).to_string();
    Ok(Fork { boundary: copied.map(|(id, _)| uuid(id)), parents: parents.map(uuid), label })
}

/// A session's facts, or why its messages can't be read.
type Known = Result<Arc<Facts>, String>;

fn listed(home: &Home, wanted: impl Fn(&Row) -> bool) -> Result<Vec<(Row, Known)>> {
    type Cache = HashMap<(PathBuf, String), (i64, Arc<Facts>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = || CACHE.get_or_init(Default::default).lock().unwrap_or_else(PoisonError::into_inner);
    if !home.db.exists() {
        return Ok(Vec::new());
    }
    db::snapshot(&home.db, |conn| {
        let facts = |row: &Row| {
            let key = (home.db.clone(), row.id.clone());
            if let Some((_, facts)) = cache().get(&key).filter(|(seq, _)| *seq == row.seq) {
                return Ok(facts.clone());
            }
            let loaded = Arc::new(load_facts(conn, row).map_err(|e| format!("{}: {e}", home.db.join(&row.id).display()))?);
            cache().insert(key, (row.seq, loaded.clone()));
            Ok(loaded)
        };
        let rows = db::listed(conn)?.into_iter().filter(wanted);
        Ok(rows.map(|row| { let facts = facts(&row); (row, facts) }).collect())
    })
}

fn time(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0))
}

fn summary_of(home: &Home, row: Row, facts: &Facts) -> SessionSummary {
    let title = pick_title(row.name(), facts.latest_prompt.as_deref());
    let fork = facts.fork.clone().unwrap_or_default();
    // What it runs on next: a switch since its last reply is no message.
    let switched = row.model.as_deref().and_then(|model| read::ran_on(&serde_json::from_str(model).ok()?));
    let (model, effort) = switched.or_else(|| facts.ran.clone()).map_or((None, None), |(model, effort)| (Some(model), effort));
    SessionSummary {
        file_path: Locator { db: home.db.clone(), id: row.id.clone() }.path(),
        project_label: paths::label_from_cwd(&row.directory),
        // OpenCode stores no branch, and a rename looks as its own title does.
        git_branch: None,
        has_generated_title: row.name().is_some(),
        latest_prompt: facts.latest_prompt.clone().map(truncate_title),
        mtime: time(row.touched()),
        last_event_at: facts.last_event.map(time),
        awaiting_input: !row.running(),
        open_asks: Vec::new(),
        total_tokens: facts.context,
        model,
        effort,
        copied_from: None,
        copied_overlap: None,
        forked_from_message: fork.parents,
        copied_from_message: None,
        fork_boundary: fork.boundary,
        fork_label: row.forked_from.as_ref().map(|_| truncate_title(fork.label.unwrap_or_else(|| title.clone()))),
        title: truncate_title(title),
        forked_from: row.forked_from,
        cwd: Some(row.directory),
        id: row.id,
        provider: Provider::OpenCode,
    }
}

pub(crate) fn discover(home: &Home) -> Result<Found> {
    let mut found = Found::default();
    for (row, facts) in listed(home, |_| true)? {
        match facts {
            Ok(facts) => {
                for (name, n) in &facts.tools {
                    *found.tools.entry(name.clone()).or_insert(0) += n;
                }
                found.sessions.push(summary_of(home, row, &facts));
            }
            Err(warning) => found.warnings.push(warning),
        }
    }
    Ok(found)
}

/// A hash that changes when a listed session appears, goes, changes or is renamed. The database also changes for things
/// no row shows, so its own size and time say nothing.
pub(crate) fn signature(home: &Home) -> u64 {
    let rows = db::snapshot(&home.db, db::listed).unwrap_or_default();
    let mut shown: Vec<_> = rows.iter().map(|r| (&r.id, r.seq, &r.title, r.updated)).collect();
    shown.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    shown.hash(&mut h);
    h.finish()
}

/// The sessions with a turn open or changed within `recent_secs`. An open turn runs while the service lives; without one
/// it is paused, and the row leaves that to the reader's own clock.
pub(crate) fn scan_activity(home: &Home, recent_secs: u64) -> Vec<ActivitySample> {
    let now = SystemTime::now();
    let recent = |row: &Row| now.duration_since(time(row.touched())).map_or(0, |d| d.as_secs()) <= recent_secs;
    let rows = listed(home, |row| row.running() || recent(row)).unwrap_or_default();
    let served = rows.iter().any(|(row, _)| row.running()) && matches!(registered(home), Ok(Some(_)));
    let sample = |(row, facts): (Row, Known)| {
        Some(ActivitySample {
            last_event_at: facts.ok()?.last_event.map(time),
            awaiting_input: !row.running(),
            external: (served && row.running()).then_some(External::Running),
            id: row.id,
        })
    };
    rows.into_iter().filter_map(sample).collect()
}
