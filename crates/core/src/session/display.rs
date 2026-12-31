//! Cleaning of injected "noise" user messages for display: slash-command echoes
//! and background task-notifications. Extract the signal, drop the boilerplate.

/// Inner text of the first `<tag>…</tag>` in `s`, if present.
pub(crate) fn extract_tag<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let i = s.find(&open)? + open.len();
    let j = s[i..].find(&close)? + i;
    Some(&s[i..j])
}

/// Whether `text`, trimmed, is nothing but `<tag>…</tag>` blocks that `allowed` accepts. Claude Code's machinery
/// fills its whole line, so a prompt that opens with a quoted tag and goes on is still a prompt.
pub(crate) fn machinery_only(text: &str, allowed: impl Fn(&str) -> bool) -> bool {
    let mut rest = text.trim();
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

/// A slash command's echo: `<command-name>`, `<command-message>` and `<command-args>`, a skill's `<skill-format>` beside them.
pub(crate) fn is_command_echo(text: &str) -> bool {
    text.trim_start().starts_with("<command-")
        && machinery_only(text, |tag| tag.starts_with("command-") || tag == "skill-format")
}

/// A local command's `<local-command-stdout>`, `-stderr` or `-caveat`, a forked skill's `<forked-skill-launch>` beside it.
pub(crate) fn is_local_command(text: &str) -> bool {
    text.trim_start().starts_with("<local-command-")
        && machinery_only(text, |tag| tag.starts_with("local-command-") || tag == "forked-skill-launch")
}

/// A slash-command echo (`<command-name>/x</command-name> <command-args>…`) as
/// `/x args`. `None` if `text` is not a command echo.
pub fn command_label(text: &str) -> Option<String> {
    if !is_command_echo(text) {
        return None;
    }
    let name = extract_tag(text, "command-name").map(str::trim)?;
    let args = extract_tag(text, "command-args").map(str::trim);
    Some(match args {
        Some(a) if !a.is_empty() => format!("{} {}", name, a),
        _ => name.to_string(),
    })
}

/// What the text of a user line is, as the transcript draws it.
pub enum UserText {
    /// CLI machinery the transcript never shows: `<local-command-…>`, a nameless command echo.
    Hidden,
    /// A slash command, as `/x args`.
    Command(String),
    Bash(BashBlock),
    Task(TaskNote),
    Peer(PeerNote),
    /// Anything else is what the user typed, `<` and all.
    Prompt,
}

/// Sorts a user line's text by the markup Claude Code wraps it in.
pub fn classify_user_text(text: &str) -> UserText {
    if super::event::user_text_hidden_from_transcript(text) {
        return UserText::Hidden;
    }
    if let Some(command) = command_label(text) {
        return UserText::Command(command);
    }
    if let Some(block) = bash_block(text) {
        return UserText::Bash(block);
    }
    if let Some(note) = parse_task_notification(text) {
        return UserText::Task(note);
    }
    parse_peer_message(text).map_or(UserText::Prompt, UserText::Peer)
}

/// A `!` bash-mode turn: either the command the user ran, or its output.
/// Claude Code writes these as ordinary user messages wrapping the text in
/// `<bash-input>` / `<bash-stdout>` + `<bash-stderr>` tags.
#[derive(Debug, Clone, PartialEq)]
pub enum BashBlock {
    Input(String),
    Output { stdout: String, stderr: String },
}

/// Claude Code HTML-escapes the text inside these blocks, so a URL full of
/// query parameters arrives as `a&amp;b`. Undo the entities it uses, or every
/// such line reads as markup.
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        // Last: an escaped ampersand can be part of any of the above.
        .replace("&amp;", "&")
}

/// Parse a `!` bash-mode message. `None` if `text` isn't one.
pub fn bash_block(text: &str) -> Option<BashBlock> {
    let text = text.trim_start();
    if text.starts_with("<bash-input>") {
        return machinery_only(text, |tag| tag == "bash-input")
            .then(|| extract_tag(text, "bash-input"))
            .flatten()
            .map(|cmd| BashBlock::Input(unescape(cmd.trim())));
    }
    let output = |tag: &str| matches!(tag, "bash-stdout" | "bash-stderr");
    if !(text.starts_with("<bash-stdout>") || text.starts_with("<bash-stderr>")) || !machinery_only(text, output) {
        return None;
    }
    let stdout = extract_tag(text, "bash-stdout");
    let stderr = extract_tag(text, "bash-stderr");
    Some(BashBlock::Output {
        stdout: unescape(stdout.unwrap_or("").trim_end()),
        stderr: unescape(stderr.unwrap_or("").trim_end()),
    })
}

