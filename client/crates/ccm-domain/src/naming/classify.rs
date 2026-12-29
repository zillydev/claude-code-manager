//! What a user line's text is: a prompt the user typed, a command, or CLI machinery wrapped in markup.

use crate::session::Provider;

/// A user line, sorted by the markup its CLI wraps it in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserLine {
    /// What the user typed, trimmed: anything no rule below claims, a leading `<` included (`<div>`, `<pasted_content>`).
    Prompt(String),
    /// A slash command as `/x args`: Claude's `<command-name>` echo, or a typed `/x`.
    Command(String),
    /// A `!` shell command, without the `!`: Claude's `<bash-input>`, or a typed `! cmd`.
    Shell(String),
    Machinery(Machinery),
}

/// CLI machinery a user line can carry; none of it names a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Machinery {
    Empty,
    /// `<local-command-…>`: a slash command's stdout or caveat.
    LocalCommand,
    /// A `<command-…>` echo that names no command.
    CommandEcho,
    /// `<bash-stdout>` / `<bash-stderr>`.
    ShellOutput,
    TaskNotification,
    /// A teammate's, subagent's or other session's message.
    PeerMessage,
    SystemReminder,
    /// `[Request interrupted by user…]`.
    Interrupted,
    /// An Agy step with no `<USER_REQUEST>` inside its envelope (a settings change alone).
    AgyEnvelope,
}

const PEER_WRAPPER: &str = "Another Claude session sent a message:";
const PEER_TAGS: [&str; 3] = ["teammate-message", "agent-message", "cross-session-message"];
const AGY_ENVELOPE: [(&str, &str); 2] =
    [("<ADDITIONAL_METADATA>", "</ADDITIONAL_METADATA>"), ("<USER_SETTINGS_CHANGE>", "</USER_SETTINGS_CHANGE>")];

impl UserLine {
    /// Sorts `text` by `provider`'s markup. Agy's envelope is stripped first; Claude's tags count only when they fill
    /// the line, so a prompt that quotes one is still a prompt.
    pub fn classify(provider: Provider, text: &str) -> UserLine {
        match provider {
            Provider::Claude => classify_claude(text.trim()),
            Provider::Agy => match agy_user_text(text) {
                "" => UserLine::Machinery(Machinery::AgyEnvelope),
                t => typed_command(t).unwrap_or_else(|| UserLine::Prompt(t.to_owned())),
            },
            // Codex's `UserMessage` item and OpenCode's `user` row are the typed prompt alone, injected context left out.
            Provider::Codex | Provider::OpenCode => UserLine::Prompt(text.trim().to_owned()),
        }
    }

    /// The text this line contributes to a session's name: a prompt, `/x args` or `! cmd`.
    pub fn name(&self) -> Option<String> {
        match self {
            UserLine::Prompt(t) | UserLine::Command(t) => Some(t.clone()),
            UserLine::Shell(cmd) => Some(format!("! {cmd}")),
            UserLine::Machinery(_) => None,
        }
    }

    /// The text when the user typed it as a prompt, as a fork's label takes it; never a command.
    pub fn typed(&self) -> Option<&str> {
        match self {
            UserLine::Prompt(t) => Some(t),
            _ => None,
        }
    }
}

fn classify_claude(t: &str) -> UserLine {
    if t.is_empty() {
        return UserLine::Machinery(Machinery::Empty);
    }
    if t.starts_with("<local-command-") && machinery_only(t, |tag| tag.starts_with("local-command-") || tag == "forked-skill-launch") {
        return UserLine::Machinery(Machinery::LocalCommand);
    }
    if t.starts_with("<command-") && machinery_only(t, |tag| tag.starts_with("command-") || tag == "skill-format") {
        return command_label(t).map_or(UserLine::Machinery(Machinery::CommandEcho), UserLine::Command);
    }
    if t.starts_with("<bash-input>")
        && machinery_only(t, |tag| tag == "bash-input")
        && let Some(cmd) = extract_tag(t, "bash-input")
    {
        return UserLine::Shell(unescape(cmd.trim()));
    }
    if (t.starts_with("<bash-stdout>") || t.starts_with("<bash-stderr>"))
        && machinery_only(t, |tag| matches!(tag, "bash-stdout" | "bash-stderr"))
    {
        return UserLine::Machinery(Machinery::ShellOutput);
    }
    if t.starts_with("<task-notification>") && machinery_only(t, |tag| tag == "task-notification") {
        return UserLine::Machinery(Machinery::TaskNotification);
    }
    if is_peer_message(t) {
        return UserLine::Machinery(Machinery::PeerMessage);
    }
    if t.starts_with("<system-reminder>") {
        return UserLine::Machinery(Machinery::SystemReminder);
    }
    if t.starts_with("[Request interrupted") {
        return UserLine::Machinery(Machinery::Interrupted);
    }
    typed_command(t).unwrap_or_else(|| UserLine::Prompt(t.to_owned()))
}

