//! The `/` menu and the send verdict (`lib/slash.ts`, `SlashMenu.tsx`): the CLI's command list as rows, what the
//! menu offers, how a query ranks and highlights them, Tab's completion and the argument hint, and whether a text
//! goes to the CLI or is refused with the line that says why. The open menu's keys are in `menu`.

mod menu;

use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatInfo;

use super::new_button;

pub use menu::{SlashKey, slash_key};

/// Where a command comes from, by the suffix Claude puts on its description.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The folder's own (`.claude/commands`, a project skill).
    Project,
    /// The account's, synced from claude.ai.
    Synced,
}

impl Source {
    /// The row's tag.
    pub fn tag(self) -> &'static str {
        match self {
            Source::Project => "project",
            Source::Synced => "claude.ai",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub description: String,
    pub hint: Option<String>,
    pub aliases: Vec<String>,
    pub builtin: bool,
    pub source: Option<Source>,
}

/// The commands a box offers. `own`: the session's own CLI listed them in this folder, so a name it lacks is refused;
/// another folder's list stands in with only the CLI's and the account's commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandList {
    pub own: bool,
    pub rows: Vec<Row>,
}

const PROJECT_SUFFIX: &str = " (project)";
const SYNCED_SUFFIX: &str = " (claude.ai sync)";

/// The commands the client runs itself from the box (`/model` opens the menu ⌥P opens), listed where the CLI does not.
fn client_commands(provider: Provider) -> &'static [(&'static str, &'static str)] {
    match provider {
        Provider::Claude => &[("model", "Choose the model and effort (⌥P)"), ("effort", "Choose the effort (⌥P)")],
        Provider::Agy => &[("model", "Choose the model and mode (⌥P)")],
    }
}

/// `info`'s commands as rows, with the client's own added; `None` until a CLI has said what it has.
pub fn list(info: Option<&ChatInfo>, own: bool) -> Option<CommandList> {
    let info = info?;
    let mut rows: Vec<Row> = info
        .commands
        .iter()
        .map(|c| {
            let (description, source) = match (c.description.strip_suffix(PROJECT_SUFFIX), c.description.strip_suffix(SYNCED_SUFFIX)) {
                (Some(d), _) => (d, Some(Source::Project)),
                (_, Some(d)) => (d, Some(Source::Synced)),
                _ => (c.description.as_str(), None),
            };
            Row {
                name: c.name.clone(),
                description: description.to_string(),
                hint: c.argument_hint.clone().filter(|h| !h.is_empty()),
                aliases: c.aliases.clone(),
                builtin: c.builtin,
                source,
            }
        })
        .filter(|r| own || r.builtin || r.source == Some(Source::Synced))
        .collect();
    for (name, description) in client_commands(info.provider) {
        if !rows.iter().any(|r| r.name == *name || r.aliases.iter().any(|a| a == name)) {
            let row = Row {
                name: (*name).into(),
                description: (*description).into(),
                hint: None,
                aliases: Vec::new(),
                builtin: true,
                source: None,
            };
            rows.push(row);
        }
    }
    Some(CommandList { own, rows })
}

/// Claude's commands that need its terminal UI (`unavailable_headless`, and `/mcp`).
pub const TERMINAL_ONLY: [&str; 61] = [
    "access",
    "add-dir",
    "artifacts",
    "autofix-pr",
    "background",
    "branch",
    "brief",
    "btw",
    "bug",
    "cd",
    "chrome",
    "cloud-plugins",
    "copy",
    "design-login",
    "desktop",
    "diff",
    "exit",
    "export",
    "fork",
    "help",
    "hooks",
    "ide",
    "keybindings",
    "login",
    "memory",
    "mobile",
    "passes",
    "permissions",
    "plan",
    "plugin",
    "powerup",
    "privacy-settings",
    "pro-trial-expired",
    "project",
    "quit",
    "rate-limit-options",
    "release-notes",
    "remote-control",
    "remote-env",
    "resume",
    "rewind",
    "scroll-speed",
    "session",
    "setup-bedrock",
    "setup-vertex",
    "skills",
    "status",
    "statusline",
    "subtask",
    "tasks",
    "teleport",
    "terminal-setup",
    "theme",
    "tui",
    "ultraplan",
    "use-case",
    "vim",
    "web-setup",
    "wellbeing",
    "workflows",
    "mcp",
];

