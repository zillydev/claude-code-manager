//! `sessions find`: the reader's search over every session in scope. Each session is rendered
//! and searched whole, so a hit means what it means in `ccm session find`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};
use rayon::prelude::*;
use rusqlite::Connection;

use claude_code_manager_core::session::reader::find::{self, Hit, Query};
use claude_code_manager_core::session::reader::{one_line, Doc, Kind, Slice};

use crate::out::{commas, Entry, Zone};
use crate::scope::{self, InScope};

/// A session's turns in the scope, as the reader's slices: those it owns, and those copied from another session.
pub(crate) fn slices(doc: &Doc, window: &[(usize, bool)], copies: bool) -> (Vec<Slice>, Vec<Slice>) {
    let mut own = Vec::new();
    let mut copied = Vec::new();
    for (n, copy) in window {
        // The file may have been rewound since the sync, leaving fewer turns than were stored.
        let Some(turn) = n.checked_sub(1).and_then(|i| doc.turns.get(i)) else { continue };
        let slice = Slice { turn: turn.n - 1, lo: 0, hi: turn.parts.len() };
        if *copy && !copies {
            copied.push(slice);
        } else {
            own.push(slice);
        }
    }
    (own, copied)
}

/// Render a session; a file that fails to parse or panics the reader is `None`.
pub(crate) fn open(path: &str) -> Option<Doc> {
    std::panic::catch_unwind(|| Doc::open(Path::new(path)).ok()).ok().flatten()
}

#[derive(Debug, Clone)]
pub struct SessionHits {
    pub session: InScope,
    pub first: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    pub hits: Vec<Hit>,
    has_user_hit: bool,
    /// When each hit's turn happened, for `--by day`.
    pub when: Vec<Option<DateTime<Utc>>>,
    /// Matches in turns copied from another session, which are counted there.
    pub in_copies: usize,
}

impl SessionHits {
    pub fn matches(&self) -> usize {
        self.hits.iter().map(|h| h.count).sum()
    }

    fn turns(&self) -> usize {
        let mut turns: Vec<usize> = self.hits.iter().map(|h| h.turn).collect();
        turns.sort_unstable();
        turns.dedup();
        turns.len()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Matching documents in display order.
    pub sessions: Vec<SessionHits>,
    /// Sessions in scope that could not be rendered.
    pub unread: usize,
    tree: bool,
}

/// Search every session in scope.
pub fn search(conn: &Connection, q: &Query, copies: bool) -> Result<Found> {
    search_with(conn, q, copies, &Options::default())
}

#[derive(Default)]
pub struct Options {
    pub tree: bool,
    pub conversation: bool,
    pub recent: bool,
    pub context: usize,
}

fn matches(doc: &Doc, session: InScope, slices: &[Slice], q: &Query, opts: &Options) -> SessionHits {
    let mut hits = find::hits(doc, slices, q);
    if opts.recent {
        hits.sort_by_key(|h| std::cmp::Reverse((doc.turns[h.turn - 1].ts, h.turn)));
    }
    if opts.conversation {
        hits.retain(|h| matches!(doc.turns[h.turn - 1].kind, Kind::User | Kind::Assistant | Kind::Command));
        hits.sort_by_key(|h| !doc.turns[h.turn - 1].kind.is_user_side());
    }
    for h in &mut hits {
        let i = h.turn - 1;
        let turn = &doc.turns[i];
        if opts.conversation {
            h.text = format!("{}  {}", turn.kind.label(), h.text.trim_start_matches("prose   "));
        }
        if opts.context > 0 {
            let start = slices.partition_point(|s| s.turn < i.saturating_sub(opts.context));
            for s in slices[start..].iter().take_while(|s| s.turn <= i.saturating_add(opts.context)).filter(|s| s.turn != i) {
                let t = &doc.turns[s.turn];
                if matches!(t.kind, Kind::User | Kind::Assistant | Kind::Command) {
                    h.text.push_str(&format!("\n    {} {}  {}", t.addr(), t.kind.label(), one_line(&t.prose(), 160)));
                }
            }
        }
    }
    let stamps = || slices.iter().filter_map(|s| doc.turns[s.turn].ts);
    let when = hits.iter().map(|h| doc.turns[h.turn - 1].ts).collect();
    let has_user_hit = hits.iter().any(|h| doc.turns[h.turn - 1].kind.is_user_side());
    SessionHits { first: stamps().min(), last: stamps().max(), session, hits, has_user_hit, when, in_copies: 0 }
}

pub fn search_with(conn: &Connection, q: &Query, copies: bool, opts: &Options) -> Result<Found> {
    let mut workers: BTreeMap<(String, i64), Vec<_>> = BTreeMap::new();
    if opts.tree {
        for (key, worker) in scope::workers_in_tree(conn)? {
            workers.entry((worker.id.clone(), worker.key)).or_default().push((worker, scope::all_turns(conn, key)?));
        }
    }
    let mut work = Vec::new();
    for session in scope::sessions_in_scope(conn)? {
        let window = scope::turns_in_window(conn, session.key)?;
        let owned = workers.remove(&(session.id.clone(), session.key)).unwrap_or_default();
        work.push((session, window));
        work.extend(owned);
    }
    // An owner that failed to load is no document, but its workers are; by owner id, so pages keep their order.
    work.extend(workers.into_values().flatten());
    let searched: Vec<Found> = work
        .into_par_iter()
        .map(|(session, window)| {
            let Some(doc) = open(&session.path) else { return Found { unread: 1, ..Found::default() } };
            let (own, copied) = slices(&doc, &window, copies);
            let mut root = matches(&doc, session.clone(), &own, q, opts);
            root.in_copies = find::hits(&doc, &copied, q).iter().map(|h| h.count).sum();
            let mut out = Found::default();
            if !root.hits.is_empty() || root.in_copies > 0 {
                out.sessions.push(root);
            }
            if opts.tree {
                out.unread = crate::family::visit(&doc, &session.sid, |sid, child| {
                    let slices = child.slices(None, None).unwrap_or_default();
                    let results = matches(child, InScope { sid, ..session.clone() }, &slices, q, opts);
                    if !results.hits.is_empty() {
                        out.sessions.push(results);
                    }
                });
            }
            out
        })
        .collect();
    let unread = searched.iter().map(|s| s.unread).sum();
    let mut sessions: Vec<_> = searched.into_iter().flat_map(|s| s.sessions).collect();
    if opts.recent {
        sessions.sort_by_key(|s| std::cmp::Reverse(s.when.iter().max().copied().flatten()));
    }
    if opts.conversation {
        sessions.sort_by_key(|s| !s.has_user_hit);
    }
    Ok(Found { sessions, unread, tree: opts.tree })
}

impl Found {
    /// `12 matches in 1 session (prose 10 · calls 2 · results 0) · 4 more in copied turns, skipped`.
    pub fn summary(&self, pattern: &str) -> String {
        let all = self.sessions.iter().flat_map(|s| &s.hits);
        let total: usize = all.clone().map(|h| h.count).sum();
        let holding = self.sessions.iter().filter(|s| !s.hits.is_empty());
        let parents = holding.clone().map(|s| s.session.key).collect::<BTreeSet<_>>().len();
        let documents = holding.count();
        let detail = if self.tree { format!("{} document{} across ", commas(documents), if documents == 1 { "" } else { "s" }) } else { String::new() };
        let mut line = if total == 0 {
            format!("no match for /{pattern}/ in scope")
        } else {
            format!(
                "{} match{} in {detail}{} session{} ({})",
                commas(total),
                if total == 1 { "" } else { "es" },
                commas(parents),
                if parents == 1 { "" } else { "s" },
                find::tally(all)
            )
        };
        let in_copies: usize = self.sessions.iter().map(|s| s.in_copies).sum();
        if in_copies > 0 {
            line.push_str(&format!(" · {} more in copied turns, skipped", commas(in_copies)));
        }
        if self.unread > 0 {
            line.push_str(&format!(
                " · {} {}{} could not be rendered",
                self.unread,
                if self.tree { "document" } else { "session" },
                if self.unread == 1 { "" } else { "s" }
            ));
        }
        line + "\n"
    }

