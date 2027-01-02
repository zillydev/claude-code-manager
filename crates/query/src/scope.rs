//! What a command reads: the views over the stored rows, narrowed to a scope. What relates one session to
//! another (which turn is a copy, where a fork came from, the short ids) is worked out here and never stored.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use claude_code_manager_core::registry::{Registry, WorkFilter};
use claude_code_manager_core::store::paths::label_from_cwd;
use claude_code_manager_core::store::session_meta::Marks;

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use rusqlite::{params, Connection};

use claude_code_manager_core::store::paths::{id_starts_with, shared_len, short_id, short_past};
use claude_code_manager_core::store::Provider;

use crate::out::{commas, plural, Commands};
use crate::rows::iso;
use crate::archived::{self, Archived};
use crate::workers;

/// The sessions and the span of time a command reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub work: WorkFilter,
    /// Keep the sessions one CLI recorded, by [`Provider::as_str`].
    pub provider: Option<String>,
    /// UTC timestamps, as the views print them. Turns, calls and events are kept by their own.
    pub since: Option<String>,
    pub until: Option<String>,
    /// Session ids or prefixes of them.
    pub sessions: Vec<String>,
    pub exclude: Vec<String>,
    /// Include turns copied from another session.
    pub copies: bool,
    /// Include the sessions agents spawned as workers; one named in `sessions` is included either way.
    pub workers: bool,
    pub archived: Archived,
}

/// `7d`, `36h`, `90m`, `2w`: an age.
pub fn age(s: &str) -> Option<Duration> {
    let s = s.trim();
    let unit = s.chars().last()?;
    let n: i64 = s[..s.len() - unit.len_utf8()].parse().ok().filter(|n| *n >= 0)?;
    match unit {
        'm' => Some(Duration::minutes(n)),
        'h' => Some(Duration::hours(n)),
        'd' => Some(Duration::days(n)),
        'w' => Some(Duration::weeks(n)),
        _ => None,
    }
}

// Evaluated at compile time, so an out-of-range time of day fails the build rather than a run.
const LAST_MILLI: NaiveTime = match NaiveTime::from_hms_milli_opt(23, 59, 59, 999) {
    Some(t) => t,
    None => panic!("23:59:59.999 is a time of day"),
};

/// The UTC timestamp for `--since` or `--until`: an age before `now`, or a local date or
/// date-time. A bare date is the start of that day, or its end when `end_of_day`.
pub fn parse_when(s: &str, end_of_day: bool, now: DateTime<Utc>) -> Result<String> {
    let s = s.trim();
    if let Some(d) = age(s) {
        return Ok(iso(now - d));
    }
    let local = if let Ok(date) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        date.and_time(if end_of_day { LAST_MILLI } else { NaiveTime::MIN })
    } else {
        ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
            .iter()
            .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
            .ok_or_else(|| anyhow!("'{s}' is not an age (7d, 36h) or a local date (2026-11-23, 2026-11-23T14:30)"))?
    };
    let zoned = Local.from_local_datetime(&local).earliest().ok_or_else(|| anyhow!("'{s}' does not exist in the local time zone"))?;
    Ok(iso(zoned.with_timezone(&Utc)))
}

/// [`parse_when`] against the clock.
pub fn when(s: &str, end_of_day: bool) -> Result<String> {
    parse_when(s, end_of_day, Utc::now())
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

struct Stored {
    key: i64,
    id: String,
    cwd: Option<String>,
    birth_ns: i64,
    stamp: Option<String>,
}

/// Whether `a`'s turns come before `b`'s: a fork comes after the session its stamp names;
/// otherwise the file created first comes first, then the smaller id.
fn before(a: &Stored, b: &Stored) -> bool {
    if b.stamp.as_deref() == Some(a.id.as_str()) {
        return true;
    }
    if a.stamp.as_deref() == Some(b.id.as_str()) {
        return false;
    }
    (a.birth_ns, &a.id) < (b.birth_ns, &b.id)
}

/// Each id's [`short_id`] among the rest.
fn short_ids(ids: &[&str]) -> HashMap<String, String> {
    let mut sorted: Vec<&str> = ids.to_vec();
    sorted.sort_by_cached_key(|id| id.to_ascii_lowercase());
    sorted
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let prev = i.checked_sub(1).map_or(0, |p| shared_len(id, sorted[p]));
            let next = sorted.get(i + 1).map_or(0, |n| shared_len(id, n));
            (id.to_string(), short_past(id, prev.max(next)).to_string())
        })
        .collect()
}

