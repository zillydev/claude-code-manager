//! A question call (`is_ask_tool`) as its card reads it: the user's answer when the
//! result records one (the answer bubble on the user's side), else the question card's lines, the picked options marked
//! by colour only so the drawn text never moves.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use ccm_domain::appearance::is_dismissed_ask;
use serde_json::Value;

use super::json::is_true;
use crate::transcript::shots::ask_paths;

/// One drawn line of a question card.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AskLine {
    pub kind: AskKind,
    pub text: String,
    /// A picked option, a typed answer, or "Chat about this": drawn in the accent.
    pub chosen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AskKind {
    Question,
    Option,
    Typed,
    Preview,
    Blank,
    Outcome,
}

/// One option of an answered question.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AskOption {
    pub label: String,
    pub description: String,
    /// Under a picked option only, as Claude Code showed it at decision time.
    pub preview: String,
    pub picked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AskItem {
    pub header: String,
    pub question: String,
    pub multi: bool,
    pub options: Vec<AskOption>,
    pub typed: String,
}

/// What the user replied: each question's options and typed answer, or, with none answered, the outcome.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AskReply {
    pub items: Vec<AskItem>,
    pub outcome: Option<AskLine>,
    /// Codex's question as it posted it, on its own side: the user's answer is a prompt further down.
    pub posted: bool,
}

/// A row of the answer bubble: question `i`'s header, question, option `j` and its preview, typed answer; or the
/// outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AskRow {
    Header(usize),
    Question(usize),
    Option(usize, usize),
    Preview(usize, usize),
    Typed(usize),
    Outcome,
}

impl AskItem {
    /// The header in small capitals, as drawn.
    pub fn header_text(&self) -> String {
        format!("{}{}", self.header, if self.multi { " · pick any" } else { "" }).to_uppercase()
    }

    /// The image files it names, as written.
    pub fn images(&self) -> Vec<String> {
        ask_paths(&self.question, self.options.iter().map(|o| o.description.as_str()))
    }
}

impl AskOption {
    /// `label — description`, or the label alone.
    pub fn says(&self) -> String {
        if self.description.is_empty() { self.label.clone() } else { format!("{} — {}", self.label, self.description) }
    }
}

impl AskReply {
    /// Each row the bubble draws, in order, with its text.
    pub fn rows(&self) -> Vec<(AskRow, String)> {
        let mut rows = Vec::new();
        for (i, it) in self.items.iter().enumerate() {
            if !it.header.is_empty() {
                rows.push((AskRow::Header(i), it.header_text()));
            }
            rows.push((AskRow::Question(i), it.question.clone()));
            for (j, o) in it.options.iter().enumerate() {
                rows.push((AskRow::Option(i, j), o.says()));
                if !o.preview.is_empty() {
                    rows.push((AskRow::Preview(i, j), o.preview.clone()));
                }
            }
            if !it.typed.is_empty() {
                rows.push((AskRow::Typed(i), it.typed.clone()));
            }
        }
        rows.extend(self.outcome.as_ref().map(|o| (AskRow::Outcome, outcome_text(o).to_owned())));
        rows
    }

    /// The bubble's text as drawn, a line per row.
    pub fn text(&self) -> String {
        self.rows().into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n")
    }

    /// Where each row's text sits in `text()`.
    pub fn spans(&self) -> HashMap<AskRow, Range<usize>> {
        let mut at = 0;
        let mut out = HashMap::new();
        for (row, t) in self.rows() {
            out.insert(row, at..at + t.len());
            at += t.len() + 1;
        }
        out
    }
}

/// An outcome line without its `↳`, as the bubble draws it.
pub fn outcome_text(o: &AskLine) -> &str {
    o.text.trim_start().trim_start_matches("↳ ")
}

struct Question<'a> {
    /// What Codex answers it by.
    id: &'a str,
    text: &'a str,
    header: &'a str,
    multi: bool,
    /// (label, description, preview); Agy writes each option as a bare string, its label.
    options: Vec<(&'a str, &'a str, &'a str)>,
}