    fn session_line(s: &SessionHits, zone: Zone) -> String {
        let day = |t: Option<DateTime<Utc>>| zone.stamp(t.map(crate::rows::iso).as_deref(), "%m-%d");
        format!(
            "{}  {}  {}  {} → {}   {} in {} turn{}\n",
            s.session.sid,
            s.session.provider,
            s.session.label.as_deref().unwrap_or("-"),
            day(s.first),
            day(s.last),
            commas(s.matches()),
            s.turns(),
            if s.turns() == 1 { "" } else { "s" }
        )
    }

    /// One entry per session: its line, and with `max` above zero its first `max` hits.
    pub fn entries(&self, max: usize, zone: Zone, more: &dyn Fn(&str) -> String) -> Vec<Entry> {
        self.sessions
            .iter()
            .filter(|s| !s.hits.is_empty())
            .map(|s| {
                let mut text = Self::session_line(s, zone);
                for h in s.hits.iter().take(max) {
                    text.push_str(&format!("  {}\n", h.line()));
                }
                if max > 0 && s.hits.len() > max {
                    text.push_str(&format!("  more in that session: {}\n", more(&s.session.sid)));
                }
                Entry { text, cursor: s.session.sid.clone() }
            })
            .collect()
    }

    /// Matches and sessions per workspace, or per day of the turn each match is in.
    pub fn totals(&self, by_day: bool, zone: Zone) -> String {
        let mut groups: BTreeMap<String, (usize, BTreeSet<i64>)> = BTreeMap::new();
        for s in &self.sessions {
            for (h, when) in s.hits.iter().zip(&s.when) {
                let key = if by_day {
                    zone.stamp(when.map(crate::rows::iso).as_deref(), "%Y-%m-%d")
                } else {
                    s.session.label.clone().unwrap_or_else(|| "-".to_string())
                };
                let group = groups.entry(key).or_default();
                group.0 += h.count;
                group.1.insert(s.session.key);
            }
        }
        let mut rows: Vec<(String, usize, usize)> = groups.into_iter().map(|(k, (n, sids))| (k, n, sids.len())).collect();
        if !by_day {
            rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        let width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
        rows.iter()
            .map(|(key, matches, sessions)| {
                let pad = " ".repeat(width - key.chars().count());
                format!("{key}{pad}  {} in {} session{}\n", commas(*matches), sessions, if *sessions == 1 { "" } else { "s" })
            })
            .collect()
    }
}