/// A typed `/name args` (the name holds no further `/`, so a pasted path stays a prompt) or `! cmd`.
fn typed_command(t: &str) -> Option<UserLine> {
    if let Some(rest) = t.strip_prefix('/') {
        let name = rest.split_whitespace().next().unwrap_or("");
        let valid = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'));
        return valid.then(|| UserLine::Command(t.to_owned()));
    }
    let cmd = t.strip_prefix("! ")?.trim();
    (!cmd.is_empty()).then(|| UserLine::Shell(cmd.to_owned()))
}

/// Whether `t` is nothing but `<tag>…</tag>` blocks that `allowed` accepts: Claude's machinery fills its whole line, so a
/// prompt that opens with a quoted tag and goes on is still a prompt. Core's `display::machinery_only` is the twin.
fn machinery_only(t: &str, allowed: impl Fn(&str) -> bool) -> bool {
    let mut rest = t.trim();
    while let Some(name) = rest.strip_prefix('<').and_then(|r| r.split_once('>')).map(|(name, _)| name) {
        if !allowed(name) {
            return false;
        }
        let close = format!("</{name}>");
        // Only a local command's printed output is unescaped and may quote its own close tag, so only it need just end the text.
        let unescaped = matches!(name, "local-command-stdout" | "local-command-stderr");
        if unescaped && rest.len() >= name.len() + 2 + close.len() && rest.ends_with(&close) {
            return true;
        }
        let body = &rest[name.len() + 2..];
        let Some(end) = body.find(&close) else { return false };
        rest = body[end + close.len()..].trim_start();
    }
    rest.is_empty()
}

/// Inner text of the first `<tag>…</tag>` in `s`.
pub(crate) fn extract_tag<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let i = s.find(&open)? + open.len();
    let j = s[i..].find(&close)? + i;
    Some(&s[i..j])
}

/// A slash-command echo (`<command-name>/x</command-name> <command-args>…`) as `/x args`.
pub(crate) fn command_label(text: &str) -> Option<String> {
    let name = extract_tag(text, "command-name").map(str::trim)?;
    match extract_tag(text, "command-args").map(str::trim) {
        Some(args) if !args.is_empty() => Some(format!("{name} {args}")),
        _ => Some(name.to_owned()),
    }
}

/// Claude Code HTML-escapes a shell command, so `a&amp;b` reads as `a&b`; `&amp;` goes last since it prefixes the rest.
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&")
}

fn is_peer_message(t: &str) -> bool {
    let t = t.strip_prefix(PEER_WRAPPER).map_or(t, str::trim_start);
    let Some(rest) = t.strip_prefix('<') else { return false };
    PEER_TAGS.iter().any(|tag| rest.strip_prefix(tag).is_some_and(|r| r.starts_with([' ', '>'])) && rest.contains(&format!("</{tag}>")))
}

/// The prompt out of the envelope Agy stores around it; empty for a step that only records a settings change. Only
/// blocks around the request are stripped: the same words inside it are the user's own.
pub fn agy_user_text(content: &str) -> &str {
    let mut text = content.trim();
    loop {
        let before = text;
        for (open, close) in AGY_ENVELOPE {
            if let Some(start) = text.strip_suffix(close).and_then(|rest| rest.rfind(open)) {
                text = text[..start].trim_end();
            }
            if let Some(end) = text.strip_prefix(open).and_then(|rest| rest.find(close)) {
                text = text[open.len() + end + close.len()..].trim_start();
            }
        }
        if text == before {
            break;
        }
    }
    text.strip_prefix("<USER_REQUEST>").and_then(|t| t.strip_suffix("</USER_REQUEST>")).map_or(text, str::trim)
}
