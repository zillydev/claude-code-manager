//! A tool call as its card draws it, pure of Rune's elements: the header (the tool's name, a summary, a status chip,
//! chips, the files a shell command changed), the input's body (Markdown prose, a checklist, a diff, a shell snippet, a
//! question, or JSON) and the result's (one line, Markdown prose, or terminal text). The first body kind that reads a
//! call wins, in that order. An answered question is no card at all but the user's answer. Find searches
//! `Card::segments`, the very text each part draws.

mod agents;
mod ask;
mod diff;
mod json;
mod names;
mod shell;
mod tasks;
#[cfg(test)]
mod tests;

use ccm_domain::ansi;
use ccm_domain::appearance::{is_ask_tool, is_posted_ask, line_count};
use ccm_domain::backend::transcript::{ToolResult, ToolTokens};
use ccm_domain::details::estimate_tool_tokens;
use serde_json::Value;

pub use ask::{AskItem, AskKind, AskLine, AskOption, AskReply, AskRow, outcome_text};
pub use diff::{
    Changes, DiffFile, DiffLine, DiffRow, FileView, Gap, Heading, HeadingRuns, Hunks, LineKind, Placed, asked, files_label, unchanged_lines,
};
pub use json::pretty_result;
pub use names::{NameRead, Names};
pub use shell::ShellLine;
pub use tasks::Step;

/// One tool call's card.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Card {
    /// The tool's name as drawn: an MCP tool as `server · tool`.
    pub name: String,
    /// On one line, as the header draws it.
    pub summary: String,
    /// The summary is text no body repeats (an agent's description, a message's summary), so find searches it.
    pub own_summary: bool,
    pub status: Option<String>,
    pub chips: Vec<String>,
    pub input: Input,
    /// Lines the input's body runs to, as a closed part's row and a clamp's toggle count them.
    pub input_lines: usize,
    /// `None` while the call has no result.
    pub output: Option<Output>,
    /// Lines the result's body runs to (0 with no result).
    pub output_lines: usize,
    pub changes: Option<Changes>,
    /// Context tokens this call added once settled (`None` while pending).
    pub tokens: Option<ToolTokens>,
    /// An answered question: drawn as the user's answer instead of a card.
    pub answer: Option<AskReply>,
    /// The session names it read, so it is read again only when one of them changes.
    pub names: Vec<NameRead>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Input {
    /// Markdown: a subagent's brief, a message, a workflow, what a task tool asks.
    Prose(String),
    /// A plan written down.
    Checklist(Vec<Step>),
    Diff(DiffFile),
    Shell(Vec<ShellLine>),
    Ask(Vec<AskLine>),
    /// Pretty-printed JSON, or the patch or script that is the whole of a call.
    Json(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Output {
    /// A launch, a receipt, an acknowledgement.
    Line(String),
    /// A report written in Markdown (a foreground agent's).
    Prose(String),
    /// Terminal text with its ANSI escapes (MCP JSON pretty-printed), red when the call failed; the result's images
    /// draw under it.
    Terminal { text: String, error: bool },
}

/// A part of a card find searches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// The header's `Name:`, always drawn: where a match in a closed part shows.
    Name,
    Summary,
    Input,
    Result,
    Changes,
    /// An answered question's bubble.
    Answer,
}

/// A part's drawn text: as it is, or Markdown whose rendered text is what draws.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Drawn {
    Plain(String),
    Markdown(String),
}

/// `mcp__deployer-prod__fetch_app_logs` → `deployer-prod · fetch_app_logs`; any other name as it is.
pub fn pretty_name(name: &str) -> String {
    let Some(rest) = name.strip_prefix("mcp__") else { return name.to_owned() };
    match rest.split_once("__") {
        Some((server, tool)) => format!("{server} · {tool}"),
        None => name.to_owned(),
    }
}

