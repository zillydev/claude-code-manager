//! `sessions list`: one line per session in scope.

use anyhow::{bail, Result};
use rusqlite::Connection;
use serde_json::{json, Value};

use claude_code_manager_core::session::reader::{fmt_tok, one_line, tok};

use crate::out::{Entry, Zone};
use crate::width::{pad, widest};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Recent,
    Size,
    Failed,
    Prompts,
}

impl Sort {
    pub fn parse(s: &str) -> Result<Sort> {
        Ok(match s {
            "recent" => Sort::Recent,
            "size" => Sort::Size,
            "failed" => Sort::Failed,
            "prompts" => Sort::Prompts,
            other => bail!("--sort must be recent, size, failed or prompts, got '{other}'"),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub sid: String,
    pub id: String,
    pub provider: String,
    pub label: Option<String>,
    pub title: String,
    /// The last turn in scope.
    pub last_active: Option<String>,
    pub prompts: usize,
    pub calls: usize,
    pub failed: usize,
    /// The spawned workers it owns.
    pub workers: usize,
    /// For a spawned worker, the session that spawned it and the one its chain of spawns starts from.
    pub spawned_by: Option<String>,
    pub spawn_root: Option<String>,
    pub read_chars: usize,
    /// The user archived it, or the session it works for, and no turn came since.
    pub archived: bool,
}

/// The sessions in scope that loaded, with what the scope holds of each.
pub fn rows(conn: &Connection, sort: Sort) -> Result<Vec<Row>> {
    let mut q = conn.prepare(
        "select s.sid, s.id, s.label, coalesce(s.title, ''), t.last, coalesce(t.prompts, 0), coalesce(t.calls, 0),
                coalesce(t.failed, 0), coalesce(s.read_chars, 0), s.provider,
                coalesce(s.workers, 0), s.spawned_by, s.spawn_root, x.archived
         from sessions s join x_sessions x on x.sid = s.sid
         left join (select sid, max(ts) as last, sum(turn_kind in ('user', 'command', 'bash')) as prompts, sum(calls) as calls,
                           sum(failed) as failed from turns group by sid) t on t.sid = s.sid
         where s.error is null",
    )?;
    let n = |r: &rusqlite::Row, i: usize| r.get::<_, i64>(i).map(|v| v as usize);
    let mut rows = q
        .query_map([], |r| {
            Ok(Row {
                sid: r.get(0)?,
                id: r.get(1)?,
                provider: r.get(9)?,
                label: r.get(2)?,
                title: r.get(3)?,
                last_active: r.get(4)?,
                prompts: n(r, 5)?,
                calls: n(r, 6)?,
                failed: n(r, 7)?,
                workers: n(r, 10)?,
                spawned_by: r.get(11)?,
                spawn_root: r.get(12)?,
                read_chars: n(r, 8)?,
                archived: r.get(13)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.sort_by(|a, b| {
        let order = match sort {
            Sort::Recent => b.last_active.cmp(&a.last_active),
            Sort::Size => b.read_chars.cmp(&a.read_chars),
            Sort::Failed => b.failed.cmp(&a.failed),
            Sort::Prompts => b.prompts.cmp(&a.prompts),
        };
        order.then_with(|| a.sid.cmp(&b.sid))
    });
    Ok(rows)
}

fn label(r: &Row) -> &str {
    r.label.as_deref().unwrap_or("-")
}

/// The column header and one entry per row. `spawned by` is a column only when a row is a spawned worker.
pub fn entries(rows: &[Row], zone: Zone) -> (String, Vec<Entry>) {
    let sid = rows.iter().map(|r| r.sid.len()).max().unwrap_or(8).max(8);
    let by = rows.iter().filter_map(|r| r.spawned_by.as_ref()).map(|s| s.len().max("spawned by".len())).max();
    let work = widest(rows.iter().map(label).chain(["workspace"]));
    let spawned = |cell: &str| by.map_or_else(String::new, |width| format!("{cell:<width$}  "));
    let head = format!(
        "{:<sid$}  provider  last active  prompts  calls  failed  workers  {}read        {:<work$}  title\n",
        "sid",
        spawned("spawned by"),
        "workspace"
    );
    let entries = rows
        .iter()
        .map(|r| Entry {
            text: format!(
                "{:<sid$}  {:<8}  {:<11}  {:>7}  {:>5}  {:>6}  {:>7}  {}{:<10}  {}  {}\n",
                r.sid,
                r.provider,
                zone.stamp(r.last_active.as_deref(), "%m-%d %H:%M"),
                r.prompts,
                r.calls,
                r.failed,
                r.workers,
                spawned(r.spawned_by.as_deref().unwrap_or("-")),
                fmt_tok(r.read_chars),
                pad(label(r), work),
                if r.archived { format!("(archived) {}", one_line(&r.title, 60)) } else { one_line(&r.title, 60) }
            ),
            cursor: r.sid.clone(),
        })
        .collect();
    (head, entries)
}

pub fn json(rows: &[Row]) -> Value {
    rows.iter()
        .map(|r| {
            json!({
                "sid": r.sid,
                "id": r.id,
                "provider": r.provider,
                "workspace": r.label,
                "title": r.title,
                "last_active": r.last_active,
                "prompts": r.prompts,
                "calls": r.calls,
                "failed": r.failed,
                "workers": r.workers,
                "spawned_by": r.spawned_by,
                "spawn_root": r.spawn_root,
                "read_tokens": tok(r.read_chars),
                "archived": r.archived,
            })
        })
        .collect()
}
