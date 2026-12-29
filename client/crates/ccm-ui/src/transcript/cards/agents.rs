//! Subagent calls (Claude's `Agent`, `Task` in older sessions, Agy's `invoke_subagent`, Codex's `spawn_agent`, OpenCode's
//! `subagent`), the messages sent between sessions, and workflows: the brief as Markdown, the chips saying how the agent runs, and the
//! one line a launch or a receipt reads as.

use serde_json::Value;

use super::json::{find_word, is_true, line_after, pick, pretty, str_of, word, word_dash};

pub fn is_agent(name: &str) -> bool {
    matches!(name, "Agent" | "Task" | "invoke_subagent" | "spawn_agent" | "subagent")
}

pub fn is_send(name: &str) -> bool {
    matches!(name, "SendMessage" | "send_message")
}

pub fn is_workflow(name: &str) -> bool {
    matches!(name, "Workflow" | "run_workflow")
}

/// The subagents one `invoke_subagent` call starts together.
fn subagents(input: &Value) -> impl Iterator<Item = &Value> {
    input.get("Subagents").and_then(Value::as_array).into_iter().flatten().filter(|s| s.is_object())
}

/// The prompt the subagent was given; several started together read as a section each, headed by its role.
pub fn prompt(input: &Value) -> Option<String> {
    if let Some(own) = pick(input, &["prompt", "Prompt"]) {
        return Some(own.to_owned());
    }
    let parts: Vec<String> = subagents(input)
        .filter_map(|s| {
            let prompt = pick(s, &["Prompt"])?;
            Some(pick(s, &["Role", "TypeName"]).map_or_else(|| prompt.to_owned(), |role| format!("**{role}**\n\n{prompt}")))
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// The agent id when the result is the launch notice, whose rest is instructions to the model: Claude's async launch,
/// or Agy's or OpenCode's, which always start a subagent this way, named by its conversation or session.
pub fn launch_id(result: &str) -> Option<&str> {
    if result.starts_with("Async agent launched successfully.") {
        return named(result, "agentId: ");
    }
    if result.starts_with("The subagent is working in the background") {
        return named(result, "sessionID: ");
    }
    let rest = result.strip_prefix("Started subagent").filter(|r| !r.starts_with(super::json::is_word))?;
    named(rest.lines().next().unwrap_or_default(), "Conversation ID: ")
}

pub fn launch_line(id: &str) -> String {
    format!("launched in background · agent {id}")
}

/// The `[\w-]+` id after the first `key` at a word boundary in `s`.
fn named<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    find_word(s, key).map(|at| word_dash(&s[at + key.len()..])).filter(|id| !id.is_empty())
}

/// What a subagent call is for, in the caller's words.
pub fn description(input: &Value) -> Option<&str> {
    pick(input, &["description", "Description", "Role", "task_name"]).or_else(|| subagents(input).next().and_then(|s| pick(s, &["Role"])))
}

/// How the agent runs: its type, model, effort, isolation, and whether it ran in the background.
pub fn chips(input: &Value, result: Option<&str>) -> Vec<String> {
    let keys: [&[&str]; 4] = [
        &["subagent_type", "TypeName", "agent_type", "agent"],
        &["model", "Model"],
        &["effort", "Effort", "reasoning_effort"],
        &["isolation", "Workspace"],
    ];
    let mut out: Vec<String> = keys.iter().filter_map(|keys| pick(input, keys).map(str::to_owned)).collect();
    if is_true(input, "run_in_background") || result.and_then(launch_id).is_some() {
        out.push("background".to_owned());
    }
    out
}

/// Whether the header's summary is text the body leaves out (an agent's description, a message's summary), so find
/// searches the header for it.
pub fn summary_is_own(name: &str, input: &Value) -> bool {
    if is_agent(name) {
        return description(input).is_some();
    }
    is_send(name) && pick(input, &["summary", "Summary"]).is_some()
}

/// What a message said; older Claude Code also kept a cut copy in `content`.
pub fn message(input: &Value) -> Option<&str> {
    pick(input, &["message", "content", "Message", "Content"])
}

pub fn recipient(input: &Value) -> Option<&str> {
    pick(input, &["to", "recipient", "Recipient"])
}

/// A send receipt's one human line: Claude's JSON `message`, or the single plain line Agy's `send_message` writes.
pub fn receipt(result: &str, name: &str) -> Option<String> {
    match serde_json::from_str::<Value>(result) {
        Ok(v) => v.get("message").and_then(Value::as_str).map(str::to_owned),
        Err(_) => {
            let line = result.trim();
            (name == "send_message" && !line.is_empty() && !line.contains('\n')).then(|| line.to_owned())
        }
    }
}

/// A `define_subagent` call: the name, what it is for, what it may use, then its system prompt.
pub fn define_subagent(input: &Value) -> Option<String> {
    let name = str_of(input, "name")?;
    let mut lines = vec![format!("Defines subagent `{name}`")];
    if let Some(d) = str_of(input, "description") {
        lines.push(format!("*{d}*"));
    }
    let grants: Vec<&str> =
        [("enable_write_tools", "write tools"), ("enable_mcp_tools", "MCP tools"), ("enable_subagent_tools", "its own subagents")]
            .into_iter()
            .filter(|(k, _)| is_true(input, k))
            .map(|(_, says)| says)
            .collect();
    if !grants.is_empty() {
        lines.push(format!("**Allowed** {}", grants.join(", ")));
    }
    lines.extend(str_of(input, "system_prompt").map(str::to_owned));
    Some(lines.join("\n\n"))
}

/// A `swarm` call by the task it hands out.
pub fn swarm(input: &Value) -> Option<String> {
    let prompt = pick(input, &["Prompt", "prompt"]);
    let description = pick(input, &["Description", "description"]);
    match (prompt, description) {
        (Some(p), Some(d)) => Some(format!("*{d}*\n\n{p}")),
        (p, d) => p.or(d).map(str::to_owned),
    }
}

fn longest_ticks(s: &str) -> usize {
    s.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// A fenced block whose fence outruns any backtick run inside, so a script holding ``` cannot close it early.
fn fence(lang: &str, text: &str) -> String {
    let f = "`".repeat(longest_ticks(text).max(2) + 1);
    format!("{f}{lang}\n{text}\n{f}")
}

fn code(s: &str) -> String {
    let f = "`".repeat(longest_ticks(s) + 1);
    if f.len() > 1 { format!("{f} {s} {f}") } else { format!("{f}{s}{f}") }
}

/// A workflow call: what it runs and resumes, its args as JSON, and an inline script in its language (JavaScript for
/// Claude's `Workflow`, Python for Agy's `run_workflow`); `None` when it names nothing to run.
pub fn workflow(input: &Value) -> Option<String> {
    let python = str_of(input, "Script");
    let script = str_of(input, "script").or(python);
    let path = pick(input, &["scriptPath", "ScriptPath"]);
    let saved = str_of(input, "name");
    if script.is_none() && path.is_none() && saved.is_none() {
        return None;
    }
    let mut parts: Vec<String> = str_of(input, "Description").map(str::to_owned).into_iter().collect();
    match (path, saved) {
        (Some(p), _) => parts.push(format!("Script {}", code(p))),
        (None, Some(n)) => parts.push(format!("Saved workflow {}", code(n))),
        (None, None) => {}
    }
    if let Some(run) = str_of(input, "resumeFromRunId") {
        parts.push(format!("Resumes run {}", code(run)));
    }
    if let Some(args) = input.get("args") {
        parts.push(fence("json", &pretty(args)));
    }
    if let Some(s) = script {
        parts.push(fence(if python.is_some() { "python" } else { "js" }, s));
    }
    Some(parts.join("\n\n"))
}

/// A workflow's launch notice as one line: its run id and summary.
pub fn workflow_launch(result: &str) -> Option<String> {
    let at = result.lines().position(|l| l.starts_with("Workflow launched in background."))?;
    let id = result.lines().skip(at).find_map(|l| l.strip_prefix("Run ID: ")).map(|r| r.split_whitespace().next().unwrap_or_default())?;
    if id.is_empty() {
        return None;
    }
    let summary = line_after(result, "Summary: ").filter(|s| !s.is_empty());
    Some(format!("launched in background · run {id}{}", summary.map(|s| format!(" · {s}")).unwrap_or_default()))
}

/// The background task a workflow's launch names (`Task ID: w9`).
pub fn workflow_task(result: &str) -> Option<&str> {
    let id = word(result.strip_prefix("Workflow launched in background. Task ID: ")?);
    (!id.is_empty()).then_some(id)
}