/// The card for the call `name` made with `input_json` (the store's `summary` its header's), answered by `result`;
/// `names` are the session's names for background tasks and created tasks.
pub fn card(
    name: &str,
    input_json: &str,
    summary: &str,
    result: Option<&ToolResult>,
    context_tokens: Option<ToolTokens>,
    names: &Names,
) -> Card {
    let input: Value = serde_json::from_str(input_json).unwrap_or(Value::Null);
    let text = result.map(|r| r.text.as_str());
    let mut names = names::Lookup::new(names);
    let task = tasks::row(name, &input, text, &mut names);
    let mut chips = task.as_ref().map(|t| t.chips.clone()).unwrap_or_default();
    if agents::is_agent(name) {
        chips.extend(agents::chips(&input, text));
    }
    if agents::is_send(name)
        && let Some(to) = agents::recipient(&input)
    {
        chips.push(format!("→ {}", names.background(to).as_deref().unwrap_or(to)));
    }
    let answer = if is_posted_ask(name) {
        ask::posted(&input)
    } else if is_ask_tool(name) {
        ask::reply(&input, text)
    } else {
        None
    };
    let body = input_view(name, &input, input_json, text);
    let output = result.map(|r| output_view(name, r));
    // OpenCode says of an edit too what it changed, which its input already shows.
    let changes = result.and_then(|r| r.file_changes.as_ref()).filter(|_| !matches!(body, Input::Diff(_))).map(diff::changes);
    let tokens = result.map(|r| {
        context_tokens.unwrap_or_else(|| ToolTokens { tokens: estimate_tool_tokens(input_json, &r.text, r.images.len()), exact: false })
    });
    Card {
        name: pretty_name(name),
        summary: one_line(task.as_ref().and_then(|t| t.header.as_deref()).unwrap_or(summary)),
        own_summary: agents::summary_is_own(name, &input),
        status: task.and_then(|t| t.status),
        chips,
        input_lines: body.lines(),
        input: body,
        output_lines: output.as_ref().map_or(0, Output::lines),
        output,
        changes,
        tokens,
        answer,
        names: names.into_read(),
    }
}

/// The header's summary: its lines run on with spaces, trimmed.
fn one_line(summary: &str) -> String {
    summary.replace('\n', " ").trim().to_owned()
}

/// The input's body: prose, then a diff, a shell snippet, a question, and JSON for anything else.
fn input_view(name: &str, input: &Value, raw: &str, result: Option<&str>) -> Input {
    if let Some(p) = prose(name, input).filter(|p| !p.is_empty()) {
        return Input::Prose(p);
    }
    let steps = tasks::steps(name, input);
    if !steps.is_empty() {
        return Input::Checklist(steps);
    }
    if let Some(d) = diff::edit(name, input) {
        return Input::Diff(d);
    }
    if shell::is_shell(name)
        && let Some(lines) = shell::lines(input)
    {
        return Input::Shell(lines);
    }
    if is_ask_tool(name)
        && let Some(lines) = ask::lines(input, result)
    {
        return Input::Ask(lines);
    }
    if let Some(text) = written(name, input) {
        return Input::Json(text.to_owned());
    }
    Input::Json(if input.is_null() && !raw.trim().is_empty() && raw.trim() != "null" { raw.to_owned() } else { json::pretty(input) })
}

/// The one text that OpenCode's `patch` or `execute` takes, whose lines JSON would run together.
fn written<'a>(name: &str, input: &'a Value) -> Option<&'a str> {
    let key = match name {
        "patch" => "patchText",
        "execute" => "code",
        _ => return None,
    };
    input.get(key)?.as_str()
}

/// A call's input as Markdown, for the tools whose input is something to read.
fn prose(name: &str, input: &Value) -> Option<String> {
    if agents::is_agent(name) {
        return agents::prompt(input);
    }
    if agents::is_send(name) || name == "post_message" {
        return agents::message(input).map(str::to_owned);
    }
    if agents::is_workflow(name) {
        return agents::workflow(input);
    }
    match name {
        "define_subagent" => agents::define_subagent(input),
        "swarm" => agents::swarm(input),
        "manage_task" => tasks::manage_task(input),
        "schedule" => tasks::schedule(input),
        "Skill" | "skill" => tasks::skill(input),
        "TaskUpdate" => tasks::task_update(input),
        "TaskStop" => tasks::task_stop(input),
        "TaskCreate" => tasks::task_create(input),
        "TaskGet" => tasks::task_get(input),
        "TaskList" => Some("Lists the session's tasks".to_owned()),
        "TaskOutput" => tasks::task_output(input),
        _ => None,
    }
}

