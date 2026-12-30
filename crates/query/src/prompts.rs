//! `sessions prompts`: what the user typed across the scope, each prompt with what it answers.

use anyhow::Result;
use regex::Regex;
use rusqlite::Connection;

use claude_code_manager_core::session::reader::one_line;

use crate::derive::head;
use crate::out::{commas, Commands, Entry, Zone};

pub const DEFAULT_CONTEXT: usize = 300;
const PROMPT_CAP: usize = 600;

#[derive(Debug, Clone)]
pub struct Options {
    /// Characters of the reply shown above each prompt.
    pub context: usize,
    /// Print each prompt whole.
    pub full: bool,
    pub grep: Option<Regex>,
    pub after_interrupt: bool,
    pub zone: Zone,
    pub commands: Commands,
}

impl Default for Options {
    fn default() -> Self {
        Options { context: DEFAULT_CONTEXT, full: false, grep: None, after_interrupt: false, zone: Zone::Local, commands: Commands::default() }
    }
}

/// A prompt, or the user's answer to one of the assistant's questions.
#[derive(Debug, Clone, serde::Serialize)]
struct Item {
    sid: String,
    n: usize,
    /// `(k, q)` of the question an answer belongs to.
    question: Option<(usize, usize)>,
    at: String,
    ts: Option<String>,
    provider: String,
    label: Option<String>,
    kind: String,
    source: Option<String>,
    after_interrupt: bool,
    text: String,
    /// The reply's closing text, or for an answer the question asked.
    context: Option<String>,
    last_call: Option<String>,
}

fn items(conn: &Connection, o: &Options) -> Result<Vec<Item>> {
    let mut q = conn.prepare(
        "select p.sid, p.n, null, null, p.at, p.ts, s.label, p.turn_kind, p.source, p.after_interrupt, p.text, p.reply_to, p.last_call, s.started,
                p.provider
         from prompts p join sessions s on s.sid = p.sid
         union all
         select a.sid, a.n, a.k, a.q, a.at, a.ts, s.label, 'answer', null, 0, a.answer, a.question, null, s.started, a.provider
         from questions a join sessions s on s.sid = a.sid where a.answer is not null
         order by 14, 1, 2, 3, 4",
    )?;
    let rows = q.query_map([], |r| {
        let k: Option<i64> = r.get(2)?;
        let q: Option<i64> = r.get(3)?;
        Ok(Item {
            sid: r.get(0)?,
            n: r.get::<_, i64>(1)? as usize,
            question: k.zip(q).map(|(k, q)| (k as usize, q as usize)),
            at: r.get(4)?,
            ts: r.get(5)?,
            provider: r.get(14)?,
            label: r.get(6)?,
            kind: r.get(7)?,
            source: r.get(8)?,
            after_interrupt: r.get::<_, Option<bool>>(9)?.unwrap_or(false),
            text: r.get(10)?,
            context: r.get(11)?,
            last_call: r.get(12)?,
        })
    })?;
    let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    items.retain(|i| {
        (!o.after_interrupt || i.after_interrupt) && o.grep.as_ref().is_none_or(|re| re.is_match(&i.text))
    });
    Ok(items)
}

fn body(item: &Item, o: &Options) -> String {
    let text = item.text.trim();
    let total = text.chars().count();
    let shown = if o.full || total <= PROMPT_CAP { text.to_string() } else { head(text, PROMPT_CAP).to_string() };
    let mut out = String::new();
    let bang = if item.kind == "bash" { "! " } else { "" };
    for (i, line) in shown.lines().enumerate() {
        out.push_str(&format!("  > {}{line}\n", if i == 0 { bang } else { "" }));
    }
    if shown.is_empty() {
        out.push_str("  >\n");
    }
    if shown.chars().count() < total {
        out.push_str(&format!("  …[+{} chars · {} show {}]\n", commas(total - PROMPT_CAP), o.commands.session, item.at));
    }
    out
}

/// How many prompts and answers the entries hold, by session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub sessions: usize,
    pub prompts: usize,
    pub answers: usize,
}

/// One entry per prompt and per answer, sessions oldest first. A session's first entry carries its header.
pub fn entries(conn: &Connection, o: &Options) -> Result<(Vec<Entry>, Counts)> {
    listing(conn, o, false)
}

pub fn listing(conn: &Connection, o: &Options, jsonl: bool) -> Result<(Vec<Entry>, Counts)> {
    let items = items(conn, o)?;
    let mut counts = Counts::default();
    let mut out: Vec<Entry> = Vec::with_capacity(items.len());
    let mut i = 0usize;
    while i < items.len() {
        let j = (i..items.len()).find(|j| items[*j].sid != items[i].sid).unwrap_or(items.len());
        let session = &items[i..j];
        let answers = session.iter().filter(|x| x.question.is_some()).count();
        counts.sessions += 1;
        counts.prompts += session.len() - answers;
        counts.answers += answers;
        let day = |ts: Option<&String>| o.zone.stamp(ts.map(String::as_str), "%m-%d");
        let stamps = || session.iter().filter_map(|x| x.ts.as_ref());
        let mut header = format!(
            "══ {} · {} · {} · {} → {} · {} prompt{}",
            session[0].sid,
            session[0].provider,
            session[0].label.as_deref().unwrap_or("-"),
            day(stamps().min()),
            day(stamps().max()),
            session.len() - answers,
            if session.len() - answers == 1 { "" } else { "s" }
        );
        if answers > 0 {
            header.push_str(&format!(" · {answers} answer{}", if answers == 1 { "" } else { "s" }));
        }
        header.push('\n');
        for (at, item) in session.iter().enumerate() {
            let mut text = if at == 0 { header.clone() } else { String::new() };
            let mut flags: Vec<&str> = Vec::new();
            if item.after_interrupt {
                flags.push("after-interrupt");
            }
            match item.source.as_deref() {
                None | Some("typed") => {}
                Some(source) => flags.push(source),
            }
            if item.question.is_some() {
                flags.push("answer");
            }
            text.push_str(&format!("{} #{} · {}", item.at, item.n, o.zone.stamp(item.ts.as_deref(), "%m-%d %H:%M")));
            for f in flags {
                text.push_str(&format!(" · {f}"));
            }
            text.push('\n');
            match (&item.question, &item.context, &item.last_call) {
                (Some(_), Some(question), _) => text.push_str(&format!("  question: {}\n", one_line(question, o.context.max(2)))),
                (None, Some(reply), _) if o.context > 0 => text.push_str(&format!("  reply: {}\n", one_line(reply, o.context.max(2)))),
                (None, None, Some(call)) => text.push_str(&format!("  last call: ▸ {}\n", one_line(call, 160))),
                _ => {}
            }
            text.push_str(&body(item, o));
            text.push('\n');
            let cursor = match item.question {
                Some((k, q)) => format!("{}/{}.{k}.{q}", item.sid, item.n),
                None => format!("{}/{}", item.sid, item.n),
            };
            if jsonl {
                let mut row = serde_json::to_value(item)?;
                row["cursor"] = serde_json::json!(cursor);
                text = row.to_string();
            }
            out.push(Entry { text, cursor });
        }
        i = j;
    }
    Ok((out, counts))
}