/// Why a text is not sent, as the line under the box says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub text: String,
    /// The line offers Send anyway: the CLI may know the command though its list does not.
    pub send_anyway: bool,
}

impl Refusal {
    fn line(text: String) -> Refusal {
        Refusal { text, send_anyway: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Send,
    Refuse(Refusal),
}

/// The refusal a command `name` (lower-case, no slash) always meets, whatever the list says.
fn refused_name(name: &str, provider: Provider) -> Option<Refusal> {
    if matches!(name, "clear" | "reset" | "new") {
        return Some(Refusal::line(format!("/clear isn't available here: use {} to start a new session.", new_button(provider))));
    }
    if provider != Provider::Claude {
        return None;
    }
    if TERMINAL_ONLY.contains(&name) {
        return Some(Refusal::line(format!("/{name} works only in the Terminal tab.")));
    }
    (name == "fast").then(|| Refusal::line("Fast mode works only in the Terminal tab.".into()))
}

/// The rows the menu offers: no internal `__` names, nothing the box refuses.
pub fn menu_rows(list: &CommandList, provider: Provider) -> Vec<&Row> {
    list.rows.iter().filter(|r| !r.name.starts_with("__") && refused_name(&r.name.to_lowercase(), provider).is_none()).collect()
}

/// The text's first word when it is a command: `/name` with no other slash.
pub fn first_word(text: &str) -> Option<&str> {
    let word = text.split(char::is_whitespace).next()?;
    let name = word.strip_prefix('/')?;
    (!name.is_empty() && !name.contains('/')).then_some(word)
}

/// The menu's query: the command word the caret (a byte offset) sits in, without its slash.
pub fn menu_query(text: &str, caret: usize) -> Option<&str> {
    let rest = text.strip_prefix('/')?;
    let end = rest.find(char::is_whitespace).map_or(text.len(), |at| at + 1);
    let word = &text[1..end];
    ((1..=end).contains(&caret) && !word.contains('/')).then_some(word)
}

/// A row as a query ranks it: lower tiers first; `alias` is the alias that matched, on the alias tiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ranked<'a> {
    pub row: &'a Row,
    pub tier: u8,
    pub alias: Option<&'a str>,
}

/// The rows matching `query`, ranked: the name or an alias whole, the name's start, an alias's start, inside the name,
/// inside an alias, inside the description; then by name. An empty query keeps every row.
pub fn rank<'a>(rows: &[&'a Row], query: &str) -> Vec<Ranked<'a>> {
    let q = query.to_lowercase();
    let mut out: Vec<Ranked<'a>> = rows.iter().filter_map(|row| tier(row, &q).map(|(tier, alias)| Ranked { row, tier, alias })).collect();
    out.sort_by(|a, b| (a.tier, &a.row.name).cmp(&(b.tier, &b.row.name)));
    out
}

fn tier<'a>(row: &'a Row, q: &str) -> Option<(u8, Option<&'a str>)> {
    if q.is_empty() {
        return Some((0, None));
    }
    let name = row.name.to_lowercase();
    let alias = |test: &dyn Fn(&str) -> bool| row.aliases.iter().map(String::as_str).find(|a| test(&a.to_lowercase()));
    if name == q {
        return Some((0, None));
    }
    if let Some(a) = alias(&|a| a == q) {
        return Some((0, Some(a)));
    }
    if name.starts_with(q) {
        return Some((1, None));
    }
    if let Some(a) = alias(&|a| a.starts_with(q)) {
        return Some((2, Some(a)));
    }
    if name.contains(q) {
        return Some((3, None));
    }
    if let Some(a) = alias(&|a| a.contains(q)) {
        return Some((4, Some(a)));
    }
    row.description.to_lowercase().contains(q).then_some((5, None))
}

/// The row Enter takes before any arrow: the first, when it matches by name or alias start and the query is not a
/// refused name typed whole (whose Enter then does what it names: the refusal).
pub fn first_highlight<'a>(ranked: &[Ranked<'a>], query: &str, provider: Provider) -> Option<&'a str> {
    let first = ranked.first().filter(|r| r.tier <= 2)?;
    refused_name(&query.to_lowercase(), provider).is_none().then_some(first.row.name.as_str())
}