fn questions(input: &Value) -> Option<Vec<Question<'_>>> {
    let list = input.get("questions")?.as_array().filter(|l| !l.is_empty())?;
    fn s<'a>(v: &'a Value, k: &str) -> &'a str {
        v.get(k).and_then(Value::as_str).unwrap_or_default()
    }
    Some(
        list.iter()
            .map(|q| Question {
                id: s(q, "id"),
                text: ["question", "title"].into_iter().map(|k| s(q, k)).find(|t| !t.is_empty()).unwrap_or_default(),
                header: s(q, "header"),
                multi: ["multiSelect", "is_multi_select", "multiple"].iter().any(|k| is_true(q, k)),
                options: q
                    .get("options")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|o| match o.as_str() {
                        Some(label) => (label, "", ""),
                        None => (s(o, "label"), s(o, "description"), s(o, "preview")),
                    })
                    .collect(),
            })
            .collect(),
    )
}

/// The question card's lines, the picked options marked; `None` for a malformed input (it reads as JSON then).
pub fn lines(input: &Value, result: Option<&str>) -> Option<Vec<AskLine>> {
    let qs = questions(input)?;
    let answers = result.and_then(|r| said(r, &qs));
    let mut out = Vec::new();
    let line = |kind, text: String, chosen| AskLine { kind, text, chosen };
    for (i, q) in qs.iter().enumerate() {
        if q.text.is_empty() && q.options.is_empty() {
            return None;
        }
        if i > 0 {
            out.push(line(AskKind::Blank, String::new(), false));
        }
        let multi = if q.multi { " (pick any)" } else { "" };
        let head = if q.header.is_empty() { format!("{}{multi}", q.text) } else { format!("{} · {}{multi}", q.header, q.text) };
        out.push(line(AskKind::Question, head, false));
        let Said { picked, typed } = answers.as_ref().and_then(|a| a.get(i)).cloned().unwrap_or_default();
        for &(label, desc, preview) in &q.options {
            let chosen = picked.contains(&label);
            let text = if desc.is_empty() { format!("  • {label}") } else { format!("  • {label} — {desc}") };
            out.push(line(AskKind::Option, text, chosen));
            if chosen && !preview.is_empty() {
                out.extend(preview.split('\n').map(|l| line(AskKind::Preview, format!("      {l}"), false)));
            }
        }
        if !typed.is_empty() {
            out.push(line(AskKind::Typed, format!("  ↳ {typed}"), true));
        }
    }
    if answers.is_none() {
        out.extend(result.and_then(unanswered));
    }
    Some(out)
}

/// The lines as drawn, one under another.
pub fn text(lines: &[AskLine]) -> String {
    lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
}

/// The user's side of a question call, or `None` when there is none to show: no result yet, a result in a wording
/// not understood (an error), or a malformed input.
pub fn reply(input: &Value, result: Option<&str>) -> Option<AskReply> {
    let result = result?;
    let qs = questions(input)?;
    let answers = said(result, &qs);
    let outcome = if answers.is_none() { Some(unanswered(result)?) } else { None };
    let answers = answers.unwrap_or_else(|| vec![Said::default(); qs.len()]);
    let items = qs
        .iter()
        .zip(answers)
        .map(|(q, Said { picked, typed })| {
            let options = q
                .options
                .iter()
                .map(|&(label, description, preview)| {
                    let on = picked.contains(&label);
                    AskOption {
                        label: label.into(),
                        description: description.into(),
                        preview: if on { preview.into() } else { String::new() },
                        picked: on,
                    }
                })
                .collect();
            AskItem { header: q.header.into(), question: q.text.into(), multi: q.multi, options, typed }
        })
        .collect();
    Some(AskReply { items, outcome, posted: false })
}

/// A question Codex asks without waiting (`is_posted_ask`), answered or not; `None` for a malformed input.
pub fn posted(input: &Value) -> Option<AskReply> {
    let items: Vec<AskItem> = questions(input)?
        .iter()
        .map(|q| {
            let option = |&(label, description, _): &(&str, &str, &str)| AskOption {
                label: label.into(),
                description: description.into(),
                preview: String::new(),
                picked: false,
            };
            let options = q.options.iter().map(option).collect();
            AskItem { header: q.header.into(), question: q.text.into(), multi: q.multi, options, typed: String::new() }
        })
        .collect();
    items.iter().all(|i| !i.question.is_empty()).then_some(AskReply { items, outcome: None, posted: true })
}