/// The SQL that lists providers in [`Provider::ALL`]'s order, wherever sessions are counted per CLI.
pub fn provider_order() -> String {
    let ranks: String = Provider::ALL.iter().enumerate().map(|(i, p)| format!(" when '{}' then {i}", p.as_str())).collect();
    format!("case provider{ranks} end")
}

const VIEWS: &[&str] = &[
    "board", "swarms", "workflows", "children", "failures", "commands", "events", "questions", "calls", "replies", "prompts", "turns",
    "sessions", "x_window", "x_workers", "x_worker_totals", "x_worker_failures",
];

/// Create the views `sessions`, `turns`, `prompts`, `replies`, `calls`, `questions`, `events`, `commands`,
/// `failures`, `children`, `workflows`, `swarms` and `board` on `conn`, narrowed to `scope`. `parents` maps each
/// spawned worker's id to the id of the session that spawned it, and `marks` holds what the user archived.
pub fn attach(conn: &Connection, scope: &Scope, registry: &Registry, parents: &BTreeMap<String, String>, marks: &Marks) -> Result<()> {
    let mut stored: Vec<Stored> = Vec::new();
    {
        let mut q = conn.prepare("select key, id, birth_ns, stamp, cwd from s_sessions")?;
        for row in q.query_map([], |r| Ok(Stored { key: r.get(0)?, id: r.get(1)?, birth_ns: r.get(2)?, stamp: r.get(3)?, cwd: r.get(4)? }))? {
            stored.push(row?);
        }
    }
    let index = registry.session_index();
    let outside = stored.iter().filter_map(|s|s.cwd.as_deref().map(Path::new)).filter(|p| index.owner(p).is_none());
    let selection = registry.select_work(&scope.work, Path::new("."), outside)?;
    let by_key: HashMap<i64, &Stored> = stored.iter().map(|s| (s.key, s)).collect();
    let sids = short_ids(&stored.iter().map(|s| s.id.as_str()).collect::<Vec<_>>());

    if let Some(p) = scope.provider.as_deref().filter(|p| Provider::parse(p).is_none()) {
        bail!("--provider must be {}, got '{p}'", Provider::one_of());
    }
    let keys_of = |prefixes: &[String], flag: &str| -> Result<String> {
        let mut keys = BTreeSet::new();
        for prefix in prefixes {
            let mut matches = stored.iter().filter(|s| id_starts_with(&s.id, prefix)).peekable();
            if prefix.is_empty() || matches.peek().is_none() {
                bail!("{flag} {prefix}: no session id starts with it");
            }
            keys.extend(matches.map(|s| s.key.to_string()));
        }
        Ok(keys.into_iter().collect::<Vec<_>>().join(","))
    };
    let (named, excluded) = (keys_of(&scope.sessions, "--session")?, keys_of(&scope.exclude, "--exclude-session")?);
    let mut filters = String::new();
    if !named.is_empty() {
        filters.push_str(&format!(" and s.key in ({named})"));
    }
    if !excluded.is_empty() {
        filters.push_str(&format!(" and s.key not in ({excluded})"));
    }

    for view in VIEWS {
        conn.execute_batch(&format!("drop view if exists temp.{view};"))?;
    }
    conn.execute_batch(
        "drop table if exists temp.x_copy; drop table if exists temp.x_sessions;
         create temp table x_copy(session int, n int, primary key(session, n)) without rowid;
         create temp table x_sessions(session integer primary key, sid text not null, forked_from text, copied int not null, workspace text, repos text, space text, label text, in_scope int not null,
           spawned_by text, spawn_root text, spawn_root_key int, skipped int not null default 0, archived int not null, put_away int not null default 0);
         create index temp.x_sessions_sid on x_sessions(sid);
         create index temp.x_sessions_root on x_sessions(spawn_root_key);
         begin;",
    )?;

    // A turn is a copy when another session holds the same content key and comes first.
    let mut first_copy: HashMap<i64, (i64, i64)> = HashMap::new();
    {
        let mut insert = conn.prepare("insert or ignore into x_copy values (?, ?)")?;
        let mut q = conn.prepare("select key, session, n from s_turns where key is not null order by key, session, n")?;
        let mut rows = q.query([])?;
        let mut group: Vec<(i64, i64)> = Vec::new();
        let mut group_key: Option<i64> = None;
        let mut flush = |group: &mut Vec<(i64, i64)>| -> Result<()> {
            let mut holders: Vec<i64> = group.iter().map(|(s, _)| *s).collect();
            holders.dedup();
            if holders.len() > 1 {
                let known: Vec<&Stored> = holders.iter().filter_map(|k| by_key.get(k).copied()).collect();
                let owner = known
                    .iter()
                    .find(|c| known.iter().all(|d| d.key == c.key || before(c, d)))
                    .or_else(|| known.iter().min_by_key(|s| (s.birth_ns, &s.id)))
                    .map(|s| s.key);
                for (session, n) in group.iter().filter(|(s, _)| Some(*s) != owner) {
                    insert.execute(params![session, n])?;
                    let first = first_copy.entry(*session).or_insert((*n, owner.unwrap_or(*session)));
                    if *n < first.0 {
                        *first = (*n, owner.unwrap_or(*session));
                    }
                }
            }
            group.clear();
            Ok(())
        };
        while let Some(row) = rows.next()? {
            let key: i64 = row.get(0)?;
            if group_key != Some(key) {
                flush(&mut group)?;
                group_key = Some(key);
            }
            group.push((row.get(1)?, row.get(2)?));
        }
        flush(&mut group)?;
    }
    // So is one that a session's child holds, where it is counted: a fork of a subagent is a session of its own.
    conn.execute_batch("insert or ignore into x_copy select session, n from s_turns where key in (select key from s_child_keys);")?;

    {
        let by_id: HashMap<&str, &Stored> = stored.iter().map(|s| (s.id.as_str(), s)).collect();
        // A session not stored is named as far as no stored id shares, so the name never opens another session.
        let name_of = |id: &str| by_id.get(id).map_or_else(|| short_id(id, stored.iter().map(|s| s.id.as_str())), |p| sids[&p.id].clone());
        let mut insert = conn.prepare(
            "insert into x_sessions values (?1, ?2, ?3, (select count(*) from x_copy where session = ?1), ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, 0)",
        )?;
        let turns = archived::owners_turns(conn, stored.iter().map(|s| (s.key, s.id.as_str())), marks, parents)?;
        for s in &stored {
            // The stamp names the session it was forked from; without one, the owner of its first copied turn.
            let from = match &s.stamp {
                Some(id) => Some(name_of(id)),
                None => first_copy.get(&s.key).and_then(|(_, owner)| by_key.get(owner)).map(|p| sids[&p.id].clone()),
            };
            let folder = s.cwd.as_deref().map(Path::new);
            let owner = folder.and_then(|p| index.owner(p));
            let keep = owner.map_or_else(||selection.outside(folder), |id| selection.workspaces.contains(&id));
            let work = owner.map(|id| &index.work[&id]);
            let name = work.map(|w|w.name.clone()).or_else(||s.cwd.as_deref().map(label_from_cwd));
            let label = work.map(|w|w.label.as_str()).or(name.as_deref());
            let worker = workers::resolve(&s.id, parents);
            insert.execute(params![s.key, sids[&s.id], from,
                name, work.map(|w|w.repos.join(",")),work.map(|w|&w.workspace.space),label,keep,
                worker.as_ref().map(|w| name_of(w.parent)), worker.as_ref().map(|w| name_of(w.root)),
                worker.and_then(|w| by_id.get(w.root)).map(|r| r.key),
                marks.hides(&s.id, parents, |owner| turns.get(owner).copied())])?;
        }
    }

    let window = |col: &str| {
        let mut sql = String::new();
        if let Some(since) = &scope.since {
            sql.push_str(&format!(" and {col} >= {}", quote(since)));
        }
        if let Some(until) = &scope.until {
            sql.push_str(&format!(" and {col} <= {}", quote(until)));
        }
        sql
    };
    let not_copy = if scope.copies { "" } else { " and cp.n is null" };
    if let Some(provider) = &scope.provider {
        filters.push_str(&format!(" and s.provider = {}", quote(provider)));
    }
    let turn_at = "x.sid || ' ' || case when t.id = '' then t.n else t.id end";
    let sql = format!(
        "update x_sessions set in_scope = 0 where in_scope and session not in (
           select s.key from s_sessions s where 1 {filters} and (s.error is not null or exists (
             select 1 from s_turns t left join x_copy cp on cp.session = t.session and cp.n = t.n
             where t.session = s.key {turn_window} {not_copy})));
         {detach_excluded}
         {skip_workers}
         {put_away}
         commit;

         create temp view x_window as
         select t.session, t.n, (cp.n is not null) as copy
         from x_sessions x cross join s_turns t on t.session = x.session
         left join x_copy cp on cp.session = t.session and cp.n = t.n
         where x.in_scope {turn_window};

         create temp view sessions as
         select x.sid, s.id, s.provider, x.workspace, x.repos, x.space, x.label, s.cwd, s.branch, s.title, s.started, s.ended, s.turns, x.copied, s.prompts, s.calls,
                s.failed, s.compactions, s.abandoned, s.subagents, s.workflows, {rollup} s.in_tok, s.out_tok, s.cache_write,
                s.cache_read, s.read_chars, x.forked_from, x.spawned_by, x.spawn_root, s.versions, s.error
         from x_sessions x cross join s_sessions s on s.key = x.session
         left join (select session, sum(worker) workers, sum(calls) calls, sum(failed) failed, sum(in_tok) in_tok, sum(out_tok) out_tok
                    from (select session, 0 worker, calls, failed, in_tok, out_tok from s_children union all {worker_sums})
                    group by session) k on k.session = s.key
         left join (select session, count(*) n from s_swarms where not inherited group by session) w on w.session = s.key
         where x.in_scope;

         {worker_views}

         create temp view turns as
         select x.sid, t.n, t.id, {turn_at} as at, t.ts, s.provider, x.workspace, x.repos, x.space, t.kind as turn_kind, t.text, t.chars, (cp.n is not null) as copy,
                t.reply_n, t.model, t.effort, t.skill, t.version, t.interrupted, t.calls, t.failed, t.in_tok, t.out_tok, t.cache_write,
                t.cache_read
         from x_sessions x cross join s_turns t on t.session = x.session
         join s_sessions s on s.key = t.session
         left join x_copy cp on cp.session = t.session and cp.n = t.n
         where x.in_scope {turn_window} {not_copy};

         create temp view prompts as
         select x.sid, t.n, {turn_at} as at, t.ts, s.provider, x.workspace, x.repos, x.space, t.kind as turn_kind, t.source, t.after_interrupt, t.text, t.chars,
                (select substr(a.text, a.closing_at + 1) from s_turns a where a.session = t.session and a.n = t.prev_a) as reply_to,
                (select c.tool || ' ' || c.summary from s_calls c where c.session = t.session and c.n = t.lc_n and c.k = t.lc_k) as last_call
         from x_sessions x cross join s_turns t on t.session = x.session
         join s_sessions s on s.key = t.session
         left join x_copy cp on cp.session = t.session and cp.n = t.n
         where x.in_scope and t.kind in ('user', 'command', 'bash') {turn_window} {not_copy};

         create temp view replies as
         select x.sid, r.n, {turn_at} as at, t.ts, s.provider, x.workspace, x.repos, x.space, r.trigger, r.turns, r.calls, r.failed, r.out_tok, r.duration_ms,
                (select substr(a.text, a.closing_at + 1) from s_turns a where a.session = r.session and a.n = r.closing_n) as closing
         from x_sessions x cross join s_replies r on r.session = x.session
         join s_turns t on t.session = r.session and t.n = r.n
         join s_sessions s on s.key = r.session
         left join x_copy cp on cp.session = r.session and cp.n = r.n
         where x.in_scope {turn_window} {not_copy};

         create temp view calls as
         select x.sid, c.n, c.k, {turn_at} || '.' || c.k as at, c.ts, s.provider, x.workspace, x.repos, x.space, c.tool, c.op, c.summary, c.input, c.input_chars,
                c.program, c.programs, c.path, c.is_error, c.tool_failed, c.exit_code, c.rejected, c.signature, c.result_head, c.result_tail,
                c.result_chars, c.result_lines, c.duration_ms, c.meta, t.skill, t.model
         from x_sessions x cross join s_calls c on c.session = x.session
         join s_turns t on t.session = c.session and t.n = c.n
         join s_sessions s on s.key = c.session
         left join x_copy cp on cp.session = c.session and cp.n = c.n
         where x.in_scope {call_window} {not_copy};

         create temp view questions as
         select x.sid, q.n, q.k, q.q, {turn_at} || '.' || q.k as at, q.ts, s.provider, x.workspace, x.repos, x.space, q.header, q.question, q.options,
                q.answer, q.rejected, q.wait_ms
         from x_sessions x cross join s_questions q on q.session = x.session
         join s_turns t on t.session = q.session and t.n = q.n
         join s_sessions s on s.key = q.session
         left join x_copy cp on cp.session = q.session and cp.n = q.n
         where x.in_scope {question_window} {not_copy};

         create temp view events as
         select x.sid, e.n, case when t.n is null then null else {turn_at} end as at, e.ts, s.provider, x.workspace, x.repos, x.space, e.type, e.data
         from x_sessions x cross join s_events e on e.session = x.session
         join s_sessions s on s.key = e.session
         left join s_turns t on t.session = e.session and t.n = e.n
         left join x_copy cp on cp.session = e.session and cp.n = coalesce(e.n, 1)
         where x.in_scope {event_window} {not_copy};

         create temp view children as
         select x.sid, x.sid || '/' || c.child as addr, s.provider, x.workspace, x.repos, x.space, c.child, c.kind as child_kind, c.parent, c.workflow, c.call_at, c.name,
                c.role, c.model, c.state, c.turns, c.calls, c.failed, c.in_tok, c.out_tok, c.cache_write, c.cache_read, c.duration_ms
         from x_sessions x cross join s_children c on c.session = x.session join s_sessions s on s.key = c.session where x.in_scope
         union all {worker_children};

         create temp view workflows as
         select x.sid, x.sid || '/' || w.wf as addr, x.workspace, x.repos, x.space, w.wf, w.call_at, w.name, w.status, w.summary, w.model, w.phases, w.agents,
                w.calls, w.tokens, w.duration_ms, w.error, w.result_head
         from x_sessions x cross join s_workflows w on w.session = x.session join s_sessions s on s.key = w.session where x.in_scope;

         create temp view swarms as
         select x.sid, x.sid || '/board' as addr, s.provider, x.workspace, x.repos, x.space, w.swarm_id, w.title, w.goal, w.members, w.posts, w.inherited
         from x_sessions x cross join s_swarms w on w.session = x.session join s_sessions s on s.key = w.session where x.in_scope;

         create temp view board as
         select x.sid, x.sid || '/board' as addr, x.sid || '/board ' || b.seq as at, b.seq, b.ts, x.workspace, x.repos, x.space, b.kind as post_kind, b.agent, b.mentions,
                b.text
         from x_sessions x cross join s_board b on b.session = x.session join s_sessions s on s.key = b.session
         where x.in_scope {board_window};

         create temp view commands as
         select *, coalesce(json_extract(input, '$.command'), json_extract(input, '$.CommandLine'), json_extract(input, '$.cmd')) as command
         from calls where op = 'shell';
         create temp view failures as select * from calls where is_error = 1 and rejected = 0;",
        turn_window = window("t.ts"),
        call_window = window("c.ts"),
        question_window = window("q.ts"),
        event_window = window("e.ts"),
        board_window = window("b.ts"),
        rollup = workers::rollup(),
        detach_excluded = workers::detach(&excluded),
        skip_workers = if scope.workers { String::new() } else { workers::skip(&named) },
        put_away = scope.archived.narrow(&named),
        worker_sums = workers::SUMS,
        worker_children = workers::CHILDREN,
        worker_views = workers::views(scope.copies, not_copy),
    );
    conn.execute_batch(&sql)?;
    Ok(())
}

