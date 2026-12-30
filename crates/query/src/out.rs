//! Output shared by the commands: numbers, local times, and pages that stop at a token budget.

use chrono::{DateTime, Local, Utc};
use claude_code_manager_core::session::reader::chars_for;

pub fn commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", commas(n), if n == 1 { one } else { many })
}

/// How the commands an output suggests start: `ccm` with the flags that name the store this one read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commands {
    pub session: String,
    pub sessions: String,
}

impl Default for Commands {
    fn default() -> Self {
        Commands { session: "ccm session".into(), sessions: "ccm sessions".into() }
    }
}

/// How the commands print a stored UTC timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Local,
    Utc,
}

impl Zone {
    /// `ts` (as stored) in this zone under `format`, or empty when it does not parse.
    pub fn stamp(self, ts: Option<&str>, format: &str) -> String {
        let Some(t) = ts.and_then(|t| t.parse::<DateTime<Utc>>().ok()) else { return String::new() };
        match self {
            Zone::Utc => t.format(format).to_string(),
            Zone::Local => t.with_timezone(&Local).format(format).to_string(),
        }
    }
}

/// One entry of a paged listing: printed whole or left for the next page.
#[derive(Debug, Clone)]
pub struct Entry {
    pub text: String,
    /// What `--after` takes to continue with the entry that follows this one.
    pub cursor: String,
}

/// The entries after `after`, when it names one of them.
pub fn resume<'a>(entries: &'a [Entry], after: Option<&str>) -> anyhow::Result<&'a [Entry]> {
    resume_by(entries, after, |e| &e.cursor)
}

pub fn resume_by<'a, T>(entries: &'a [T], after: Option<&str>, cursor: impl Fn(&T) -> &str) -> anyhow::Result<&'a [T]> {
    let Some(after) = after else { return Ok(entries) };
    match entries.iter().position(|e| cursor(e) == after) {
        Some(i) => Ok(&entries[i + 1..]),
        None => anyhow::bail!("--after {after}: no such entry in this listing (the scope, sort and filters must match the page it came from)"),
    }
}

/// The entries that fit `budget` tokens (at least one), and the cursor to continue from when some are left.
pub fn page(entries: &[Entry], budget: Option<usize>) -> (String, Option<(&str, usize)>) {
    let limit = budget.map(chars_for);
    let mut out = String::new();
    let mut used = 0usize;
    for (i, e) in entries.iter().enumerate() {
        let size = e.text.chars().count();
        if i > 0 && limit.is_some_and(|l| used + size > l) {
            return (out, Some((entries[i - 1].cursor.as_str(), entries.len() - i)));
        }
        out.push_str(&e.text);
        used += size;
    }
    (out, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_stops_at_a_whole_entry_and_resumes_after_it() {
        let entries: Vec<Entry> = (1..=5).map(|i| Entry { text: format!("entry {i}\n"), cursor: format!("c{i}") }).collect();
        let (first, more) = page(&entries, Some(5));
        assert_eq!((first.as_str(), more), ("entry 1\nentry 2\n", Some(("c2", 3))));
        let rest = resume(&entries, Some("c2")).unwrap();
        let (second, more) = page(rest, None);
        assert_eq!((second.as_str(), more), ("entry 3\nentry 4\nentry 5\n", None));
        // An entry larger than the budget is still printed, so a page always moves forward.
        assert_eq!(page(&entries, Some(1)).0, "entry 1\n");
        assert!(resume(&entries, Some("nope")).is_err());
        assert_eq!(commas(1234567), "1,234,567");
    }
}
