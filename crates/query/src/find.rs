//! `sessions find`: the reader's search over every session in scope. Each session is rendered
//! and searched whole, so a hit means what it means in `ccm session find`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};
use rayon::prelude::*;
use rusqlite::Connection;

use claude_code_manager_core::session::reader::find::{self, Hit, Query};
use claude_code_manager_core::session::reader::{Doc, Slice};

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
        turns.dedup();
        turns.len()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Sessions with a match, oldest first.
    pub sessions: Vec<SessionHits>,
    /// Sessions in scope that could not be rendered.
    pub unread: usize,
}

/// Search every session in scope.
pub fn search(conn: &Connection, q: &Query, copies: bool) -> Result<Found> {
    let mut work: Vec<(InScope, Vec<(usize, bool)>)> = Vec::new();
    for session in scope::sessions_in_scope(conn)? {
        let window = scope::turns_in_window(conn, session.key)?;
        work.push((session, window));
    }
    let searched: Vec<Option<SessionHits>> = work
        .into_par_iter()
        .map(|(session, window)| {
            let doc = open(&session.path)?;
            let (own, copied) = slices(&doc, &window, copies);
            let hits = find::hits(&doc, &own, q);
            let stamps = || own.iter().filter_map(|s| doc.turns[s.turn].ts);
            Some(SessionHits {
                first: stamps().min(),
                last: stamps().max(),
                when: hits.iter().map(|h| doc.turns[h.turn - 1].ts).collect(),
                in_copies: find::hits(&doc, &copied, q).iter().map(|h| h.count).sum(),
                hits,
                session,
            })
        })
        .collect();
    let unread = searched.iter().filter(|s| s.is_none()).count();
    let sessions = searched.into_iter().flatten().filter(|s| !s.hits.is_empty() || s.in_copies > 0).collect();
    Ok(Found { sessions, unread })
}

impl Found {
    /// `12 matches in 1 session (prose 10 · calls 2 · results 0) · 4 more in copied turns, skipped`.
    pub fn summary(&self, pattern: &str) -> String {
        let all: Vec<Hit> = self.sessions.iter().flat_map(|s| s.hits.iter().cloned()).collect();
        let total: usize = all.iter().map(|h| h.count).sum();
        let holding = self.sessions.iter().filter(|s| !s.hits.is_empty()).count();
        let mut line = if total == 0 {
            format!("no match for /{pattern}/ in scope")
        } else {
            format!(
                "{} match{} in {} session{} ({})",
                commas(total),
                if total == 1 { "" } else { "es" },
                commas(holding),
                if holding == 1 { "" } else { "s" },
                find::tally(&all)
            )
        };
        let in_copies: usize = self.sessions.iter().map(|s| s.in_copies).sum();
        if in_copies > 0 {
            line.push_str(&format!(" · {} more in copied turns, skipped", commas(in_copies)));
        }
        if self.unread > 0 {
            line.push_str(&format!(" · {} session{} could not be rendered", self.unread, if self.unread == 1 { "" } else { "s" }));
        }
        line + "\n"
    }

    fn session_line(s: &SessionHits, zone: Zone) -> String {
        let day = |t: Option<DateTime<Utc>>| zone.stamp(t.map(crate::rows::iso).as_deref(), "%m-%d");
        format!(
            "{}  {}  {}  {} → {}   {} in {} turn{}\n",
            s.session.sid,
            s.session.provider,
            s.session.project.as_deref().unwrap_or("-"),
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
                    text.push_str(&format!("  {}{}\n", h.line, if h.count > 1 { format!("  ×{}", h.count) } else { String::new() }));
                }
                if max > 0 && s.hits.len() > max {
                    text.push_str(&format!("  more in that session: {}\n", more(&s.session.sid)));
                }
                Entry { text, cursor: s.session.sid.clone() }
            })
            .collect()
    }

    /// Matches and sessions per project, or per day of the turn each match is in.
    pub fn totals(&self, by_day: bool, zone: Zone) -> String {
        let mut groups: BTreeMap<String, (usize, Vec<&str>)> = BTreeMap::new();
        for s in &self.sessions {
            for (h, when) in s.hits.iter().zip(&s.when) {
                let key = if by_day {
                    zone.stamp(when.map(crate::rows::iso).as_deref(), "%Y-%m-%d")
                } else {
                    s.session.project.clone().unwrap_or_else(|| "-".to_string())
                };
                let group = groups.entry(key).or_default();
                group.0 += h.count;
                if group.1.last() != Some(&s.session.sid.as_str()) {
                    group.1.push(&s.session.sid);
                }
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