/// The scope's totals and what was left out: the first lines of every command's output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub sessions: usize,
    /// Sessions that loaded, by the CLI that recorded them, when the scope holds more than one.
    pub providers: Vec<(String, usize)>,
    pub prompts: usize,
    pub calls: usize,
    pub failed: usize,
    pub hold_copies: usize,
    /// The child conversations of the sessions in scope.
    pub subagents: usize,
    pub workflows: usize,
    /// The spawned workers that are rows of the children view.
    pub spawned_workers: usize,
    /// Spawned workers inside every other filter, left out of all views but children.
    pub excluded_workers: usize,
    /// Those of `excluded_workers` no session in scope owns, which a tree search does not reach.
    pub unreached_workers: usize,
    /// Sessions in scope that are spawned workers themselves.
    pub included_workers: usize,
    /// Archived sessions inside every other filter, left out of all views.
    pub archived: usize,
    /// Sessions in scope that failed to load, with the workers a filter skipped and those of an owner in scope.
    pub unreadable: usize,
    pub commands: Commands,
}

pub fn header(conn: &Connection) -> Result<Header> {
    let n = |r: &rusqlite::Row, i: usize| r.get::<_, Option<i64>>(i).map(|v| v.unwrap_or(0) as usize);
    let mut h = conn.query_row(
        "select sum(error is null), sum(error is null and copied > 0), sum(subagents), sum(workflows) from sessions",
        [],
        |r| Ok(Header { sessions: n(r, 0)?, hold_copies: n(r, 1)?, subagents: n(r, 2)?, workflows: n(r, 3)?, ..Header::default() }),
    )?;
    let mut q = conn.prepare(&format!("select provider, count(*) from sessions where error is null group by provider order by {}", provider_order()))?;
    h.providers = q.query_map([], |r| Ok((r.get::<_, String>(0)?, n(r, 1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if h.providers.len() < 2 {
        h.providers.clear();
    }
    h.spawned_workers = conn.query_row("select count(*) from x_workers", [], |r| n(r, 0))?;
    h.included_workers = conn.query_row("select sum(error is null and spawned_by is not null) from sessions", [], |r| n(r, 0))?;
    (h.excluded_workers, h.unreached_workers) = conn.query_row(
        "select sum(s.error is null), sum(s.error is null and coalesce(o.in_scope, 0) = 0)
         from x_sessions x join s_sessions s on s.key = x.session left join x_sessions o on o.session = x.spawn_root_key where x.skipped",
        [],
        |r| Ok((n(r, 0)?, n(r, 1)?)),
    )?;
    h.archived = archived::left_out(conn)?;
    // A worker is read with its owner, so its failure counts even where a filter such as --session leaves the worker itself out.
    h.unreadable = conn.query_row(
        "select count(*) from x_sessions x join s_sessions s on s.key = x.session left join x_sessions o on o.session = x.spawn_root_key
         where s.error is not null and (x.in_scope or x.skipped or o.in_scope)",
        [],
        |r| n(r, 0),
    )?;
    h.prompts = conn.query_row("select count(*) from prompts", [], |r| n(r, 0))?;
    (h.calls, h.failed) = conn.query_row("select count(*), sum(is_error = 1 and rejected = 0) from calls", [], |r| Ok((n(r, 0)?, n(r, 1)?)))?;
    Ok(h)
}

impl Header {
    /// The lines that say what a scope's rows do not cover, and where its children are.
    pub fn left_out(&self) -> String {
        self.coverage(false)
    }

    pub fn coverage(&self, tree: bool) -> String {
        let mut out = String::new();
        if tree {
            out.push_str("Time filters apply to parents. Owned child documents are searched in full.\n");
            if self.unreached_workers > 0 {
                out.push_str(&format!(
                    "not searched: {} whose owner is outside the scope · include them: --workers\n",
                    plural(self.unreached_workers, "spawned worker", "spawned workers")
                ));
            }
        } else {
            out.push_str(&self.children());
            if self.excluded_workers > 0 {
                out.push_str(&format!(
                    "top-level views skip {} · include them: --workers\n",
                    plural(self.excluded_workers, "spawned worker", "spawned workers")
                ));
            }
        }
        out.push_str(&archived::coverage(self.archived));
        if self.unreadable > 0 {
            out.push_str(&format!(
                "failed to load: {} · list them: {} cache --errors\n",
                plural(self.unreadable, "session", "sessions"),
                self.commands.sessions
            ));
        }
        out
    }

    fn children(&self) -> String {
        if self.subagents + self.spawned_workers + self.workflows == 0 {
            return String::new();
        }
        // `ccm session find --tree` stops at the children a CLI records itself; only `ccm sessions` knows spawned workers.
        let (workers, search) = if self.spawned_workers > 0 {
            (format!(", {}", plural(self.spawned_workers, "spawned worker", "spawned workers")), format!("{} find <regex> --tree", self.commands.sessions))
        } else {
            (String::new(), format!("{} find <s> <regex> --tree", self.commands.session))
        };
        format!(
            "children: {}{workers}, {} in the children and workflows views · their turns: {search}\n",
            plural(self.subagents, "agent", "agents"),
            plural(self.workflows, "workflow run", "workflow runs")
        )
    }

    pub fn text(&self, copies: bool) -> String {
        self.totals(copies) + &self.left_out()
    }

    /// The scope's counts on one line.
    pub fn totals(&self, copies: bool) -> String {
        let by: Vec<String> = self.providers.iter().map(|(p, n)| format!("{} {p}", commas(*n))).collect();
        let mut parts: Vec<String> = Vec::new();
        if !by.is_empty() {
            parts.push(by.join(" · "));
        }
        if self.included_workers > 0 {
            parts.push(plural(self.included_workers, "spawned worker", "spawned workers"));
        }
        let by = if parts.is_empty() { String::new() } else { format!(" ({})", parts.join("; ")) };
        let mut line = format!(
            "{}{by} · {} · {}, {} failed",
            plural(self.sessions, "session", "sessions"),
            plural(self.prompts, "prompt", "prompts"),
            plural(self.calls, "call", "calls"),
            commas(self.failed)
        );
        if self.hold_copies > 0 {
            let hold = if self.hold_copies == 1 { "holds" } else { "hold" };
            line.push_str(&format!(" · {} {hold} copied turns{}", commas(self.hold_copies), if copies { ", included" } else { "" }));
        }
        line + "\n"
    }
}

/// A session a command reads whole: one in scope that loaded.
#[derive(Debug, Clone)]
pub struct InScope {
    pub id: String,
    pub key: i64,
    pub sid: String,
    /// The short id of the session `id` names, which differs from `sid` for a child or a worker.
    pub owner_sid: String,
    pub provider: String,
    pub path: String,
    pub label: Option<String>,
}

/// The sessions in scope that loaded, oldest first.
pub fn sessions_in_scope(conn: &Connection) -> Result<Vec<InScope>> {
    let mut q = conn.prepare(
        "select x.session, x.sid, s.provider, s.path, x.label, s.id from x_sessions x join s_sessions s on s.key = x.session
         where x.in_scope and s.error is null order by s.started, x.sid",
    )?;
    let rows = q.query_map([], |r| {
        Ok(InScope { id: r.get(5)?, key: r.get(0)?, sid: r.get(1)?, owner_sid: r.get(1)?, provider: r.get(2)?, path: r.get(3)?, label: r.get(4)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Each spawned worker a tree search reads as a document of its owner, with its own stored key: those of the sessions
/// in scope that are not in scope themselves. `key`, `id` and `label` stay the owner's, so a match selects the owner.
pub fn workers_in_tree(conn: &Connection) -> Result<Vec<(i64, InScope)>> {
    let mut q = conn.prepare(
        "select w.worker, o.id, w.owner, w.sid, s.provider, s.path, w.label, w.owner_sid from x_workers w
         join s_sessions s on s.key = w.worker join s_sessions o on o.key = w.owner
         where not w.in_scope order by w.owner, s.started, w.sid",
    )?;
    let rows = q.query_map([], |r| {
        let session = InScope {
            id: r.get(1)?, key: r.get(2)?, sid: r.get(3)?, owner_sid: r.get(7)?, provider: r.get(4)?, path: r.get(5)?, label: r.get(6)?,
        };
        Ok((r.get(0)?, session))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The ordinals of all of a session's turns, each with whether it is a copy.
pub fn all_turns(conn: &Connection, key: i64) -> Result<Vec<(usize, bool)>> {
    let mut q = conn.prepare_cached(
        "select t.n, cp.n is not null from s_turns t left join x_copy cp on cp.session = t.session and cp.n = t.n where t.session = ? order by t.n",
    )?;
    let rows = q.query_map([key], |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, bool>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The ordinals of a session's turns inside the scope's span of time, each with whether it is a copy.
pub fn turns_in_window(conn: &Connection, key: i64) -> Result<Vec<(usize, bool)>> {
    let mut q = conn.prepare_cached("select n, copy from x_window where session = ? order by n")?;
    let rows = q.query_map([key], |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, bool>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_id_is_the_shortest_prefix_no_other_session_shares() {
        let ids = ["aaaaaaaa-1111-0000", "aaaaaaaa-1211-0000", "bbbbbbbb-0000-0000"];
        let sids = short_ids(&ids);
        assert_eq!(sids["aaaaaaaa-1111-0000"], "aaaaaaaa-11");
        assert_eq!(sids["aaaaaaaa-1211-0000"], "aaaaaaaa-12");
        assert_eq!(sids["bbbbbbbb-0000-0000"], "bbbbbbbb");
    }

    #[test]
    fn short_ids_differ_without_case_and_keep_8_characters_after_an_opencode_prefix() {
        // Sorted with case, the first and the last are not neighbours.
        let ids = ["ses_0d43eb1cAbC", "ses_0d43eb1cZzZ", "ses_0d43eb1cabD", "ses_0e55eb1cAbC"];
        let sids = short_ids(&ids);
        assert_eq!(ids.map(|id| sids[id].as_str()), ["ses_0d43eb1cAbC", "ses_0d43eb1cZ", "ses_0d43eb1cabD", "ses_0e55eb1c"]);
    }

    #[test]
    fn a_time_is_an_age_or_a_local_date() {
        let now: DateTime<Utc> = "2026-11-25T12:00:00Z".parse().unwrap();
        assert_eq!(parse_when("36h", false, now).unwrap(), "2026-11-24T00:00:00.000Z");
        assert_eq!(parse_when("2w", true, now).unwrap(), "2026-11-11T12:00:00.000Z");
        let local = |s: &str| iso(Local.from_local_datetime(&s.parse::<NaiveDateTime>().unwrap()).unwrap().with_timezone(&Utc));
        assert_eq!(parse_when("2026-11-23", false, now).unwrap(), local("2026-11-23T00:00:00"));
        assert_eq!(parse_when("2026-11-23", true, now).unwrap(), local("2026-11-23T23:59:59.999"));
        assert_eq!(parse_when("2026-11-23 14:30", true, now).unwrap(), local("2026-11-23T14:30:00"));
        assert!(parse_when("yesterday", false, now).unwrap_err().to_string().contains("not an age"));
    }

    #[test]
    fn a_fork_comes_after_the_session_its_stamp_names_whatever_the_clock_says() {
        let s = |id: &str, birth_ns: i64, stamp: Option<&str>| Stored { key: 0, cwd: None, id: id.into(), birth_ns, stamp: stamp.map(str::to_string) };
        let parent = s("bbbb", 20, None);
        let fork = s("aaaa", 10, Some("bbbb"));
        assert!(before(&parent, &fork) && !before(&fork, &parent));
        let (older, newer) = (s("zzzz", 1, None), s("aaaa", 2, None));
        assert!(before(&older, &newer) && !before(&newer, &older));
        let (low, high) = (s("aaaa", 5, None), s("bbbb", 5, None));
        assert!(before(&low, &high));
    }
}
