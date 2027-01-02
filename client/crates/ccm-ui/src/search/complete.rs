//! Global find's autocomplete: the token at the caret, what it could become (an operator while it has no `:`, then a
//! value from what the app knows), and the query once a suggestion is taken. `before:`/`after:` values come from the
//! calendar instead of a list.

use std::collections::HashMap;

use ccm_domain::Provider;
use ccm_domain::find::query::KEYS;

/// The most suggestions a popup lists.
pub const MAX_SUGGESTIONS: usize = 8;

/// Each operator and what it narrows to, as the legend and the operator suggestions say it.
pub const OPERATORS: [(&str, &str); 10] = [
    ("in", "a project"),
    ("from", "user or assistant"),
    ("before", "a date, yyyy-mm-dd"),
    ("after", "a date, yyyy-mm-dd"),
    ("tag", "a tag the session carries"),
    ("is", "bookmarked messages or archived sessions"),
    ("tool", "a tool the message called"),
    ("has", "a link"),
    ("provider", "claude, agy, codex or opencode"),
    ("session", "a session's id or name"),
];

/// `machine:`, offered only while a remote machine is configured.
pub const MACHINE_OPERATOR: (&str, &str) = ("machine", "This Mac or a remote's name");

/// The operators offered: `machine:` first while any remote is configured.
pub fn operators_offered(remotes: bool) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    remotes.then_some(&MACHINE_OPERATOR).into_iter().chain(OPERATORS.iter())
}

/// The byte range of the token the caret is in (an empty range at the caret between tokens).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// What the token at the caret offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Popup {
    /// Operators or values, best first.
    List(Vec<Suggestion>),
    /// A `before:`/`after:` value: the operator and what is typed after it.
    Calendar { key: &'static str, value: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    pub detail: Option<String>,
    /// What replaces the token: `tag:` for an operator, `tag:bug` for a value.
    pub insert: String,
}

/// What values the app knows: non-archived tags, project names, sessions as (id, name), and tools most used first.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    pub tags: Vec<String>,
    pub projects: Vec<String>,
    pub sessions: Vec<(String, String)>,
    pub tools: Vec<String>,
    /// Every machine's name, This Mac first; empty with no remote configured.
    pub machines: Vec<String>,
}

/// The token around byte `caret` of `text`: runs of non-space, a `"` holding spaces until the next `"`.
pub fn token_at(text: &str, caret: usize) -> Span {
    let caret = caret.min(text.len());
    let mut start = None;
    let mut quoted = false;
    for (at, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        let space = c.is_whitespace() && !quoted;
        match (start, space) {
            (None, false) => start = Some(at),
            (Some(from), true) if (from..=at).contains(&caret) => return Span { start: from, end: at },
            (Some(_), true) => start = None,
            _ => {}
        }
    }
    match start {
        Some(from) if caret >= from => Span { start: from, end: text.len() },
        _ => Span { start: caret, end: caret },
    }
}

/// What the token at `caret` offers, and its span; `None` when nothing fits (a bare word, a finished value).
pub fn popup(text: &str, caret: usize, sources: &Sources) -> Option<(Popup, Span)> {
    let span = token_at(text, caret);
    let typed = text.get(span.start..caret.clamp(span.start, span.end))?;
    let Some((key, value)) = typed.split_once(':') else {
        let list = operators(typed, !sources.machines.is_empty());
        return (!list.is_empty()).then_some((Popup::List(list), span));
    };
    let key = KEYS.into_iter().find(|k| k.eq_ignore_ascii_case(key))?;
    if matches!(key, "before" | "after") {
        return Some((Popup::Calendar { key, value: value.to_owned() }, span));
    }
    let list = values(key, value.trim_start_matches('"'), sources);
    (!list.is_empty()).then_some((Popup::List(list), span))
}

