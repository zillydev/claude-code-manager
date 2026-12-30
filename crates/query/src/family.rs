//! On-demand access to the owned descendants of each selected session.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use claude_code_manager_core::session::reader::{about::Kin, family::Child, Doc, DocKind, Kind};
use claude_code_manager_core::store::{agy::transcript, recorded::read_recorded, Provider};
use rusqlite::{params, Connection};

use crate::{children, facts, find, rows, scope};

fn descendants(kin: &Kin) -> impl Iterator<Item = &Child> {
    kin.descendants().into_iter().filter(|c| c.kind != DocKind::WorkflowAgent || c.path.is_file())
}

/// As in single-session tree searches, each selected parent contributes whole child documents.
pub fn visit(doc: &Doc, sid: &str, mut visit: impl FnMut(String, &Doc)) -> usize {
    let kin = Kin::new(doc, None);
    let mut skipped = 0;
    for c in descendants(&kin) {
        match std::panic::catch_unwind(|| kin.family.open_child(c, None)) {
            Ok(Ok(child)) => visit(format!("{sid}/{}", c.short), &child),
            _ => skipped += 1,
        }
    }
    skipped
}

fn child_calls(child: &Child, provider: Provider) -> Result<(Doc, facts::Facts)> {
    match provider {
        Provider::Agy => {
            let (doc, loaded, steps) = Doc::from_reading(transcript::read(&child.path)?);
            let facts = facts::agy(&loaded, &doc, &steps);
            Ok((doc, facts))
        }
        Provider::Codex | Provider::OpenCode => {
            let (doc, recorded) = read_recorded(&child.path)?;
            let facts = facts::recorded(&doc, &recorded);
            Ok((doc, facts))
        }
        Provider::Claude => Ok((Doc::open(&child.path)?, facts::Facts::default())),
    }
}

/// The failures report can read child calls without storing their transcripts in the shared cache.
pub fn failures(conn: &Connection) -> Result<usize> {
    conn.execute_batch("drop table if exists temp.child_errors; create temp table child_errors (sid, ts, at, tool, program, signature)")?;
    conn.execute_batch("insert into child_errors select sid, ts, at, tool, program, signature from x_worker_failures")?;
    let mut insert = conn.prepare("insert into child_errors values (?,?,?,?,?,?)")?;
    let mut query = conn.prepare("select distinct x.sid from x_sessions x join s_children c on c.session = x.session")?;
    let parents = query.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut unread = 0;
    // Not from `sessions_in_scope`: a worker's owner may have failed to load.
    let mut owners = conn.prepare("select session, sid from x_sessions where in_scope")?;
    let owners = owners.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<HashMap<i64, String>>>()?;
    let workers = scope::workers_in_tree(conn)?.into_iter().map(|(_, worker)| worker);
    for session in scope::sessions_in_scope(conn)?.into_iter().chain(workers).filter(|s| parents.contains(&s.sid)) {
        let Some(doc) = find::open(&session.path) else {
            unread += 1;
            continue;
        };
        let kin = Kin::new(&doc, None);
        for child in descendants(&kin).filter(|c| children::is_conversation(c.kind)) {
            let Ok(Ok((agent, facts))) = std::panic::catch_unwind(|| child_calls(child, doc.provider)) else {
                unread += 1;
                continue;
            };
            for turn in agent.turns.iter().filter(|t| t.kind == Kind::Assistant) {
                for call in turn.calls().filter(|c| c.failed()) {
                    let row = rows::call_row(turn, call, facts.calls.get(&call.id));
                    if !row.rejected {
                        let at = format!("{}/{} {}.{}", session.sid, child.short, turn.addr(), call.k);
                        insert.execute(params![owners.get(&session.key), row.ts, at, row.tool, row.program, row.signature])?;
                    }
                }
            }
        }
    }
    Ok(unread)
}
