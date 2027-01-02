//! Global find's Discord-style query grammar: `key:value` operators (values may be `"quoted"`) mixed with free text.
//! A malformed operator value becomes a readable error, never a panic, and an unknown `key:value` stays free text.

mod date;
mod tokens;

#[cfg(test)]
mod proptests;
#[cfg(test)]
mod tests;

pub use date::LocalDateTime;

use crate::session::Provider;
use tokens::Token;

/// The operator keys, matched case-insensitively. Any other `key:value` is free text.
pub const KEYS: [&str; 12] = ["machine", "host", "in", "from", "before", "after", "tag", "is", "tool", "has", "session", "provider"];

/// Whether `epoch_secs` falls inside `after` (inclusive) .. `before` (exclusive); an unset bound admits everything.
pub fn in_window(after: Option<i64>, before: Option<i64>, epoch_secs: i64) -> bool {
    after.is_none_or(|a| epoch_secs >= a) && before.is_none_or(|b| epoch_secs < b)
}

/// Whose message a hit is in (`from:`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    /// The role as transcripts and `FindHit::role` spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// A parsed global-find query. Single-value operators keep the last occurrence; an empty value clears the filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Free words and phrases joined by single spaces, unknown `key:value` tokens included verbatim.
    pub text: String,
    pub machine: Option<String>,
    /// `in:`: a case-insensitive substring of the project label.
    pub project: Option<String>,
    /// `from:user` or `from:assistant`.
    pub role: Option<Role>,
    /// `after:`, epoch seconds of a local minute; inclusive.
    pub after: Option<i64>,
    /// `before:`, epoch seconds of a local minute; exclusive.
    pub before: Option<i64>,
    /// `tag:`, repeatable: a session must carry every tag.
    pub tags: Vec<String>,
    /// `is:bookmarked`.
    pub bookmarked: bool,
    /// `is:archived`.
    pub archived: bool,
    /// `tool:`: a tool name.
    pub tool: Option<String>,
    /// `has:link`.
    pub has_link: bool,
    /// `session:`: a session id prefix or a name substring.
    pub session: Option<String>,
    /// `provider:`: only sessions this CLI wrote.
    pub provider: Option<Provider>,
    /// One readable line per malformed operator, in input order. A query with errors must not run.
    pub errors: Vec<String>,
}

impl SearchQuery {
    /// Parses `input` in a zone with one offset all year: dates are wall-clock times there, converted with
    /// `tz_offset_minutes` (local minus UTC, so UTC+05:30 is 330). A zone with daylight saving needs `parse_with`.
    pub fn parse(input: &str, tz_offset_minutes: i32) -> SearchQuery {
        SearchQuery::parse_with(input, |_| tz_offset_minutes)
    }

    /// Parses `input`, asking `offset_at` for the UTC offset (minutes, local minus UTC) in effect at each date, so
    /// `after:` in winter and `before:` in summer each convert with their own daylight-saving offset.
    pub fn parse_with(input: &str, offset_at: impl Fn(LocalDateTime) -> i32) -> SearchQuery {
        let mut q = SearchQuery::default();
        let mut free: Vec<&str> = Vec::new();
        for token in tokens::tokens(input) {
            match token {
                Token::Free(text) => free.push(text),
                Token::Keyed { raw, key, value } => {
                    if !q.apply(key, value, &offset_at) {
                        free.push(raw);
                    }
                }
            }
        }
        q.text = free.join(" ").trim().to_string();
        q
    }

    /// Whether the query narrows anything at all: an empty one must not walk every session on disk.
    pub fn is_runnable(&self) -> bool {
        !self.text.is_empty()
            || self.bookmarked
            || self.archived
            || self.has_link
            || self.machine.is_some()
            || self.project.is_some()
            || self.role.is_some()
            || self.tool.is_some()
            || self.session.is_some()
            || self.provider.is_some()
            || self.after.is_some()
            || self.before.is_some()
            || !self.tags.is_empty()
    }

    /// Whether a message at `epoch_secs` falls inside the `after:` (inclusive) .. `before:` (exclusive) window.
    pub fn admits_time(&self, epoch_secs: i64) -> bool {
        in_window(self.after, self.before, epoch_secs)
    }

    /// Applies one operator; false when `key` is not an operator, so the caller keeps the token as text.
    fn apply(&mut self, key: &str, value: &str, offset_at: &dyn Fn(LocalDateTime) -> i32) -> bool {
        let key = key.to_ascii_lowercase();
        let lower = value.to_lowercase();
        let owned = (!value.is_empty()).then(|| value.to_string());
        match key.as_str() {
            "machine" | "host" => self.machine = owned,
            "in" => self.project = owned,
            "session" => self.session = owned,
            "tool" => self.tool = owned,
            "tag" => self.tags.extend(owned),
            "provider" => match Provider::parse(if lower == "antigravity" { "agy" } else { &lower }) {
                Some(provider) => self.provider = Some(provider),
                None => self.error(&key, &Provider::ALL.map(Provider::as_str).join("|"), value),
            },
            "from" => match lower.as_str() {
                "user" => self.role = Some(Role::User),
                "assistant" => self.role = Some(Role::Assistant),
                _ => self.error(&key, "user|assistant", value),
            },
            "is" if lower == "bookmarked" => self.bookmarked = true,
            "is" if lower == "archived" => self.archived = true,
            "is" => self.error(&key, "bookmarked|archived", value),
            "has" if lower == "link" => self.has_link = true,
            "has" => self.error(&key, "link", value),
            "before" | "after" => match LocalDateTime::parse(value) {
                Some(at) if key == "after" => self.after = Some(at.to_epoch_secs(offset_at(at))),
                Some(at) => self.before = Some(at.to_epoch_secs(offset_at(at))),
                None => self.error(&key, "yyyy-mm-dd or yyyy-mm-ddThh:mm", value),
            },
            _ => return false,
        }
        true
    }

    fn error(&mut self, key: &str, expects: &str, got: &str) {
        self.errors.push(format!("{key}: expects {expects}, got \"{got}\""));
    }
}
