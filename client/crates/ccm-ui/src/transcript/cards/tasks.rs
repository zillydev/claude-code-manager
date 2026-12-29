//! Skill and the task tools (Claude's `TaskCreate`, `TaskUpdate`, `TaskGet`, `TaskList`, `TaskOutput`, `TaskStop`;
//! Agy's `manage_task`, `schedule`, `update_steps`; OpenCode's `skill`, `todowrite`): what each asks as a line of Markdown, the one line its result
//! reads as, and the row a task's call takes (named by subject or by what it runs, its status and id).

use serde_json::Value;

use super::json::{is_true, str_of, text_of, word};
use super::names::Lookup;

/// `#1, #2` for a list of task ids.
fn task_ids(v: Option<&Value>) -> Option<String> {
    let list = v?.as_array().filter(|l| !l.is_empty())?;
    Some(list.iter().map(|x| format!("#{}", x.as_str().map_or_else(|| x.to_string(), str::to_owned))).collect::<Vec<_>>().join(", "))
}

pub fn skill(input: &Value) -> Option<String> {
    let skill = ["skill", "command", "id"].iter().find_map(|k| str_of(input, k))?;
    Some(match str_of(input, "args") {
        Some(args) => format!("Runs skill `{skill}`\n\n{args}"),
        None => format!("Runs skill `{skill}`"),
    })
}

pub fn skill_line(result: &str) -> Option<String> {
    if result.starts_with("Launching skill: ") {
        return Some("launched".to_owned());
    }
    let rest = result.strip_prefix("Skill \"")?;
    let (name, after) = rest.split_once('"')?;
    (!name.is_empty() && after.starts_with(" launched (forked execution")).then(|| "launched in the background".to_owned())
}

pub fn task_create(input: &Value) -> Option<String> {
    let subject = str_of(input, "subject")?;
    let mut lines = vec![format!("Creates task **{subject}**")];
    lines.extend(str_of(input, "activeForm").map(|a| format!("*{a}*")));
    lines.extend(str_of(input, "description").map(str::to_owned));
    Some(lines.join("\n\n"))
}

pub fn task_update(input: &Value) -> Option<String> {
    let id = text_of(input, "taskId")?;
    let mut lines = vec![format!("Updates task #{id}")];
    lines.extend(str_of(input, "status").map(|s| format!("**Status** `{s}`")));
    lines.extend(str_of(input, "subject").map(|s| format!("**Subject** {s}")));
    lines.extend(task_ids(input.get("addBlockedBy")).map(|b| format!("**Blocked by** {b}")));
    lines.extend(task_ids(input.get("addBlocks")).map(|b| format!("**Blocks** {b}")));
    lines.extend(str_of(input, "description").map(str::to_owned));
    Some(lines.join("\n\n"))
}

fn task_id(input: &Value) -> Option<String> {
    text_of(input, "taskId").or_else(|| text_of(input, "task_id"))
}

pub fn task_get(input: &Value) -> Option<String> {
    task_id(input).map(|id| format!("Reads task `#{id}`"))
}

/// The background task a `TaskStop` or `TaskOutput` names.
pub fn stop_id(input: &Value) -> Option<&str> {
    str_of(input, "task_id").or_else(|| str_of(input, "taskId"))
}

pub fn task_stop(input: &Value) -> Option<String> {
    stop_id(input).map(|id| format!("Stops task `{id}`"))
}

/// A `TaskStop` receipt as one line.
pub fn stop_line(result: &str) -> Option<String> {
    let v: Value = serde_json::from_str(result).ok()?;
    let message = v.get("message")?.as_str()?;
    Some(if message.starts_with("Successfully stopped task") { "stopped".to_owned() } else { message.to_owned() })
}

/// A `TaskCreate`'s number, from `Task #3 created successfully: …`.
pub fn created_id(result: &str) -> Option<&str> {
    let rest = result.strip_prefix("Task #")?;
    let n = &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())];
    (!n.is_empty() && rest[n.len()..].starts_with(" created successfully")).then_some(n)
}

/// A `TaskCreate`'s number and subject, from the line saying so.
pub fn created(result: &str) -> Option<(&str, &str)> {
    result.lines().find_map(|l| {
        let n = created_id(l)?;
        let subject = l.split_once(" created successfully: ")?.1;
        (!subject.is_empty()).then_some((n, subject))
    })
}

/// `TaskOutput`'s `<retrieval_status>` record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutputRecord {
    pub retrieval: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub exit_code: Option<String>,
    pub output: Option<String>,
}

fn tag(text: &str, t: &str) -> Option<String> {
    let open = format!("<{t}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{t}>"))? + start;
    Some(text[start..end].trim().to_owned())
}