/// Terminal output as the transcript shows it, unstyled: escapes dropped, a `\r`-redrawn line
/// reduced to its last redraw. Mirrors the frontend's `ansiText` so search matches what is drawn.
pub fn strip_ansi(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains(['\x1b', '\r']) {
        return std::borrow::Cow::Borrowed(s);
    }
    let b = s.as_bytes();
    let n = b.len();
    let mut out = String::with_capacity(n);
    let mut line_start = 0;
    let mut pending_cr = false;
    let mut i = 0;
    while i < n {
        match b[i] {
            0x1b => i = escape_end(b, i),
            b'\r' => {
                pending_cr = true;
                i += 1;
            }
            b'\n' => {
                pending_cr = false;
                out.push('\n');
                line_start = out.len();
                i += 1;
            }
            _ => {
                if pending_cr {
                    out.truncate(line_start);
                    pending_cr = false;
                }
                // Copy up to the next control byte we act on; all are ASCII, so this stays on char boundaries.
                let j = b[i..]
                    .iter()
                    .position(|&c| matches!(c, 0x1b | b'\r' | b'\n'))
                    .map_or(n, |k| i + k);
                out.push_str(&s[i..j]);
                i = j;
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Index just past the escape sequence starting at `b[i]` (an ESC).
fn escape_end(b: &[u8], i: usize) -> usize {
    let n = b.len();
    match b.get(i + 1) {
        None => n,
        Some(b'[') => {
            let mut j = i + 2;
            while j < n && (0x20..=0x3f).contains(&b[j]) {
                j += 1;
            }
            match b.get(j) {
                None => n,
                Some(c) if (0x40..=0x7e).contains(c) => j + 1,
                Some(_) => j,
            }
        }
        Some(b']') => string_end(b, i + 2, true),
        // DCS, SOS, PM and APC end only at ST, so a BEL or a lone ESC inside stays payload.
        Some(b'P' | b'X' | b'^' | b'_') => string_end(b, i + 2, false),
        Some(c) if (0x20..=0x2f).contains(c) => {
            let mut j = i + 1;
            while j < n && (0x20..=0x2f).contains(&b[j]) {
                j += 1;
            }
            match b.get(j) {
                Some(c) if c.is_ascii() => j + 1,
                _ => j,
            }
        }
        Some(c) if (0x30..=0x7e).contains(c) => i + 2,
        Some(_) => i + 1,
    }
}

/// Index just past the string from `b[j]` to its ST (`ESC \`), or to a BEL when `bel`; an unterminated one runs to the end.
fn string_end(b: &[u8], mut j: usize, bel: bool) -> usize {
    while j < b.len() {
        if bel && b[j] == 0x07 {
            return j + 1;
        }
        if b[j] == 0x1b && b.get(j + 1) == Some(&b'\\') {
            return j + 2;
        }
        j += 1;
    }
    b.len()
}

const SKILL_PROMPT_PREFIX: &str = "Base directory for this skill:";

/// If `text` is an injected skill prompt (an `isMeta` user message whose first
/// line is `Base directory for this skill: <path>`), return the skill's folder
/// name (the last path component of that line). `None` otherwise.
pub fn skill_prompt_name(text: &str) -> Option<String> {
    let first = text.lines().next()?;
    let path = first.strip_prefix(SKILL_PROMPT_PREFIX)?.trim();
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
    Some(if name.is_empty() { "skill".to_string() } else { name.to_string() })
}

/// Parsed background task-notification (signal only).
pub struct TaskNote {
    pub status: String,
    pub summary: String,
    pub result: String,
}

/// Parse a `<task-notification>…</task-notification>` message. `None` if not one.
pub fn parse_task_notification(text: &str) -> Option<TaskNote> {
    if !text.trim_start().starts_with("<task-notification>") || !machinery_only(text, |tag| tag == "task-notification") {
        return None;
    }
    // Claude Code escapes the fields as XML, so a `&&` in a command arrives as `&amp;&amp;`.
    let tag = |t: &str| unescape(extract_tag(text, t).unwrap_or("").trim());
    Some(TaskNote { status: tag("status"), summary: tag("summary"), result: tag("result") })
}

/// Who sent a peer message: an agent-team teammate, a subagent of this session, or another local session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PeerKind {
    Teammate,
    Subagent,
    Session,
}

impl PeerKind {
    pub fn label(self) -> &'static str {
        match self {
            PeerKind::Teammate => "teammate",
            PeerKind::Subagent => "subagent",
            PeerKind::Session => "session",
        }
    }
}

/// A message another Claude session sent this one, without its wrapper and trust preamble.
#[derive(Debug, Clone, PartialEq)]
pub struct PeerNote {
    pub kind: PeerKind,
    /// The teammate's name, the subagent's agent id, or the other session's name.
    pub from: String,
    /// A teammate's team colour (`blue`, `green`, …).
    pub color: Option<String>,
    /// What a structured notice is (`idle`, `shutdown request`); `None` for a plain message.
    pub tag: Option<String>,
    pub body: String,
}

const PEER_WRAPPER: &str = "Another Claude session sent a message:";

/// Parse a peer message: a delivered line (wrapper, one `<teammate-message>`, `<agent-message>` or
/// `<cross-session-message>` block, preamble) or a bare block (a queued one, or a lead's message in a
/// teammate's own transcript). `None` if `text` is not one.
pub fn parse_peer_message(text: &str) -> Option<PeerNote> {
    let t = text.trim_start();
    let t = t.strip_prefix(PEER_WRAPPER).map_or(t, str::trim_start);
    let (tag, kind) = [
        ("teammate-message", PeerKind::Teammate),
        ("agent-message", PeerKind::Subagent),
        ("cross-session-message", PeerKind::Session),
    ]
    .into_iter()
    .find(|(tag, _)| t.strip_prefix('<').and_then(|r| r.strip_prefix(tag)).is_some_and(|r| r.starts_with([' ', '>'])))?;
    let open_end = t.find('>')?;
    let attrs = &t[1 + tag.len()..open_end];
    let close = format!("</{tag}>");
    let inner = &t[open_end + 1..open_end + 1 + t[open_end + 1..].find(&close)?];
    let attr = |name: &str| {
        let key = format!("{name}=\"");
        let i = attrs.match_indices(&key).find(|(i, _)| *i == 0 || attrs.as_bytes()[i - 1] == b' ')?.0 + key.len();
        Some(unescape(&attrs[i..i + attrs[i..].find('"')?])).filter(|v| !v.is_empty())
    };
    let from = match kind {
        PeerKind::Teammate => attr("teammate_id"),
        PeerKind::Subagent => attr("from"),
        PeerKind::Session => attr("from-name").or_else(|| attr("from")),
    }
    .unwrap_or_else(|| kind.label().to_string());
    let (tag, body) = structured_notice(inner.trim()).unwrap_or_else(|| (None, inner.trim().to_string()));
    Some(PeerNote { kind, from, color: attr("color"), tag, body })
}

/// A JSON notice (`{"type":"idle_notification","result":…}`) as its tag and its text.
fn structured_notice(body: &str) -> Option<(Option<String>, String)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let kind = v.get("type")?.as_str()?;
    let tag = match kind {
        "idle_notification" => "idle".to_string(),
        k => k.replace('_', " "),
    };
    let text = ["result", "message", "content", "reason"].iter().find_map(|k| v.get(*k)?.as_str()).unwrap_or("");
    Some((Some(tag), text.trim().to_string()))
}

/// Compact one-line form for previews: command echo → `/cmd args`;
/// task-notification → `task · <status> · <summary>`; else `None` (keep original).
pub fn one_line(text: &str) -> Option<String> {
    if let Some(cmd) = command_label(text) {
        return Some(cmd);
    }
    if let Some(name) = skill_prompt_name(text) {
        return Some(format!("skill: {}", name));
    }
    parse_task_notification(text).map(|tn| format!("task · {} · {}", tn.status, tn.summary))
}

/// One line naming what a tool call did, for collapsed tool headers and search previews.
pub fn tool_input_summary(name: &str, input: &serde_json::Value) -> String {
    // The first entry of a list-shaped input is what a reader would recognise the call by.
    let first_of = |list: &str, field: &str| {
        input.get(list)?.as_array()?.first()?.get(field)?.as_str().map(str::to_string)
    };
    let listed = match name {
        "AskUserQuestion" | "ask_question" | "question" | "request_user_input" => first_of("questions", "question"),
        "request_user_input_async" => first_of("questions", "title"),
        "TodoWrite" | "todowrite" => first_of("todos", "content"),
        "update_steps" => first_of("steps", "title"),
        "invoke_subagent" => first_of("Subagents", "Role").or_else(|| first_of("Subagents", "Prompt")),
        _ => None,
    };
    if let Some(s) = listed {
        return truncate(&s, 120);
    }
    if matches!(name, "Workflow" | "run_workflow") {
        if let Some(s) = workflow_label(input) {
            return truncate(&s, 120);
        }
    }
    if let Some(s) = named_label(name, input) {
        return truncate(&s, 120);
    }
    let keys: &[&str] = match name {
        "Bash" => &["command", "description"],
        "Read" | "Write" | "Edit" | "MultiEdit" => &["file_path"],
        "NotebookEdit" => &["notebook_path"],
        "Grep" | "Glob" | "grep" | "glob" => &["pattern"],
        "WebFetch" | "webfetch" => &["url"],
        "skill" => &["id"],
        "execute" => &["code"],
        "WebSearch" => &["query"],
        "Agent" | "Task" => &["description", "prompt"],
        "image_generation" => &["prompt", "path"],
        "SendMessage" => &["summary", "message", "content"],
        "run_command" => &["CommandLine", "toolSummary"],
        "edit_file" | "write_file" | "read_file" => &["Path"],
        "view_file" => &["AbsolutePath", "Path"],
        "replace_file_content" | "multi_replace_file_content" | "write_to_file" => &["TargetFile"],
        "list_dir" => &["DirectoryPath"],
        "grep_search" => &["Query", "Pattern"],
        "search_web" => &["query", "Query"],
        "read_url_content" => &["Url"],
        "invoke_subagent" => &["Description", "Role", "Prompt"],
        "define_subagent" => &["name", "description"],
        "send_message" | "post_message" => &["Summary", "Message", "Content"],
        _ => &[
            "query", "file_path", "path", "command", "description", "prompt", "Query", "Path", "TargetFile",
            "AbsolutePath", "DirectoryPath", "CommandLine", "Description", "Prompt",
        ],
    };
    for k in keys {
        if let Some(v) = input.get(*k) {
            if let Some(s) = v.as_str() {
                // A path's end names the file; its start is the part a reader can spare.
                let is_path = matches!(
                    *k,
                    "file_path" | "notebook_path" | "path" | "Path" | "TargetFile" | "AbsolutePath" | "DirectoryPath"
                );
                return if is_path { truncate_front(s, 120) } else { truncate(s, 120) };
            }
        }
    }
    truncate(&input.to_string(), 120)
}

fn web_label(input: &serde_json::Value) -> String {
    let action = &input["action"];
    fn nonblank(v: &serde_json::Value) -> Option<&str> {
        v.as_str().map(str::trim).filter(|s| !s.is_empty())
    }
    let field = |key: &str| nonblank(&action[key]).or_else(|| nonblank(&input[key]));
    let kind = nonblank(&action["type"]).or_else(|| nonblank(action));
    let url = field("url");
    if let Some(pattern) = field("pattern") {
        let page = url.map(|u| format!(" in {u}")).unwrap_or_default();
        return format!("Find “{pattern}”{page}");
    }
    let queries = [&action["queries"], &input["queries"]].into_iter()
        .filter_map(serde_json::Value::as_array)
        .flat_map(|q| q.iter().filter_map(nonblank))
        .collect::<Vec<_>>();
    if !queries.is_empty() {
        return format!("Search · {}", queries.join(" · "));
    }
    let query = field("query");
    match (kind, url.or(query)) {
        (Some("openPage" | "open_page"), Some(page)) => format!("Open · {page}"),
        (Some("findInPage" | "find_in_page"), Some(target)) => format!("Find · {target}"),
        (Some("search"), Some(q)) => format!("Search · {q}"),
        (_, Some(target)) => target.to_owned(),
        (Some("openPage" | "open_page"), None) => "Open page".to_owned(),
        (Some("findInPage" | "find_in_page"), None) => "Find in page".to_owned(),
        (Some("search"), None) => "Search".to_owned(),
        (None | Some("other"), None) => "Web request".to_owned(),
        (Some(other), None) => other.to_owned(),
    }
}

/// A call that acts on a named thing, by that name: the skill it runs, or the task it changes, reads or stops.
fn named_label(name: &str, input: &serde_json::Value) -> Option<String> {
    let text = |v: &serde_json::Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let field = |k: &str| input.get(k).map(text).filter(|s| !s.is_empty());
    match name {
        "web__run" => Some(web_label(input)),
        "Skill" => {
            let skill = field("skill").or_else(|| field("command"))?;
            Some(match field("args") {
                Some(args) => format!("{skill} · {args}"),
                None => skill,
            })
        }
        "TaskUpdate" => {
            let id = field("taskId")?;
            let changes: Vec<String> = input
                .as_object()?
                .iter()
                .filter(|(k, _)| *k != "taskId")
                .map(|(k, v)| match v.as_array() {
                    Some(items) => format!("{k} {}", items.iter().map(text).collect::<Vec<_>>().join(", ")),
                    None => format!("{k} {}", text(v)),
                })
                .collect();
            Some(format!("#{id} {}", changes.join(" · ")).trim_end().to_string())
        }
        "TaskCreate" => field("subject"),
        "TaskList" => Some("all tasks".to_string()),
        "TaskStop" | "TaskGet" | "TaskOutput" => field("task_id").or_else(|| field("taskId")),
        "manage_task" => {
            let action = field("Action")?;
            Some(match field("TaskId") {
                Some(id) => format!("{action} · {id}"),
                None => action,
            })
        }
        "schedule" => {
            let when = match (field("CronExpression"), field("DurationSeconds")) {
                (Some(cron), _) => Some(format!("cron {cron}")),
                (None, Some(secs)) => Some(format!("in {secs}s")),
                (None, None) => None,
            };
            match (when, field("Prompt")) {
                (Some(w), Some(p)) => Some(format!("{w} · {p}")),
                (w, p) => w.or(p),
            }
        }
        "swarm" => field("Description").or_else(|| field("Prompt")),
        "find_by_name" => {
            let pattern = field("Pattern")?;
            Some(match field("SearchDirectory") {
                Some(dir) => format!("{pattern} in {dir}"),
                None => pattern,
            })
        }
        "read_resource" => match (field("ServerName"), field("Uri")) {
            (Some(server), Some(uri)) => Some(format!("{server} · {uri}")),
            (server, uri) => uri.or(server),
        },
        "list_resources" => field("ServerName"),
        "patch" => {
            let patch = input.get("patchText")?.as_str()?;
            let files: Vec<&str> = patch.lines().filter_map(|l| Some(l.strip_prefix("*** ")?.split_once(" File: ")?.1)).collect();
            (!files.is_empty()).then(|| files.join(", "))
        }
        _ => None,
    }
}

/// A Workflow call by what it runs: an inline script's `meta` name and description, else its script file or saved name.
/// Antigravity's `run_workflow` describes itself, else is named by its script file or its script's first line.
fn workflow_label(input: &serde_json::Value) -> Option<String> {
    let field = |k: &str| input.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    if let Some(description) = field("Description") {
        return Some(description.to_string());
    }
    if let Some(path) = field("ScriptPath") {
        let file = path.rsplit('/').next().unwrap_or(path);
        return Some(file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_string());
    }
    if let Some(script) = field("Script") {
        return script.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
    }
    if let Some(script) = field("script") {
        let meta = &script[script.find("meta")?..];
        let meta = &meta[..meta.floor_char_boundary(4000)];
        return match (meta_string(meta, "name"), meta_string(meta, "description")) {
            (Some(n), Some(d)) => Some(format!("{n} · {d}")),
            (n, d) => n.or(d),
        };
    }
    if let Some(path) = field("scriptPath") {
        let file = path.rsplit('/').next().unwrap_or(path);
        return Some(file.strip_suffix(".js").unwrap_or(file).to_string());
    }
    field("name").map(str::to_string)
}

/// The first `key: '…'` string literal in a `meta` object (any of the three JS quotes; escapes kept as written).
fn meta_string(meta: &str, key: &str) -> Option<String> {
    let at = meta.find(&format!("{key}:"))? + key.len() + 1;
    let rest = meta[at..].trim_start();
    let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let body = &rest[1..];
    let mut escaped = false;
    for (i, c) in body.char_indices() {
        match c {
            '\\' if !escaped => escaped = true,
            c if c == quote && !escaped => return Some(body[..i].to_string()),
            _ => escaped = false,
        }
    }
    None
}

fn truncate_front(s: &str, max: usize) -> String {
    let one_line: String = s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let n = one_line.chars().count();
    if n <= max {
        one_line
    } else {
        let tail: String = one_line.chars().skip(n - (max - 1)).collect();
        format!("…{tail}")
    }
}

fn truncate(s: &str, max: usize) -> String {
    let one_line: String = s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    if one_line.chars().count() <= max {
        one_line
    } else {
        let head: String = one_line.chars().take(max - 1).collect();
        format!("{}…", head)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn web_summaries_use_action_fields_even_with_a_blank_query() {
        use serde_json::{json, Value};
        let cases: Vec<Value> = serde_json::from_str(include_str!("../../testdata/codex/web.json")).unwrap();
        for case in cases {
            assert_eq!(tool_input_summary("web__run", &case["item"]), case["summary"]);
        }
        for (input, want) in [
            (json!({"action":{"type":"open_page","url":"https://example.org"}}), "Open · https://example.org"),
            (json!({"action":{"type":"find_in_page","pattern":"word","url":null}}), "Find “word”"),
            (json!({"action":{"type":"search","queries":[" ","rust"]},"query":"rust ..."}), "Search · rust"),
            (json!({"action":null,"query":"books"}), "books"),
            (json!({"action":{"type":"other"},"query":"","url":"example.org"}), "example.org"),
            (json!({"action":null,"query":""}), "Web request"),
        ] {
            assert_eq!(tool_input_summary("web__run", &input), want, "{input}");
        }
    }

    /// `testdata/tool-summaries.json` is the contract the frontend's `toolSummary` is held to as well: regenerate its
    /// summaries with `UPDATE_SUMMARIES=1` after a change here.
    #[test]
    fn tool_input_summary_gives_each_summary_in_the_shared_table() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/session/testdata/tool-summaries.json");
        let mut cases: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let update = std::env::var_os("UPDATE_SUMMARIES").is_some();
        for c in &mut cases {
            let got = super::tool_input_summary(c["name"].as_str().unwrap(), &c["input"]);
            if update {
                c["summary"] = got.into();
            } else {
                assert_eq!(got, c["summary"].as_str().unwrap(), "{} {}", c["name"], c["input"]);
            }
        }
        if update {
            std::fs::write(&path, serde_json::to_string_pretty(&cases).unwrap() + "\n").unwrap();
        }
    }

    #[test]
    fn bash_block_reads_input_and_output() {
        assert_eq!(
            bash_block("<bash-input> ls -la</bash-input>"),
            Some(BashBlock::Input("ls -la".into()))
        );
        assert_eq!(
            bash_block("<bash-stdout>one\ntwo\n</bash-stdout><bash-stderr>bad</bash-stderr>"),
            Some(BashBlock::Output { stdout: "one\ntwo".into(), stderr: "bad".into() })
        );
    }

    #[test]
    fn bash_block_undoes_the_html_escaping() {
        // A URL's query string is the common case: `&` arrives as `&amp;`.
        assert_eq!(
            bash_block("<bash-stdout>x?a=1&amp;b=2 &lt;tag&gt; &quot;q&quot;</bash-stdout>"),
            Some(BashBlock::Output {
                stdout: "x?a=1&b=2 <tag> \"q\"".into(),
                stderr: String::new(),
            })
        );
    }

    #[test]
    fn strip_ansi_keeps_what_the_transcript_shows() {
        // Same vectors as the frontend's ansi.test.ts, so search agrees with the renderer.
        let vitest = "\x1b[2m Test Files \x1b[22m \x1b[1m\x1b[32m9 passed\x1b[39m\x1b[22m\x1b[90m (9)\x1b[39m";
        assert_eq!(strip_ansi(vitest), " Test Files  9 passed (9)");
        assert!(matches!(strip_ansi("plain\ntext"), std::borrow::Cow::Borrowed(_)));
        assert_eq!(strip_ansi("a\x1b[2Kb\x1b[1Ac\x1b[Gd\x1b(Be\x1b7f\x1b8g\x1b[?25lh"), "abcdefgh");
        assert_eq!(strip_ansi("see \x1b]8;;https://x\x07label\x1b]8;;\x07 here"), "see label here");
        assert_eq!(strip_ansi("st \x1b]8;;https://x\x1b\\label\x1b]8;;\x1b\\"), "st label");
        assert_eq!(strip_ansi("a\x1bP$qm\x1b\\b\x1bXs\x1b\\c\x1b^p\x1b\\d\x1b_a\x1b\\e"), "abcde");
        assert_eq!(strip_ansi("x\x1bPtmux;\x1b\x1b]0;t\x07\x1b\\y"), "xy", "a lone ESC or BEL stays inside a DCS");
        assert_eq!(strip_ansi("cut\x1b_unterminated"), "cut");
        assert_eq!(strip_ansi("tail\x1b"), "tail");
        assert_eq!(strip_ansi("cut\x1b[3"), "cut");
        assert_eq!(strip_ansi("a\r\nb"), "a\nb");
        assert_eq!(strip_ansi("10%\r50%\r100%\ndone"), "100%\ndone");
        assert_eq!(strip_ansi("abc\r"), "abc");
        assert_eq!(strip_ansi("abc\r\r\ndef"), "abc\ndef");
        assert_eq!(strip_ansi("12345\rab"), "ab");
        assert_eq!(strip_ansi("x\n\x1b[32m10%\r\x1b[1m100%\x1b[0m"), "x\n100%");
        assert_eq!(strip_ansi("\x1b(é ok"), "é ok");
    }

    #[test]
    fn bash_block_ignores_other_text() {
        assert_eq!(bash_block("just a message"), None);
        assert_eq!(bash_block("<command-name>/x</command-name>"), None);
    }

    #[test]
    fn a_prompt_quoting_bash_tags_mid_text_stays_a_prompt() {
        for text in [
            "Explain <bash-stderr>permission denied</bash-stderr>",
            "why does it print <bash-stdout>ok</bash-stdout> twice?",
            "run <bash-input>ls</bash-input> for me",
            "see:\n<bash-stdout>a</bash-stdout><bash-stderr>b</bash-stderr>",
        ] {
            assert_eq!(bash_block(text), None, "for {text:?}");
            assert!(matches!(classify_user_text(text), UserText::Prompt), "for {text:?}");
        }
    }

    #[test]
    fn a_shell_mode_line_opening_with_a_bash_tag_is_a_bash_block() {
        let output = |stdout: &str, stderr: &str| Some(BashBlock::Output { stdout: stdout.into(), stderr: stderr.into() });
        assert_eq!(bash_block("\n  <bash-input>git status</bash-input>"), Some(BashBlock::Input("git status".into())));
        assert_eq!(bash_block("<bash-stdout>ok</bash-stdout><bash-stderr></bash-stderr>"), output("ok", ""));
        assert_eq!(bash_block(" \t<bash-stdout></bash-stdout><bash-stderr>denied</bash-stderr>"), output("", "denied"));
        assert_eq!(bash_block("<bash-stderr>only err</bash-stderr>"), output("", "only err"));
        assert!(matches!(classify_user_text("  <bash-stdout>x</bash-stdout>"), UserText::Bash(_)));
    }

    #[test]
    fn prose_after_a_leading_machinery_tag_keeps_the_line_a_prompt() {
        for text in [
            "<bash-stderr>err</bash-stderr> why did this happen?",
            "<bash-input>ls</bash-input> what does this do?",
            "<bash-stdout>ok</bash-stdout><bash-stderr></bash-stderr>\nwhy is stderr empty?",
            "<command-name>/clear</command-name> explain this",
            "<command-message>x</command-message> what is this echo?",
            "<command-name>/x</command-name> explain <command-args>y</command-args>",
            "<task-notification><status>failed</status></task-notification> why did this fail?",
            "<local-command-stdout>Set model</local-command-stdout> which model is that?",
            "<local-command-caveat>Caveat</local-command-caveat>\n\nwhat is this caveat?",
            "<bash-stdout>ok</bash-stdout><command-name>/x</command-name>",
            "<command-name>/clear</command-name> versus <command-name>/compact</command-name>",
            "<bash-stdout>a</bash-stdout> differs from <bash-stdout>b</bash-stdout>",
            "<task-notification><status>failed</status></task-notification> vs <task-notification><status>killed</status></task-notification>",
        ] {
            assert!(matches!(classify_user_text(text), UserText::Prompt), "for {text:?}");
            assert!(!crate::session::event::user_text_hidden_from_transcript(text), "for {text:?}");
            assert_eq!(bash_block(text), None, "for {text:?}");
            assert_eq!(command_label(text), None, "for {text:?}");
            assert!(parse_task_notification(text).is_none(), "for {text:?}");
        }
    }

    #[test]
    fn claude_codes_own_multi_tag_lines_stay_machinery() {
        let output = |stdout: &str, stderr: &str| Some(BashBlock::Output { stdout: stdout.into(), stderr: stderr.into() });
        assert_eq!(bash_block("<bash-stdout>a</bash-stdout>\n<bash-stderr>b</bash-stderr>\n"), output("a", "b"));
        assert_eq!(bash_block("<bash-stderr>b</bash-stderr><bash-stdout>a</bash-stdout>"), output("a", "b"));
        let skill = "<command-message>review</command-message>\n<command-name>/review</command-name>\n<skill-format>true</skill-format>";
        assert_eq!(command_label(skill).as_deref(), Some("/review"));
        let bundle = "<command-message>m</command-message>\n<command-name>/model</command-name>\n<command-args>sonnet</command-args>";
        assert_eq!(command_label(bundle).as_deref(), Some("/model sonnet"));
        let hidden = crate::session::event::user_text_hidden_from_transcript;
        assert!(hidden("<command-message>x</command-message>\n<command-args></command-args>"));
        assert!(hidden("<local-command-stdout>Running as @review</local-command-stdout>\n<forked-skill-launch>{}</forked-skill-launch>"));
        assert!(hidden("<local-command-stdout>a review quoting </local-command-stdout> mid-output</local-command-stdout>"));
        let tn = "<task-notification>\n<status>completed</status>\n<summary>did X</summary>\n</task-notification>\n";
        assert!(matches!(classify_user_text(tn), UserText::Task(_)));
    }

    use super::*;

    #[test]
    fn command_label_extracts_name_and_args() {
        let echo = "<command-name>/compact</command-name>\n  <command-message>compact</command-message>\n  <command-args>foo bar</command-args>";
        assert_eq!(command_label(echo).as_deref(), Some("/compact foo bar"));
        let no_args = "<command-name>/resume</command-name>\n<command-args></command-args>";
        assert_eq!(command_label(no_args).as_deref(), Some("/resume"));
        assert_eq!(command_label("just a normal message"), None);
    }

    #[test]
    fn parse_task_notification_extracts_signal() {
        let tn = "<task-notification>\n<task-id>abc</task-id>\n<tool-use-id>t</tool-use-id>\n<output-file>/tmp/x</output-file>\n<status>completed</status>\n<summary>Agent did a thing</summary>\n<result>the full result body</result>\n</task-notification>";
        let n = parse_task_notification(tn).expect("parses");
        assert_eq!(n.status, "completed");
        assert_eq!(n.summary, "Agent did a thing");
        assert_eq!(n.result, "the full result body");
        assert!(parse_task_notification("hello").is_none());
    }

    #[test]
    fn task_notification_fields_lose_their_xml_escapes() {
        let tn = "<task-notification>\n<status>killed</status>\n<summary>Task \"cd x &amp;&amp; ls\" was stopped</summary>\n<result>a `&lt;sandbox&gt;` path</result>\n</task-notification>";
        let n = parse_task_notification(tn).expect("parses");
        assert_eq!(n.summary, "Task \"cd x && ls\" was stopped");
        assert_eq!(n.result, "a `<sandbox>` path");
    }

    #[test]
    fn skill_and_task_calls_summarise_by_the_thing_they_act_on() {
        let skill = serde_json::json!({"skill": "superpowers:brainstorming"});
        assert_eq!(tool_input_summary("Skill", &skill), "superpowers:brainstorming");
        let with_args = serde_json::json!({"skill": "session-read", "args": "93bee5e1 what failed"});
        assert_eq!(tool_input_summary("Skill", &with_args), "session-read · 93bee5e1 what failed");
        let blocked = serde_json::json!({"addBlockedBy": ["1", "2"], "taskId": "3"});
        assert_eq!(tool_input_summary("TaskUpdate", &blocked), "#3 addBlockedBy 1, 2");
        let done = serde_json::json!({"taskId": "4", "status": "completed"});
        assert_eq!(tool_input_summary("TaskUpdate", &done), "#4 status completed");
        assert_eq!(tool_input_summary("TaskStop", &serde_json::json!({"task_id": "bffuik9ep"})), "bffuik9ep");
        let create = serde_json::json!({"subject": "Port the protocol", "description": "d", "activeForm": "Porting"});
        assert_eq!(tool_input_summary("TaskCreate", &create), "Port the protocol");
        assert_eq!(tool_input_summary("TaskList", &serde_json::json!({})), "all tasks");
    }

    #[test]
    fn workflow_summarises_by_what_it_runs() {
        let inline = serde_json::json!({"script": "export const meta = {\n  name: 'review-changes',\n  description: \"Review the diff's files\",\n  phases: [{ title: 'Review' }],\n}\nawait agent('x')"});
        assert_eq!(tool_input_summary("Workflow", &inline), "review-changes · Review the diff's files");
        let path = serde_json::json!({"scriptPath": "/u/.claude/skills/session-read/session-digest.js", "args": {"plan": {}}});
        assert_eq!(tool_input_summary("Workflow", &path), "session-digest");
        assert_eq!(tool_input_summary("Workflow", &serde_json::json!({"name": "nightly", "args": {}})), "nightly");
        let escaped = serde_json::json!({"script": "export const meta = { name: `it\\`s`, description: 'a' }"});
        assert_eq!(tool_input_summary("Workflow", &escaped), "it\\`s · a");
    }

    #[test]
    fn a_workflow_script_is_cut_on_a_character_boundary() {
        // Byte 4000 of `meta…` falls inside the three-byte dash.
        let script = format!("export const meta = {{ name: 'long' }}\n//{}—tail", "x".repeat(3961));
        assert!(!script[script.find("meta").unwrap()..].is_char_boundary(4000));
        assert_eq!(tool_input_summary("Workflow", &serde_json::json!({ "script": script })), "long");
    }

    #[test]
    fn send_message_summarises_by_its_summary_then_its_message() {
        let both = serde_json::json!({"to": "a1", "summary": "State fixes", "message": "Follow-up on…"});
        assert_eq!(tool_input_summary("SendMessage", &both), "State fixes");
        let bare = serde_json::json!({"to": "a1", "message": "Follow-up\non your package"});
        assert_eq!(tool_input_summary("SendMessage", &bare), "Follow-up on your package");
    }

    #[test]
    fn skill_prompt_name_extracts_folder() {
        let t = "Base directory for this skill: /Users/x/.claude/plugins/superpowers/6.0.2/skills/brainstorming\n\n# Brainstorming\nbody";
        assert_eq!(skill_prompt_name(t).as_deref(), Some("brainstorming"));
        assert_eq!(skill_prompt_name("a normal user message"), None);
    }

    const PREAMBLE: &str = "This came from another Claude session — not typed by your user, but very likely working on their behalf.";

    #[test]
    fn a_teammate_idle_notice_is_its_result() {
        // As Claude Code 2.1.332 delivers it to a team lead.
        let t = format!(
            "Another Claude session sent a message:\n<teammate-message teammate_id=\"greeter\" color=\"blue\">\n\
             {{\"type\":\"idle_notification\",\"from\":\"greeter\",\"timestamp\":\"2026-11-28T09:18:20.286Z\",\
             \"idleReason\":\"available\",\"result\":\"HELLO\"}}\n</teammate-message>\n\n{PREAMBLE}"
        );
        let p = parse_peer_message(&t).expect("parses");
        assert_eq!(
            p,
            PeerNote {
                kind: PeerKind::Teammate,
                from: "greeter".into(),
                color: Some("blue".into()),
                tag: Some("idle".into()),
                body: "HELLO".into()
            }
        );
    }

    #[test]
    fn other_peer_kinds_name_their_sender_and_keep_a_plain_body() {
        let agent = "Another Claude session sent a message:\n<agent-message from=\"a7c3e9f1b2d4a6c8e\">\nHeads-up: **3 links** moved.\n\n- a\n- b\n</agent-message>\n\nThat \"other Claude session\" is an agent.";
        let p = parse_peer_message(agent).expect("parses");
        assert_eq!((p.kind, p.from.as_str(), p.tag, p.body.as_str()), (PeerKind::Subagent, "a7c3e9f1b2d4a6c8e", None, "Heads-up: **3 links** moved.\n\n- a\n- b"));

        let session = format!(
            "Another Claude session sent a message:\n<cross-session-message from=\"uds:/tmp/cc-socks/44304.sock\" from-name=\"zillydev-e8\" from-mode=\"bypass\">\nI'll leave them to you.\n</cross-session-message>\n\n{PREAMBLE}"
        );
        let p = parse_peer_message(&session).expect("parses");
        assert_eq!((p.kind, p.from.as_str(), p.color, p.body.as_str()), (PeerKind::Session, "zillydev-e8", None, "I'll leave them to you."));
    }

    #[test]
    fn a_bare_block_is_a_peer_message_too() {
        // A queued attachment, and the lead's message in a teammate's own transcript, carry no wrapper.
        let queued = "<agent-message from=\"a7c\">\nAudit done.\n</agent-message>";
        assert_eq!(parse_peer_message(queued).map(|p| p.body), Some("Audit done.".into()));
        let lead = "<teammate-message teammate_id=\"team-lead\" summary=\"Thanks, that&apos;s all\">\nThanks, that's all.\n</teammate-message>";
        let p = parse_peer_message(lead).expect("parses");
        assert_eq!((p.from.as_str(), p.body.as_str()), ("team-lead", "Thanks, that's all."));
    }

    #[test]
    fn other_notices_are_tagged_by_their_type() {
        let t = "<teammate-message teammate_id=\"g\">\n{\"type\":\"shutdown_request\",\"reason\":\"done\"}\n</teammate-message>";
        let p = parse_peer_message(t).expect("parses");
        assert_eq!((p.tag.as_deref(), p.body.as_str()), (Some("shutdown request"), "done"));
    }

    #[test]
    fn text_that_only_mentions_a_peer_tag_is_not_one() {
        assert!(parse_peer_message("why does <agent-message from=\"x\">hi</agent-message> render raw?").is_none());
        assert!(parse_peer_message("<agent-messages>x</agent-messages>").is_none());
        assert!(parse_peer_message("<agent-message from=\"x\">never closed").is_none());
        assert!(parse_peer_message("Another Claude session sent a message: hello").is_none());
    }

    #[test]
    fn one_line_compacts_skill_prompt() {
        let t = "Base directory for this skill: /a/b/skills/writing-plans\n# Writing Plans";
        assert_eq!(one_line(t).as_deref(), Some("skill: writing-plans"));
    }

    #[test]
    fn one_line_compacts_both_kinds() {
        assert_eq!(one_line("<command-name>/compact</command-name>").as_deref(), Some("/compact"));
        let tn = "<task-notification>\n<status>completed</status>\n<summary>did X</summary>\n<result>r</result>\n</task-notification>";
        assert_eq!(one_line(tn).as_deref(), Some("task · completed · did X"));
        assert_eq!(one_line("a normal message"), None);
    }

    #[test]
    fn tool_input_summary_names_what_the_call_did() {
        use serde_json::json;
        assert_eq!(tool_input_summary("Bash", &json!({"command": "git status", "description": "Show status"})), "git status");
        assert_eq!(tool_input_summary("Edit", &json!({"file_path": "src/a.ts", "old_string": "x"})), "src/a.ts");
        assert_eq!(tool_input_summary("Grep", &json!({"pattern": "TODO", "path": "src"})), "TODO");
        assert_eq!(tool_input_summary("Glob", &json!({"pattern": "**/*.rs"})), "**/*.rs");
        assert_eq!(tool_input_summary("WebFetch", &json!({"url": "https://x.dev", "prompt": "p"})), "https://x.dev");
        assert_eq!(tool_input_summary("Agent", &json!({"description": "Find callers", "prompt": "long"})), "Find callers");
        assert_eq!(
            tool_input_summary("TodoWrite", &json!({"todos": [{"content": "Write tests", "status": "pending"}]})),
            "Write tests"
        );
    }

    #[test]
    fn tool_input_summary_shows_an_askuserquestion_question_not_its_json() {
        let input = serde_json::json!({"questions": [
            {"question": "Which plan should new orgs start on?", "header": "Plan", "options": []},
            {"question": "Second?", "header": "B", "options": []}
        ]});
        assert_eq!(tool_input_summary("AskUserQuestion", &input), "Which plan should new orgs start on?");
    }

    #[test]
    fn antigravity_calls_summarise_by_what_they_act_on() {
        let s = |name: &str, input: serde_json::Value| tool_input_summary(name, &input);
        assert_eq!(s("run_command", serde_json::json!({"CommandLine": "cargo test", "toolSummary": "Run tests"})), "cargo test");
        assert_eq!(s("edit_file", serde_json::json!({"Path": "/w/src/a.rs", "Target": "x", "Replacement": "y"})), "/w/src/a.rs");
        assert_eq!(s("write_to_file", serde_json::json!({"TargetFile": "/w/b.rs", "CodeContent": "x"})), "/w/b.rs");
        assert_eq!(s("view_file", serde_json::json!({"AbsolutePath": "/w/c.rs"})), "/w/c.rs");
        assert_eq!(s("list_dir", serde_json::json!({"DirectoryPath": "/w/src"})), "/w/src");
        assert_eq!(s("grep_search", serde_json::json!({"Query": "fn parse", "SearchPath": "/w"})), "fn parse");
        assert_eq!(s("read_url_content", serde_json::json!({"Url": "https://example.com"})), "https://example.com");
        let ask = serde_json::json!({"questions": [{"question": "Which fix?", "options": ["a", "b"]}]});
        assert_eq!(s("ask_question", ask), "Which fix?");
        let steps = serde_json::json!({"steps": [{"title": "Read the parser", "status": "done"}]});
        assert_eq!(s("update_steps", steps), "Read the parser");
        let one = serde_json::json!({"TypeName": "research", "Role": "Researcher", "Prompt": "Survey", "Description": "Research parsers"});
        assert_eq!(s("invoke_subagent", one), "Research parsers");
        let many = serde_json::json!({"Subagents": [{"TypeName": "research", "Role": "Researcher", "Prompt": "Survey"}]});
        assert_eq!(s("invoke_subagent", many), "Researcher");
        assert_eq!(s("manage_task", serde_json::json!({"Action": "kill", "TaskId": "task-8"})), "kill · task-8");
        assert_eq!(s("schedule", serde_json::json!({"Prompt": "Check CI", "DurationSeconds": 30})), "in 30s · Check CI");
        assert_eq!(s("find_by_name", serde_json::json!({"Pattern": "*.rs", "SearchDirectory": "/w"})), "*.rs in /w");
        assert_eq!(s("read_resource", serde_json::json!({"ServerName": "docs", "Uri": "doc://a"})), "docs · doc://a");
        assert_eq!(s("send_message", serde_json::json!({"Recipient": "abc", "Message": "Go on"})), "Go on");
        let path = format!("/w/{}/parser.rs", "deep/".repeat(40));
        assert!(s("read_file", serde_json::json!({"Path": path})).ends_with("/parser.rs"));
    }

    #[test]
    fn run_workflow_summarises_by_its_description_then_its_script() {
        let s = |input: serde_json::Value| tool_input_summary("run_workflow", &input);
        assert_eq!(s(serde_json::json!({"Description": "Review the diff", "Script": "x = 1"})), "Review the diff");
        assert_eq!(s(serde_json::json!({"ScriptPath": "/w/flows/review.py"})), "review");
        assert_eq!(s(serde_json::json!({"Script": "\nresult = agent('go')\nprint(result)"})), "result = agent('go')");
    }

    #[test]
    fn a_long_path_keeps_its_file_name() {
        let deep = format!("/Users/me/{}/deploy-panel-v2/components/OfferCard.tsx", "nested/".repeat(20));
        let s = tool_input_summary("Edit", &serde_json::json!({ "file_path": deep }));
        assert_eq!(s.chars().count(), 120, "capped");
        assert!(s.starts_with('…'), "cut from the front, where the least telling part is");
        assert!(s.ends_with("/components/OfferCard.tsx"), "the file name survives: {s}");
    }

    #[test]
    fn tool_input_summary_falls_back_to_common_keys_then_json_on_one_capped_line() {
        use serde_json::json;
        assert_eq!(tool_input_summary("mcp__srv__search", &json!({"query": "needle"})), "needle");
        assert_eq!(tool_input_summary("Mystery", &json!({"n": 1})), r#"{"n":1}"#);
        let long = tool_input_summary("Bash", &json!({"command": format!("echo {}\nnext", "a".repeat(200))}));
        assert_eq!(long.chars().count(), 120, "capped");
        assert!(long.ends_with('…') && !long.contains('\n'), "one line, marked as cut");
    }
}
