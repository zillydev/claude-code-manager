//! `sessions check`: whether each quote a reader reported is at the address it gave.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use claude_code_manager_core::session::reader::{address, one_line, Doc};
use claude_code_manager_core::store::paths::Roots;

use crate::rows::turn_text;

/// How far from its address a quote is looked for, in turns.
const NEAR: i64 = 12;
/// A shorter quote repeats too often for one nearby match to mean it moved.
const MIN_MOVED: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Ok,
    /// Not at its address; exactly one nearby turn holds it.
    Moved(String),
    Ambiguous,
    Missing,
    /// The line is not JSON with an `addr` and a `quote`.
    Invalid(String),
}

impl Status {
    fn label(&self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Moved(_) => "moved",
            Status::Ambiguous => "ambiguous",
            Status::Missing => "missing",
            Status::Invalid(_) => "invalid",
        }
    }
}

/// Whitespace collapsed, case ignored, a trailing `…` dropped.
fn normal(s: &str) -> String {
    let s = s.trim().trim_end_matches('…').trim_end_matches("...");
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The turns near an address: what a moved quote's address names the document by, the addressed turn's ordinal,
/// and each turn's text within [`NEAR`] of it.
struct Near {
    name: String,
    n: i64,
    turns: Vec<(i64, String)>,
}

/// Where quotes are looked for: the store's sessions, and children opened by the reader, each opened once.
pub struct Sources<'a> {
    conn: &'a Connection,
    roots: &'a Roots,
    docs: HashMap<String, Option<(String, Doc)>>,
}

impl<'a> Sources<'a> {
    pub fn new(conn: &'a Connection, roots: &'a Roots) -> Sources<'a> {
        Sources { conn, roots, docs: HashMap::new() }
    }

    /// `<s> #n`, `<s> n` or `<s> <turn id>`, with any `.k` dropped. A child's scoped address (`<sid>/<child>`) is
    /// opened by the reader; a session is read from the store.
    fn near(&mut self, addr: &str) -> Result<Option<Near>> {
        let mut words = addr.split_whitespace();
        let (Some(sid), Some(turn), None) = (words.next(), words.next(), words.next()) else { return Ok(None) };
        let turn = turn.split('.').next().unwrap_or(turn).trim_start_matches('#');
        if !sid.contains('/') {
            return near_stored(self.conn, sid, turn);
        }
        let roots = self.roots;
        let opened = self.docs.entry(sid.to_ascii_lowercase()).or_insert_with(|| address::open(roots, sid).ok().map(|o| (o.name, o.doc)));
        let Some((name, doc)) = opened.as_ref() else { return Ok(None) };
        let Ok(at) = doc.resolve(turn) else { return Ok(None) };
        let n = doc.turns[at.turn].n as i64;
        let turns = doc.turns.iter().map(|t| (t.n as i64, turn_text(t))).filter(|(m, _)| (m - n).abs() <= NEAR).collect();
        Ok(Some(Near { name: name.clone(), n, turns }))
    }
}

/// A stored session's turns near turn `turn` (an ordinal or a turn id) of the session `sid` names.
fn near_stored(conn: &Connection, sid: &str, turn: &str) -> Result<Option<Near>> {
    let Some((key, sid, n)) = resolve(conn, sid, turn)? else { return Ok(None) };
    let mut q = conn.prepare_cached("select n, text from s_turns where session = ? and n between ? and ? order by n")?;
    let turns = q
        .query_map(params![key, n - NEAR, n + NEAR], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(Near { name: sid, n, turns }))
}

