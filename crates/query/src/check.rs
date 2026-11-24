//! `sessions check`: whether each quote a reader reported is at the address it gave.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use claude_code_manager_core::session::reader::one_line;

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

/// `<sid> #n`, `<sid> n` or `<sid> <turn id>`, with any `.k` dropped: the session's key and the turn's ordinal.
fn resolve(conn: &Connection, addr: &str) -> Result<Option<(i64, String, i64)>> {
    let mut words = addr.split_whitespace();
    let (Some(sid), Some(turn), None) = (words.next(), words.next(), words.next()) else { return Ok(None) };
    let sid = sid.to_ascii_lowercase();
    let mut q = conn.prepare_cached("select x.session, x.sid from x_sessions x join s_sessions s on s.key = x.session where s.id like ? || '%'")?;
    let sessions = q.query_map([sid.replace(['%', '_'], "")], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let [(key, sid)] = sessions.as_slice() else { return Ok(None) };
    let turn = turn.split('.').next().unwrap_or(turn).trim_start_matches('#').to_ascii_lowercase();
    let ordinal = turn.len() <= 6 && !turn.is_empty() && turn.bytes().all(|b| b.is_ascii_digit());
    let n: Option<i64> = if ordinal {
        conn.query_row("select n from s_turns where session = ? and n = ?", params![key, turn.parse::<i64>()?], |r| r.get(0)).optional()?
    } else {
        // Stored ids are the shortest unique prefix; the address may give more of the uuid, or the same.
        let mut q = conn.prepare_cached("select n from s_turns where session = ?1 and id <> '' and (id like ?2 || '%' or ?2 like id || '%')")?;
        let hits = q.query_map(params![key, turn.replace(['%', '_'], "")], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        match hits.as_slice() {
            [n] => Some(*n),
            _ => None,
        }
    };
    Ok(n.map(|n| (*key, sid.clone(), n)))
}

fn status(conn: &Connection, addr: &str, quote: &str) -> Result<Status> {
    let quote = normal(quote);
    let Some((key, sid, n)) = resolve(conn, addr)? else { return Ok(Status::Missing) };
    if quote.is_empty() {
        return Ok(Status::Missing);
    }
    let mut q = conn.prepare_cached("select n, text from s_turns where session = ? and n between ? and ? order by n")?;
    let near = q
        .query_map(params![key, n - NEAR, n + NEAR], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let holders: Vec<i64> = near.iter().filter(|(_, text)| normal(text).contains(&quote)).map(|(m, _)| *m).collect();
    Ok(if holders.contains(&n) {
        Status::Ok
    } else if holders.is_empty() {
        Status::Missing
    } else if holders.len() == 1 && quote.chars().count() >= MIN_MOVED {
        Status::Moved(format!("{sid} #{}", holders[0]))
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
pub fn check(conn: &Connection, text: &str) -> Result<Checked> {
    let mut results: Vec<(usize, Status)> = Vec::new();
    let mut detail = String::new();
    let mut fixed = String::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            fixed.push_str(line);
            fixed.push('\n');
            continue;
        }
        let parsed = serde_json::from_str::<Value>(line).ok().filter(Value::is_object);
        let fields = parsed.as_ref().and_then(|v| Some((v.get("addr")?.as_str()?.to_string(), v.get("quote")?.as_str()?.to_string())));
        let st = match &fields {
            Some((addr, quote)) => status(conn, addr, quote)?,
            None => Status::Invalid("not a JSON object with addr and quote".to_string()),
        };
        let mut out = line.to_string();
        if let (Some(mut v), Some((addr, quote))) = (parsed, fields) {
            let obj = v.as_object_mut().expect("filtered to objects");
            match &st {
                Status::Ok | Status::Invalid(_) => {}
                // A moved line gets its address; `--fix` never picks among several candidates.
                Status::Moved(to) => {
                    obj.insert("addr".to_string(), json!(to));
                    obj.remove("check");
                    out = v.to_string();
                }
                Status::Ambiguous | Status::Missing => {
                    obj.insert("check".to_string(), json!(st.label()));
                    out = v.to_string();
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