pub fn output_record(result: &str) -> Option<OutputRecord> {
    if !result.starts_with("<retrieval_status>") {
        return None;
    }
    let output = result.find("<output>").and_then(|at| {
        let body = &result[at + "<output>".len()..];
        let body = body.strip_prefix('\n').unwrap_or(body);
        let inner = &body[..body.find("</output>")?];
        Some(inner.strip_suffix('\n').unwrap_or(inner).to_owned())
    });
    Some(OutputRecord {
        retrieval: tag(result, "retrieval_status"),
        kind: tag(result, "task_type"),
        status: tag(result, "status"),
        exit_code: tag(result, "exit_code"),
        output: output.filter(|o| !o.is_empty()),
    })
}

/// A record's headline: what the task is, where it stands, and whether the wait gave up.
pub fn output_line(r: &OutputRecord) -> String {
    let kind = r.kind.as_deref().map(|k| match k {
        "local_bash" => "shell command".to_owned(),
        "local_agent" => "agent".to_owned(),
        "mcp_task" => "MCP task".to_owned(),
        other => other.to_owned(),
    });
    let mut parts: Vec<String> =
        kind.into_iter().chain(r.status.as_deref().map(|s| s.replace('_', " "))).filter(|p| !p.is_empty()).collect();
    parts.extend(r.exit_code.as_deref().filter(|c| !c.is_empty()).map(|c| format!("exit {c}")));
    parts.extend(r.retrieval.as_deref().and_then(|r| match r {
        "timeout" => Some("stopped waiting".to_owned()),
        "not_ready" => Some("not ready yet".to_owned()),
        _ => None,
    }));
    parts.join(" · ")
}

const MS_PER_S: u64 = 1000;
const MS_PER_MIN: u64 = 60_000;

pub fn task_output(input: &Value) -> Option<String> {
    let id = stop_id(input)?;
    if input.get("block").and_then(Value::as_bool) == Some(false) {
        return Some(format!("Reads task `{id}` without waiting"));
    }
    let wait = match input.get("timeout").and_then(Value::as_u64) {
        Some(ms) if ms.is_multiple_of(MS_PER_MIN) => format!(" up to {}m", ms / MS_PER_MIN),
        Some(ms) => format!(" up to {}s", (ms + MS_PER_S / 2) / MS_PER_S),
        None => String::new(),
    };
    Some(format!("Waits{wait} for task `{id}`"))
}

pub fn manage_task(input: &Value) -> Option<String> {
    let action = str_of(input, "Action")?;
    let on = str_of(input, "TaskId").map(|id| format!(" `{id}`")).unwrap_or_default();
    Some(match action {
        "list" => "Lists the background tasks".to_owned(),
        "kill" => format!("Stops task{on}"),
        "status" => format!("Reads task{on}"),
        "send_input" => match str_of(input, "Input") {
            Some(sent) => format!("Sends input to task{on}\n\n```\n{sent}\n```"),
            None => format!("Sends input to task{on}"),
        },
        other => format!("Runs `{other}` on task{on}"),
    })
}

const SECS_PER_MIN: u64 = 60;

pub fn schedule(input: &Value) -> Option<String> {
    let when = str_of(input, "CronExpression").map(|c| format!("on cron `{c}`")).or_else(|| {
        let secs = input.get("DurationSeconds")?.as_u64()?;
        Some(if secs > 0 && secs.is_multiple_of(SECS_PER_MIN) { format!("in {}m", secs / SECS_PER_MIN) } else { format!("in {secs}s") })
    });
    let prompt = str_of(input, "Prompt");
    if when.is_none() && prompt.is_none() {
        return None;
    }
    let mut first = when.map_or_else(|| "Fires on a schedule".to_owned(), |w| format!("Fires {w}"));
    if let Some(max) = text_of(input, "MaxIterations") {
        first.push_str(&format!(", at most {max} times"));
    }
    if is_true(input, "IsDaemon") {
        first.push_str(", after this task too");
    }
    let mut lines = vec![first];
    if let Some(until) = str_of(input, "TimerCondition").filter(|u| *u != "never") {
        lines.push(format!(
            "**Cancelled by** {}",
            if until == "any" { "any message".to_owned() } else { format!("a message from `{until}`") }
        ));
    }
    lines.extend(prompt.map(str::to_owned));
    Some(lines.join("\n\n"))
}

/// One step of a plan.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Step {
    pub title: String,
    /// `done` or `completed`, `in_progress`, `pending`, `skipped` or `cancelled`, `failed`, or another the CLI may add.
    pub status: String,
}

impl Step {
    fn is_done(&self) -> bool {
        matches!(self.status.as_str(), "done" | "completed")
    }
}