/// The session's key and id, and the turn's ordinal.
fn resolve(conn: &Connection, sid: &str, turn: &str) -> Result<Option<(i64, String, i64)>> {
    let mut q = conn.prepare_cached(
        "select x.session, x.sid from x_sessions x join s_sessions s on s.key = x.session where substr(s.id, 1, length(?1)) = ?1 collate nocase",
    )?;
    let sessions = q.query_map([sid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let [(key, sid)] = sessions.as_slice() else { return Ok(None) };
    let ordinal = turn.len() <= 6 && !turn.is_empty() && turn.bytes().all(|b| b.is_ascii_digit());
    let n: Option<i64> = if ordinal {
        conn.query_row("select n from s_turns where session = ? and n = ?", params![key, turn.parse::<i64>()?], |r| r.get(0)).optional()?
    } else {
        // Stored ids are the shortest unique prefix; the address may give more of the uuid, or the same.
        let mut q = conn.prepare_cached(
            "select n from s_turns where session = ?1 and id <> ''
             and substr(id, 1, min(length(id), length(?2))) = substr(?2, 1, min(length(id), length(?2))) collate nocase",
        )?;
        let hits = q.query_map(params![key, turn], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        match hits.as_slice() {
            [n] => Some(*n),
            _ => None,
        }
    };
    Ok(n.map(|n| (*key, sid.clone(), n)))
}

fn status(sources: &mut Sources, addr: &str, quote: &str) -> Result<Status> {
    let quote = normal(quote);
    let Some(Near { name, n, turns }) = sources.near(addr)? else { return Ok(Status::Missing) };
    if quote.is_empty() {
        return Ok(Status::Missing);
    }
    let holders: Vec<i64> = turns.iter().filter(|(_, text)| normal(text).contains(&quote)).map(|(m, _)| *m).collect();
    Ok(if holders.contains(&n) {
        Status::Ok
    } else if holders.is_empty() {
        Status::Missing
    } else if holders.len() == 1 && quote.chars().count() >= MIN_MOVED {
        Status::Moved(format!("{name} #{}", holders[0]))
    } else {
        Status::Ambiguous
    })
}

/// What `check` found, and the file's lines as `--fix` would leave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// One per non-blank line, with its 1-based line number.
    pub results: Vec<(usize, Status)>,
    pub report: String,
    pub fixed: String,
}

/// Check each line of `text`: a JSON object with `addr` and `quote`.
pub fn check(sources: &mut Sources, text: &str) -> Result<Checked> {
    let mut results: Vec<(usize, Status)> = Vec::new();
    let mut detail = String::new();
    let mut fixed = String::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            fixed.push_str(line);
            fixed.push('\n');
            continue;
        }
        let parsed = serde_json::from_str::<Map<String, Value>>(line).ok();
        let fields = parsed.as_ref().and_then(|o| Some((o.get("addr")?.as_str()?.to_string(), o.get("quote")?.as_str()?.to_string())));
        let st = match &fields {
            Some((addr, quote)) => status(sources, addr, quote)?,
            None => Status::Invalid("not a JSON object with addr and quote".to_string()),
        };
        let mut out = line.to_string();
        if let (Some(mut obj), Some((addr, quote))) = (parsed, fields) {
            match &st {
                Status::Invalid(_) => {}
                // A line that never carried a verdict stays byte for byte as it was written.
                Status::Ok => {
                    if obj.remove("check").is_some() {
                        out = serde_json::to_string(&obj)?;
                    }
                }
                // A moved line gets its address; `--fix` never picks among several candidates.
                Status::Moved(to) => {
                    obj.insert("addr".to_string(), json!(to));
                    obj.remove("check");
                    out = serde_json::to_string(&obj)?;
                }
                Status::Ambiguous | Status::Missing => {
                    obj.insert("check".to_string(), json!(st.label()));
                    out = serde_json::to_string(&obj)?;
                }
            }
            if st != Status::Ok {
                let to = match &st {
                    Status::Moved(to) => format!(" → {to}"),
                    _ => String::new(),
                };
                detail.push_str(&format!("L{} {}{to}  {addr}  \"{}\"\n", i + 1, st.label(), one_line(&quote, 80)));
            }
        } else if let Status::Invalid(why) = &st {
            detail.push_str(&format!("L{} invalid  {why}\n", i + 1));
        }
        fixed.push_str(&out);
        fixed.push('\n');
        results.push((i + 1, st));
    }
    let count = |label: &str| results.iter().filter(|(_, s)| s.label() == label).count();
    let mut report = format!(
        "{} quote{} · {} ok · {} moved · {} ambiguous · {} missing",
        results.len(),
        if results.len() == 1 { "" } else { "s" },
        count("ok"),
        count("moved"),
        count("ambiguous"),
        count("missing")
    );
    if count("invalid") > 0 {
        report.push_str(&format!(" · {} invalid", count("invalid")));
    }
    report.push('\n');
    report.push_str(&detail);
    Ok(Checked { results, report, fixed })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_its_session_and_turn_in_any_case_and_no_character_is_a_wildcard() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "create table s_sessions(key int, id text); create table x_sessions(session int, sid text);
             create table s_turns(session int, n int, id text, text text);
             insert into s_sessions values (1, 'ses_0d43eb1c2ffeAbCd'), (2, 'sesX0d43eb1c2ffeAbCd');
             insert into x_sessions values (1, 'ses_0d43eb1c'), (2, 'sesX0d43eb1c');
             insert into s_turns values (1, 1, 'a1a1a1a1', 'one'), (1, 2, 'b2b2b2b2', 'two'), (2, 1, 'c3c3c3c3', 'three');",
        )
        .unwrap();
        let at = |sid: &str, turn: &str| near_stored(&conn, sid, turn).unwrap().map(|near| (near.name, near.n));
        let second = Some(("ses_0d43eb1c".to_string(), 2));
        for sid in ["ses_0d43eb1c", "SES_0D43EB1C2FFEabcd", "ses_0d43eb1c2ffeAbCd"] {
            assert_eq!(at(sid, "2"), second, "{sid}");
            assert_eq!(at(sid, "B2B2"), second, "{sid}: a turn's prefix");
            assert_eq!(at(sid, "b2b2b2b2-0000-0000"), second, "{sid}: more of the turn's id than is stored");
        }
        for (sid, turn) in [("ses%", "2"), ("ses_0d43eb1c", "b%"), ("ses_0d43eb1c", "b2_2"), ("ses_0d43eb1c2ffeAbCdE", "2")] {
            assert_eq!(at(sid, turn), None, "{sid} {turn}");
        }
    }
}