/// The highlighted row: one the user moved to for this same query while it is still listed, else `first_highlight`.
pub fn active_row<'a>(ranked: &[Ranked<'a>], query: &str, moved: Option<(&str, &str)>, provider: Provider) -> Option<&'a str> {
    let kept = moved.filter(|(q, _)| *q == query).and_then(|(_, name)| ranked.iter().find(|r| r.row.name == name));
    kept.map(|r| r.row.name.as_str()).or_else(|| first_highlight(ranked, query, provider))
}

/// ↑ or ↓ from `active` through `names`, wrapping; from none ↓ is the first and ↑ the last.
pub fn step_row<'a>(names: &[&'a str], active: Option<&str>, down: bool) -> Option<&'a str> {
    let n = names.len();
    if n == 0 {
        return None;
    }
    let at = match (active.and_then(|a| names.iter().position(|x| *x == a)), down) {
        (None, true) => 0,
        (None, false) => n - 1,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    };
    Some(names[at])
}

/// `text` with its first word replaced by `/name` (Enter on a row: what follows is kept, newlines too).
pub fn with_command(text: &str, name: &str) -> String {
    let rest = text.find(char::is_whitespace).map_or("", |at| &text[at..]);
    format!("/{name}{rest}")
}

/// Tab on a row: the first word becomes `/name`, with a space after it when it was the whole text.
pub fn complete(text: &str, name: &str) -> String {
    if text.contains(char::is_whitespace) { with_command(text, name) } else { format!("/{name} ") }
}

/// The argument hint drawn after the caret: the text is exactly `/name ` with the caret at its end, and the row named
/// (not an alias) has a hint.
pub fn ghost<'a>(text: &str, caret: usize, rows: &'a [Row]) -> Option<&'a str> {
    let name = text.strip_prefix('/')?.strip_suffix(' ')?;
    if caret != text.len() || name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    rows.iter().find(|r| r.name == name)?.hint.as_deref()
}

/// Whether `text` starts with a command the list holds, by name or alias.
pub fn listed(text: &str, list: Option<&CommandList>) -> bool {
    let Some(list) = list else { return false };
    let Some(name) = first_word(text.trim_start()).map(|w| &w[1..]) else { return false };
    list.rows.iter().any(|r| r.name == name || r.aliases.iter().any(|a| a == name))
}

/// Whether `text` goes to the CLI: a shell command, a new-session command, a terminal-only one and (only against the
/// session's own list) one the CLI does not list are refused.
pub fn verdict(text: &str, list: Option<&CommandList>, provider: Provider) -> Verdict {
    let t = text.trim_start();
    if t.starts_with('!') {
        return Verdict::Refuse(Refusal::line("Shell commands run only in the terminal: use the Terminal tab.".into()));
    }
    let Some(name) = first_word(t).map(|w| &w[1..]) else { return Verdict::Send };
    if let Some(refusal) = refused_name(&name.to_lowercase(), provider) {
        return Verdict::Refuse(refusal);
    }
    match list {
        Some(l) if l.own && !listed(t, list) => Verdict::Refuse(Refusal {
            text: format!("{} doesn't list /{name} here. It may work in the Terminal tab.", provider.who()),
            send_anyway: true,
        }),
        _ => Verdict::Send,
    }
}

/// The menu with no row matching.
pub fn no_match_line(query: &str) -> String {
    format!("No command matches /{query}")
}

/// The menu before any CLI has listed its commands.
pub fn no_list_line(provider: Provider) -> String {
    format!("{} lists its commands once it has started in this folder. Send a message, then type / again.", provider.who())
}

/// Under a list another folder's CLI gave.
pub fn not_own_line(provider: Provider) -> String {
    format!("This folder's own commands show once {} has started here.", provider.who())
}

/// A row's key hint, its accessible description (the menu's keys need no tooltip over the next row).
pub fn row_hint(name: &str) -> String {
    format!("/{name}: Enter runs it, Tab completes it")
}

#[cfg(test)]
mod tests;