/// The steps of a call that writes the plan down (Agy's `update_steps`, OpenCode's `todowrite`); none of any other tool's.
pub fn steps(name: &str, input: &Value) -> Vec<Step> {
    let (list, title) = match name {
        "update_steps" => ("steps", "title"),
        "todowrite" => ("todos", "content"),
        _ => return Vec::new(),
    };
    let list = input.get(list).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .map(|s| Step {
            title: str_of(s, title).unwrap_or_default().to_owned(),
            status: str_of(s, "status").unwrap_or("pending").to_owned(),
        })
        .filter(|s| !s.title.is_empty())
        .collect()
}

/// The plan as the checklist it reads as: a mark per status, the step under way in bold, one skipped, cancelled or
/// failed saying so.
pub fn checklist(steps: &[Step]) -> String {
    let line = |s: &Step| {
        let mark = match s.status.as_str() {
            _ if s.is_done() => "✓",
            "in_progress" => "▸",
            "skipped" | "cancelled" => "–",
            "failed" => "✗",
            _ => "○",
        };
        let title = if s.status == "in_progress" { format!("**{}**", s.title) } else { s.title.clone() };
        let note =
            if matches!(s.status.as_str(), "skipped" | "cancelled" | "failed") { format!(" *({})*", s.status) } else { String::new() };
        format!("- {mark} {title}{note}")
    };
    steps.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// How a task tool's row reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskRow {
    /// Replaces the call's summary.
    pub header: Option<String>,
    pub status: Option<String>,
    pub chips: Vec<String>,
}

/// `#3 Port the cache`, or `#3` when the session did not create it.
fn task_header(input: &Value, names: &mut Lookup<'_>) -> Option<String> {
    let id = task_id(input)?;
    Some(names.task(&id).map_or_else(|| format!("#{id}"), |subject| format!("#{id} {subject}")))
}

pub fn row(name: &str, input: &Value, result: Option<&str>, names: &mut Lookup<'_>) -> Option<TaskRow> {
    let mut background = |id: Option<&str>| {
        let named = id.and_then(|id| names.background(id));
        let chips = id.filter(|_| named.is_some()).map(str::to_owned).into_iter().collect();
        (named, chips)
    };
    Some(match name {
        "TaskUpdate" => TaskRow {
            header: task_header(input, names),
            status: str_of(input, "status").map(str::to_owned),
            chips: task_ids(input.get("addBlockedBy")).map(|b| format!("blocked by {b}")).into_iter().collect(),
        },
        "TaskGet" => TaskRow { header: task_header(input, names), ..TaskRow::default() },
        "TaskCreate" => TaskRow { chips: result.and_then(created_id).map(|n| format!("#{n}")).into_iter().collect(), ..TaskRow::default() },
        "TaskStop" | "TaskOutput" => {
            let (header, chips) = background(stop_id(input));
            let status = result.filter(|_| name == "TaskOutput").and_then(output_record).and_then(|r| r.status);
            TaskRow { header, status, chips }
        }
        "manage_task" => {
            let (header, chips) = background(str_of(input, "TaskId"));
            TaskRow { header, chips, ..TaskRow::default() }
        }
        "update_steps" | "todowrite" => {
            let steps = steps(name, input);
            if steps.is_empty() {
                return None;
            }
            let done = steps.iter().filter(|s| s.is_done()).count();
            let current = steps.iter().find(|s| s.status == "in_progress").map(|s| s.title.clone());
            TaskRow { header: current, chips: vec![format!("{done}/{} done", steps.len())], ..TaskRow::default() }
        }
        _ => return None,
    })
}

/// The id a shell command's result names when it went to the background: Claude's three wordings, OpenCode's, or Agy's.
pub fn backgrounded(result: &str) -> Option<&str> {
    const OPENINGS: [&str; 3] = [
        "Command running in background with ID: ",
        "Command was manually backgrounded by user with ID: ",
        "Command moved to the background (shell ID: ",
    ];
    let opening = OPENINGS.iter().find_map(|p| result.strip_prefix(p)).or_else(|| {
        let rest = result.strip_prefix("Command did not complete within its ")?;
        let digits = rest.find(|c: char| !c.is_ascii_digit()).filter(|n| *n > 0)?;
        rest[digits..].strip_prefix("s timeout and was moved to the background (ID: ")
    });
    if let Some(rest) = opening {
        let id = word(rest);
        return (!id.is_empty()).then_some(id);
    }
    result.lines().find_map(|l| {
        let rest = l.strip_prefix("The command is still running in the background as ")?;
        let digits = rest.strip_prefix("task-")?.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len() - "task-".len());
        (digits > 0).then(|| &rest[..digits + "task-".len()])
    })
}
