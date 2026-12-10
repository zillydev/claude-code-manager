//! What a session is called: its rename, else its CLI's generated title, else its latest prompt, else the CLI's
//! `last-prompt` record, else `(untitled)`; every title is one line of at most `TITLE_MAX_CHARS`.

mod classify;
mod slice;
#[cfg(test)]
mod tests;

pub use classify::{Machinery, UserLine, agy_user_text};
pub use slice::{SLICE_MAX, SLICE_MIN, title_slice};

use crate::session::Provider;

/// The longest title or latest prompt a list row shows, ellipsis included.
pub const TITLE_MAX_CHARS: usize = 60;
/// The title of a session with nothing to go by.
pub const UNTITLED: &str = "(untitled)";

/// One session-file line, as naming reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameLine<'a> {
    /// A `/rename` (Claude `custom-title`).
    Rename(&'a str),
    /// The CLI's generated title (Claude `ai-title`, Agy's annotation title).
    AiTitle(&'a str),
    /// A main-chain user line's text (or a queued prompt's); sidechain, meta and compaction lines are never passed.
    User(Provider, &'a str),
    /// Claude's lazily flushed `last-prompt` record: only a fallback, since it can lag the real prompt.
    LastPromptRecord(&'a str),
}

/// A session's naming, folded line by line in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Naming {
    rename: Option<String>,
    ai_title: Option<String>,
    prompt: Option<String>,
    record: Option<String>,
}

/// The title and latest prompt a list row shows, both one line and trimmed to `TITLE_MAX_CHARS`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub title: String,
    pub latest_prompt: Option<String>,
}

impl Naming {
    /// A whole session's naming.
    pub fn of<'a>(lines: impl IntoIterator<Item = NameLine<'a>>) -> Naming {
        let mut naming = Naming::default();
        lines.into_iter().for_each(|line| naming.push(line));
        naming
    }

    /// Takes in one more line. A blank rename or title never clears an earlier one, and a line that is not a prompt
    /// never clears the latest prompt.
    pub fn push(&mut self, line: NameLine<'_>) {
        let named = |t: &str| Some(t.to_owned()).filter(|t| !t.trim().is_empty());
        match line {
            NameLine::Rename(t) => self.rename = named(t).or(self.rename.take()),
            NameLine::AiTitle(t) => self.ai_title = named(t).or(self.ai_title.take()),
            NameLine::User(provider, text) => self.prompt = UserLine::classify(provider, text).name().or(self.prompt.take()),
            NameLine::LastPromptRecord(text) => self.record = UserLine::classify(Provider::Claude, text).name().or(self.record.take()),
        }
    }

    /// The latest prompt, falling back to the `last-prompt` record; untrimmed.
    pub fn prompt(&self) -> Option<&str> {
        self.prompt.as_deref().or(self.record.as_deref())
    }

    /// The title by precedence and the latest prompt, each one line and trimmed to `TITLE_MAX_CHARS`. Only a rename or
    /// title loses command markup: a prompt was already sorted, so markup it quotes is the user's text.
    pub fn heading(&self) -> Heading {
        let latest_prompt = self.prompt().map(truncate_title);
        let named = self.rename.as_deref().or(self.ai_title.as_deref()).map(|t| truncate_title(&strip_command_markup(t)));
        Heading { title: named.or_else(|| latest_prompt.clone()).unwrap_or_else(|| UNTITLED.to_owned()), latest_prompt }
    }
}

/// What to call a fork under its parent, from the lines it wrote after its boundary: its latest rename, else the first
/// prompt typed there (never a command).
pub fn fork_label<'a>(lines: impl IntoIterator<Item = NameLine<'a>>) -> Option<String> {
    let mut rename = None;
    let mut typed = None;
    for line in lines {
        match line {
            NameLine::Rename(t) if !t.trim().is_empty() => rename = Some(t),
            NameLine::User(provider, text) if typed.is_none() => typed = UserLine::classify(provider, text).typed().map(str::to_owned),
            _ => {}
        }
    }
    rename.map(str::to_owned).or(typed).map(|t| truncate_title(&t))
}

/// A slash-command echo anywhere in a title (a rename can carry one) as `/x args`; other text unchanged.
pub fn strip_command_markup(s: &str) -> String {
    if !s.contains("<command-") && !s.contains("<local-command-") {
        return s.to_owned();
    }
    classify::command_label(s).unwrap_or_else(|| s.to_owned())
}

/// Every run of whitespace, line breaks included, as one space, ends trimmed.
pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `s` on one line, cut to `TITLE_MAX_CHARS` characters with a trailing `…` when longer.
pub fn truncate_title(s: &str) -> String {
    let line = one_line(s);
    if line.chars().count() <= TITLE_MAX_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(TITLE_MAX_CHARS - 1).collect();
    cut.push('…');
    cut
}