/// The operators a word could become; none for an empty word.
fn operators(word: &str, remotes: bool) -> Vec<Suggestion> {
    let word = word.to_ascii_lowercase();
    if word.is_empty() {
        return Vec::new();
    }
    operators_offered(remotes)
        .filter(|(key, _)| key.starts_with(&word))
        .map(|(key, says)| Suggestion { label: format!("{key}:"), detail: Some((*says).to_owned()), insert: format!("{key}:") })
        .collect()
}

/// `key`'s values that contain `typed` (case-insensitive), leaving out one already typed in full.
fn values(key: &'static str, typed: &str, sources: &Sources) -> Vec<Suggestion> {
    let fixed = |names: &[&str]| names.iter().map(|n| ((*n).to_owned(), (*n).to_owned(), None)).collect::<Vec<_>>();
    let named = |names: &[String]| names.iter().map(|n| (n.clone(), n.clone(), None)).collect::<Vec<_>>();
    // (label, value, detail)
    let candidates: Vec<(String, String, Option<String>)> = match key {
        "tag" => named(&sources.tags),
        "in" => named(&sources.projects),
        "provider" => fixed(&Provider::ALL.map(Provider::as_str)),
        "from" => fixed(&["user", "assistant"]),
        "is" => fixed(&["bookmarked", "archived"]),
        "has" => fixed(&["link"]),
        "session" => {
            let ids = session_values(&sources.sessions);
            sources.sessions.iter().zip(ids).map(|((_, name), id)| (name.clone(), id.to_owned(), Some(id.to_owned()))).collect()
        }
        "tool" => named(&sources.tools),
        "machine" | "host" => named(&sources.machines),
        _ => Vec::new(),
    };
    let typed = typed.to_lowercase();
    candidates
        .into_iter()
        .filter(|(label, value, _)| {
            let (label, value) = (label.to_lowercase(), value.to_lowercase());
            value != typed && (label.contains(&typed) || value.starts_with(&typed))
        })
        .take(MAX_SUGGESTIONS)
        .map(|(label, value, detail)| Suggestion { label, detail, insert: format!("{key}:{}", quoted(&value)) })
        .collect()
}

/// What names each session to `session:`, which matches a prefix: its id's first block, or the whole id when another
/// session shares that block, as Codex's do when they start within about a minute.
fn session_values(sessions: &[(String, String)]) -> Vec<&str> {
    let block = |id: &str| id.find('-').unwrap_or(id.len());
    let mut sharing: HashMap<&str, usize> = HashMap::new();
    for (id, _) in sessions {
        *sharing.entry(&id[..block(id)]).or_default() += 1;
    }
    sessions
        .iter()
        .map(|(id, _)| {
            let first = &id[..block(id)];
            if sharing.get(first).is_some_and(|n| *n > 1) { id.as_str() } else { first }
        })
        .collect()
}

/// A value as the grammar reads it back: in quotes when it holds a space.
fn quoted(value: &str) -> String {
    if value.contains(char::is_whitespace) { format!("\"{value}\"") } else { value.to_owned() }
}

/// `text` with `span` replaced by `insert`, and the caret after it. A value is followed by one space so the next token
/// starts there; an operator (ending in `:`) keeps the caret on its value.
pub fn accept(text: &str, span: Span, insert: &str) -> (String, usize) {
    let (head, tail) = (&text[..span.start], &text[span.end..]);
    let spaced = !insert.ends_with(':') && !tail.starts_with(char::is_whitespace);
    let gap = if spaced { " " } else { "" };
    let caret = head.len() + insert.len() + usize::from(!insert.ends_with(':'));
    (format!("{head}{insert}{gap}{tail}"), caret)
}

/// The query with `op:` added after what is typed, and the caret after it (the legend's insert).
pub fn append_operator(text: &str, key: &str) -> (String, usize) {
    let head = text.trim_end();
    let next = if head.is_empty() { format!("{key}:") } else { format!("{head} {key}:") };
    let caret = next.len();
    (next, caret)
}