/// The result's body: one line, then prose, and terminal text for anything else.
fn output_view(name: &str, r: &ToolResult) -> Output {
    let terminal = |text: String| Output::Terminal { text, error: r.is_error };
    if r.is_error {
        return terminal(json::pretty_result(&r.text).into_owned());
    }
    if let Some(line) = result_line(name, &r.text).filter(|l| !l.is_empty()) {
        return Output::Line(line);
    }
    if agents::is_agent(name) && !r.text.is_empty() {
        return Output::Prose(r.text.clone());
    }
    let record = (name == "TaskOutput").then(|| tasks::output_record(&r.text)).flatten();
    match record.and_then(|rec| rec.output.clone().map(|out| format!("{}\n\n{out}", tasks::output_line(&rec)))) {
        Some(text) => terminal(text),
        None => terminal(json::pretty_result(&r.text).into_owned()),
    }
}

fn result_line(name: &str, text: &str) -> Option<String> {
    if agents::is_agent(name) {
        return agents::launch_id(text).map(agents::launch_line);
    }
    if agents::is_send(name) {
        return agents::receipt(text, name);
    }
    if agents::is_workflow(name) {
        return agents::workflow_launch(text);
    }
    match name {
        "Skill" => tasks::skill_line(text),
        "TaskStop" => tasks::stop_line(text),
        "TaskUpdate" | "TaskList" => (!text.contains('\n')).then(|| text.trim().to_owned()),
        "TaskCreate" => tasks::created_id(text).map(|n| format!("created #{n}")),
        "TaskOutput" => tasks::output_record(text).filter(|r| r.output.is_none()).map(|r| tasks::output_line(&r)),
        _ => None,
    }
}

impl Input {
    /// What the body draws.
    pub fn drawn(&self) -> Drawn {
        match self {
            Input::Prose(md) => Drawn::Markdown(md.clone()),
            Input::Checklist(steps) => Drawn::Markdown(tasks::checklist(steps)),
            Input::Diff(d) => Drawn::Plain(d.placed().0),
            Input::Shell(lines) => Drawn::Plain(shell::text(lines)),
            Input::Ask(lines) => Drawn::Plain(ask::text(lines)),
            Input::Json(s) => Drawn::Plain(s.clone()),
        }
    }

    fn lines(&self) -> usize {
        match self {
            Input::Diff(d) => d.hunks.lines.len(),
            Input::Prose(s) | Input::Json(s) => line_count(s),
            other => line_count(other.drawn().source()),
        }
    }
}

impl Output {
    pub fn drawn(&self) -> Drawn {
        match self {
            Output::Line(s) => Drawn::Plain(s.clone()),
            Output::Prose(md) => Drawn::Markdown(md.clone()),
            Output::Terminal { text, .. } => Drawn::Plain(ansi::strip(text)),
        }
    }

    fn lines(&self) -> usize {
        match self {
            Output::Line(s) | Output::Prose(s) => line_count(s),
            Output::Terminal { text, .. } => line_count(&ansi::strip(text)),
        }
    }
}

impl Drawn {
    /// The text as written: plain text, or the Markdown source.
    pub fn source(&self) -> &str {
        match self {
            Drawn::Plain(s) | Drawn::Markdown(s) => s,
        }
    }
}

impl Card {
    /// The header's name as it draws, `Bash:`.
    pub fn name_label(&self) -> String {
        format!("{}:", self.name)
    }

    /// Every part find searches, in the card's order: an answered question is its bubble alone.
    pub fn segments(&self) -> Vec<(Field, Drawn)> {
        if let Some(a) = &self.answer {
            return vec![(Field::Answer, Drawn::Plain(a.text()))];
        }
        let mut out = vec![(Field::Name, Drawn::Plain(self.name_label()))];
        if self.own_summary {
            out.push((Field::Summary, Drawn::Plain(self.summary.clone())));
        }
        out.push((Field::Input, self.input.drawn()));
        out.extend(self.output.as_ref().map(|o| (Field::Result, o.drawn())));
        out.extend(self.changes.as_ref().map(|c| (Field::Changes, Drawn::Plain(c.placed().0))));
        out
    }

    /// Where each diff row of part `field` (an edit's input, or the changes) sits in its find text.
    pub fn diff_rows(&self, field: Field) -> Option<Vec<Placed>> {
        match (field, &self.input, &self.changes) {
            (Field::Input, Input::Diff(d), _) => Some(d.placed().1),
            (Field::Changes, _, Some(c)) => Some(c.placed().1),
            _ => None,
        }
    }

    /// The input's body is a diff, which the mode's diffs knob sizes instead of the tool input's.
    pub fn is_diff(&self) -> bool {
        matches!(self.input, Input::Diff(_))
    }
}
