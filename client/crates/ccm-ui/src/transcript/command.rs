//! How a slash command's row draws it: one that carries a prompt (`/swarm audit…`, a skill with its ask) as a prompt's
//! bubble under its `/name`, a bare or setting one (`/compact`, `/model opus`) on one line; and what it printed.

use std::ops::Range;

/// The CLI's own commands whose arguments set something rather than ask the model anything.
const SETTINGS: [&str; 48] = [
    "add-dir",
    "agents",
    "branch",
    "cd",
    "clear",
    "color",
    "compact",
    "config",
    "context",
    "cost",
    "doctor",
    "effort",
    "exit",
    "export",
    "fast",
    "fork",
    "help",
    "hooks",
    "ide",
    "keybindings",
    "login",
    "logout",
    "mcp",
    "memory",
    "model",
    "output-style",
    "permissions",
    "plugin",
    "privacy-settings",
    "quit",
    "release-notes",
    "reload-plugins",
    "reload-skills",
    "remote-control",
    "rename",
    "resume",
    "rewind",
    "scroll-speed",
    "session",
    "skills",
    "status",
    "tasks",
    "terminal-setup",
    "theme",
    "upgrade",
    "usage",
    "vim",
    "workflows",
];

/// A command carrying a prompt: the bytes of its `/name` and of the prompt after it, in the command's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompted {
    pub name: Range<usize>,
    pub prompt: Range<usize>,
}

/// `command` (`/name args`) split into its name and prompt when it carries one: arguments to a command that is not one
/// of the CLI's settings. `None` draws it on one line.
pub fn prompted(command: &str) -> Option<Prompted> {
    let end = command.find(char::is_whitespace)?;
    let start = end + command[end..].find(|c: char| !c.is_whitespace())?;
    let name = command[..end].strip_prefix('/')?;
    (!name.is_empty() && !SETTINGS.contains(&name)).then_some(Prompted { name: 0..end, prompt: start..command.trim_end().len() })
}

/// What a slash command printed, as its row draws it: nothing for an empty output or `/compact`'s `Compacted`.
pub fn output<'a>(command: &str, output: Option<&'a str>) -> Option<&'a str> {
    let compact = command.split_whitespace().next() == Some("/compact");
    output.map(str::trim).filter(|o| !o.is_empty() && !(compact && *o == "Compacted"))
}