/// What the user said to one question: the labels picked, and what was typed.
#[derive(Clone, Default)]
struct Said<'a> {
    picked: Vec<&'a str>,
    typed: String,
}

/// What a result says to each of `qs`, in order; `None` when it answers none of them.
fn said<'a>(result: &str, qs: &[Question<'a>]) -> Option<Vec<Said<'a>>> {
    if let Some(by_id) = codex_answers(result) {
        let all: Vec<Said<'_>> = qs.iter().map(|q| by_id.get(q.id).map(|list| listed(q, list)).unwrap_or_default()).collect();
        return all.iter().any(|s| !s.picked.is_empty() || !s.typed.is_empty()).then_some(all);
    }
    let answers = parse_answers(result, &qs.iter().map(|q| q.text).collect::<Vec<_>>());
    let one = |q: &Question<'a>| {
        let (picked, typed) = picks(&q.options.iter().map(|o| o.0).collect::<Vec<_>>(), answers.get(q.text));
        Said { picked, typed }
    };
    (!answers.is_empty()).then(|| qs.iter().map(one).collect())
}

/// What Codex puts before the words typed beside an option.
const USER_NOTE: &str = "user_note: ";

/// Codex's `{"answers":{"<question id>":{"answers":[…]}}}`, each list by its question's id.
fn codex_answers(result: &str) -> Option<HashMap<String, Vec<String>>> {
    let result: Value = serde_json::from_str(result).ok()?;
    let texts = |v: &Value| v.get("answers")?.as_array().map(|l| l.iter().filter_map(Value::as_str).map(str::to_owned).collect());
    Some(result.get("answers")?.as_object()?.iter().filter_map(|(id, v)| Some((id.clone(), texts(v)?))).collect())
}

/// Codex's `list` for `q`: each entry is a whole label or typed text.
fn listed<'a>(q: &Question<'a>, list: &[String]) -> Said<'a> {
    let mut out = Said::default();
    let mut typed = Vec::new();
    for entry in list {
        match q.options.iter().find(|o| o.0 == entry) {
            Some(o) => out.picked.push(o.0),
            None => typed.push(entry.strip_prefix(USER_NOTE).unwrap_or(entry).trim()),
        }
    }
    out.typed = typed.join(", ");
    out
}

/// The labels an answer picked, and what was typed instead. A single pick is written raw, commas and all; several are
/// comma-joined and read label by label, longest first, so a label holding ", " stays whole; leftovers are a typed
/// answer's pieces.
fn picks<'a>(labels: &[&'a str], answer: Option<&String>) -> (Vec<&'a str>, String) {
    let Some(answer) = answer else { return (Vec::new(), String::new()) };
    if let Some(l) = labels.iter().find(|l| **l == answer) {
        return (vec![*l], String::new());
    }
    let mut by_len: Vec<&str> = labels.iter().copied().filter(|l| !l.is_empty()).collect();
    by_len.sort_by_key(|l| std::cmp::Reverse(l.len()));
    let (mut picked, mut typed) = (Vec::new(), Vec::new());
    let mut rest = answer.as_str();
    while !rest.is_empty() {
        let label = by_len.iter().find(|l| rest == **l || rest.strip_prefix(**l).is_some_and(|r| r.starts_with(", ")));
        let item = match label {
            Some(l) => {
                picked.push(*l);
                *l
            }
            None => {
                let item = rest.find(", ").map_or(rest, |cut| &rest[..cut]);
                typed.push(item);
                item
            }
        };
        rest = rest.get(item.len() + 2..).unwrap_or_default();
    }
    let typed = if picked.is_empty() { answer.trim().to_owned() } else { typed.join(", ").trim().to_owned() };
    (picked, typed)
}

const SKIPPED: &str = "User Skipped";

