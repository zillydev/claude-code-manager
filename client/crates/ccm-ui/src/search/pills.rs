//! The read-only pills under the find field: how the query parses, one pill per narrowing in this order
//! (`machine:`, `in:`, `session:`, `provider:`, `from:`, the dates, each tag, bookmarked, archived, `tool:`, `has:link`) and the
//! free text last, in quotes. Dates are parsed and shown at one offset, so a pill reads back the minute that was typed.

use ccm_domain::Provider;
use ccm_domain::find::query::{LocalDateTime, SearchQuery};

/// The pills for `input`, empty while it narrows nothing.
pub fn pills(input: &str) -> Vec<String> {
    let q = SearchQuery::parse(input, 0);
    let mut out = Vec::new();
    let mut add = |key: &str, value: &str| out.push(format!("{key}: {value}"));
    if let Some(machine) = &q.machine {
        add("machine", machine);
    }
    if let Some(project) = &q.project {
        add("in", project);
    }
    if let Some(session) = &q.session {
        add("session", session);
    }
    if let Some(provider) = q.provider {
        add("provider", full_name(provider));
    }
    if let Some(role) = q.role {
        add("from", role.as_str());
    }
    for (key, at) in [("after", q.after), ("before", q.before)] {
        if let Some(at) = at.and_then(|secs| LocalDateTime::from_epoch_secs(secs, 0)) {
            add(key, &date(at));
        }
    }
    for tag in &q.tags {
        add("tag", tag);
    }
    if q.bookmarked {
        out.push("⚑ bookmarked".to_owned());
    }
    if q.archived {
        out.push("archived".to_owned());
    }
    if let Some(tool) = &q.tool {
        out.push(format!("tool: {tool}"));
    }
    if q.has_link {
        out.push("has link".to_owned());
    }
    if !q.text.is_empty() {
        out.push(format!("\"{}\"", q.text));
    }
    out
}

/// Each CLI's full name.
fn full_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Agy => "Antigravity CLI",
        Provider::Codex => "Codex CLI",
        Provider::OpenCode => "OpenCode",
    }
}

/// `yyyy-mm-dd`, with `Thh:mm` when the minute is not midnight.
fn date(at: LocalDateTime) -> String {
    let day = format!("{:04}-{:02}-{:02}", at.year, at.month, at.day);
    if at.hour == 0 && at.minute == 0 { day } else { format!("{day}T{:02}:{:02}", at.hour, at.minute) }
}