/// A card left unanswered on purpose: "Chat about this", or dismissed (Agy's `User Skipped`, Codex's empty answers,
/// else `is_dismissed_ask`).
fn unanswered(result: &str) -> Option<AskLine> {
    let line = |text: &str, chosen| Some(AskLine { kind: AskKind::Outcome, text: format!("  ↳ {text}"), chosen });
    let numbered = numbered(result);
    if !numbered.is_empty() && numbered.iter().all(|(_, v)| v == SKIPPED) {
        return line("Dismissed without an answer", false);
    }
    if result.contains("The user wants to clarify these questions") {
        return line("Chat about this", true);
    }
    if is_dismissed_ask(result) || codex_answers(result).is_some_and(|by_id| by_id.values().all(Vec::is_empty)) {
        return line("Dismissed without an answer", false);
    }
    None
}

/// Agy's answers: each `A<n>:` line opens the nth answer, which runs to the next one.
fn numbered(result: &str) -> Vec<(usize, String)> {
    let mut heads: Vec<(usize, usize, usize)> = Vec::new();
    let mut at = 0;
    for line in result.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix('A') {
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            if digits > 0 && rest[digits..].starts_with(':') {
                let after = &rest[digits + 1..];
                let pad = after.len() - after.trim_start_matches([' ', '\t']).len();
                heads.push((rest[..digits].parse().unwrap_or_default(), at, at + 1 + digits + 1 + pad));
            }
        }
        at += line.len();
    }
    heads
        .iter()
        .enumerate()
        .map(|(i, &(n, _, body))| {
            let end = heads.get(i + 1).map_or(result.len(), |h| h.1);
            (n, result[body..end].trim().to_owned())
        })
        .collect()
}

/// Where the closing sentence after the last answer starts.
fn closer(s: &str) -> usize {
    [". You can now continue", ". Read the answers carefully"].iter().filter_map(|c| s.find(c)).min().unwrap_or(s.len())
}

/// Each question's answer: Claude's `"<question>"="<value>"` pairs (each value runs to the next question), else Agy's
/// numbered answers. Best effort: an unread result marks nothing, never a wrong option.
fn parse_answers(result: &str, qs: &[&str]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut found: Vec<(&str, usize)> = qs.iter().filter_map(|q| result.find(&format!("\"{q}\"=")).map(|at| (*q, at))).collect();
    found.sort_by_key(|f| f.1);
    for (i, &(q, at)) in found.iter().enumerate() {
        let start = at + q.len() + 3;
        let raw = match found.get(i + 1) {
            Some(next) => result.get(start..next.1.saturating_sub(2)).unwrap_or_default(),
            None => {
                let tail = result.get(start..).unwrap_or_default();
                &tail[..closer(tail)]
            }
        };
        if let Some(v) = value(raw) {
            out.insert(q.to_owned(), v);
        }
    }
    if !found.is_empty() {
        return out;
    }
    for (n, v) in numbered(result) {
        if let Some(q) = n.checked_sub(1).and_then(|i| qs.get(i))
            && !v.is_empty()
            && v != SKIPPED
        {
            out.insert((*q).to_owned(), v);
        }
    }
    out
}

/// One pair's value: a pick with its preview (`"<label>" selected preview:\n…`), quoted picks, or a typed note.
fn value(raw: &str) -> Option<String> {
    if raw.starts_with('"')
        && let Some(at) = raw.find("\" selected preview:").filter(|at| *at > 0)
    {
        return Some(raw[1..at].to_owned());
    }
    let raw = if raw.starts_with('"') && !raw.ends_with('"') { &raw[..raw.rfind('"').map_or(0, |i| i + 1)] } else { raw };
    if raw.len() >= 4 && raw.starts_with("\"\"") && raw.ends_with("\"\"") {
        return Some(raw[2..raw.len() - 2].split("\", \"").collect::<Vec<_>>().join(", "));
    }
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        return Some(raw[1..raw.len() - 1].to_owned());
    }
    let notes = raw.strip_prefix("(no option selected)")?.trim_start().strip_prefix("notes:")?.trim();
    (!notes.is_empty()).then(|| notes.to_owned())
}
