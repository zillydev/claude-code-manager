//! What a tool call does, whichever CLI made it: its kind, the file it names, and the answers a
//! question call got back.

use std::borrow::Cow;

use serde_json::Value;

use super::one_line;
use crate::session::display;

/// What a call does, the same for every CLI's spelling of the tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Shell,
    Read,
    Edit,
    Write,
    Ask,
    Agent,
    Workflow,
    Swarm,
    Message,
}

impl Op {
    pub fn as_str(self) -> &'static str {
        match self {
            Op::Shell => "shell",
            Op::Read => "read",
            Op::Edit => "edit",
            Op::Write => "write",
            Op::Ask => "ask",
            Op::Agent => "agent",
            Op::Workflow => "workflow",
            Op::Swarm => "swarm",
            Op::Message => "message",
        }
    }

    pub const ALL: [Op; 9] = [Op::Shell, Op::Read, Op::Edit, Op::Write, Op::Ask, Op::Agent, Op::Workflow, Op::Swarm, Op::Message];

    pub fn parse(s: &str) -> Option<Op> {
        Op::ALL.into_iter().find(|o| o.as_str() == s)
    }
}

/// What the tool `name` does, by each CLI's own names, and `!`, the user's own shell command.
/// A call's own [`super::Call::op`] also reads its input.
pub fn op(name: &str) -> Option<Op> {
    Some(match name {
        "Bash" | "run_command" | "exec_command" | "shell" | "!" => Op::Shell,
        "Read" | "read_file" | "view_file" | "view_image" | "read" => Op::Read,
        "Edit" | "MultiEdit" | "NotebookEdit" | "edit_file" | "replace_file_content" | "multi_replace_file_content" | "apply_patch" | "edit"
        | "patch" => Op::Edit,
        "Write" | "write_file" | "write_to_file" | "write" => Op::Write,
        "AskUserQuestion" | "ask_question" | "question" | "request_user_input" | "request_user_input_async" => Op::Ask,
        "Agent" | "Task" | "invoke_subagent" | "spawn_agent" | "subagent" | WORKFLOW_AGENT => Op::Agent,
        "Workflow" | "run_workflow" => Op::Workflow,
        "swarm" | "swarm_wait" | "manage_subagents" => Op::Swarm,
        "SendMessage" | "send_message" | "post_message" | "read_board" => Op::Message,
        _ => return None,
    })
}

impl super::Call {
    /// Process status in the provider header. A command's own output can quote another command's status.
    pub fn shell_exit(&self) -> Option<i64> {
        let text = &self.result.as_ref()?.text;
        match self.name.as_str() {
            "run_command" => {
                let header = if text.starts_with("The tool's output was truncated due to being too long.") {
                    text.split_once("\n\nHere is a preview with the middle of the output truncated:\n")?.1
                } else {
                    text
                };
                let mut lines = crate::store::agy::strip_step_timestamps(header).lines();
                let mut line = lines.next()?;
                if line.starts_with("Duration: ") {
                    line = lines.next()?;
                }
                line.strip_prefix("Command exited with code ")?.strip_suffix('.')?.parse().ok()
            }
            "Bash" if self.result.as_ref()?.is_error => text.lines().next()?.strip_prefix("Exit code ")?.parse().ok(),
            _ => None,
        }
    }

    pub fn failed(&self) -> bool {
        self.result.as_ref().is_some_and(|r| r.is_error) || self.shell_exit().is_some_and(|code| code != 0)
    }

    /// Each file a file tool's call read or changed, and how; an OpenCode `patch` can name several.
    pub fn files(&self) -> Vec<(Op, &str)> {
        let patched: Vec<_> = patched(&self.input).collect();
        if !patched.is_empty() {
            return patched;
        }
        let op = self.op().filter(|o| matches!(o, Op::Read | Op::Edit | Op::Write));
        op.zip(call_path(&self.input)).into_iter().collect()
    }

    /// What the call does: its tool's [`op`], except that Codex's `apply_patch` writes the file it adds.
    pub fn op(&self) -> Option<Op> {
        match self.name.as_str() {
            "apply_patch" if self.input.get("kind").and_then(Value::as_str) == Some("add") => Some(Op::Write),
            name => op(name),
        }
    }
}

/// The file or directory a call names: Claude Code's `file_path`, `notebook_path` or `path`, Antigravity's `Path`,
/// `TargetFile` or `AbsolutePath`, or the first file of an OpenCode `patch`.
pub fn call_path(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path", "path", "Path", "TargetFile", "AbsolutePath"]
        .iter()
        .find_map(|k| input.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()))
        .or_else(|| patched(input).next().map(|(_, path)| path))
}

/// The files the text of an OpenCode `patch` names, in order.
fn patched(input: &Value) -> impl Iterator<Item = (Op, &str)> {
    let text = input.get("patchText").and_then(Value::as_str).unwrap_or_default();
    text.lines().filter_map(|line| {
        let (what, path) = line.strip_prefix("*** ")?.split_once(" File: ")?;
        Some((if what == "Add" { Op::Write } else { Op::Edit }, path))
    })
}

/// The text a tool call is searched and shown by: its command, its file and contents, or its arguments one per line.
pub fn input_text(name: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
    let edit = |path: &str, old: &str, new: &str| format!("{}\n--- old\n{}\n+++ new\n{}", s(path), s(old), s(new));
    let write = |path: &str, content: &str| format!("{}\n{}", s(path), s(content));
    match name {
        "Bash" | "shell" | "!" => s("command").to_string(),
        "run_command" => s("CommandLine").to_string(),
        "exec_command" => s("cmd").to_string(),
        "apply_patch" => format!("{}\n{}", s("path"), s("unified_diff")),
        "patch" => s("patchText").to_string(),
        "task" => s("summary").to_string(),
        WORKFLOW_AGENT => s("prompt").to_string(),
        "Edit" => edit("file_path", "old_string", "new_string"),
        "edit" => edit("path", "oldString", "newString"),
        "edit_file" => edit("Path", "Target", "Replacement"),
        "replace_file_content" => edit("TargetFile", "TargetContent", "ReplacementContent"),
        "multi_replace_file_content" => {
            let chunk = |c: &Value| {
                let part = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default();
                format!("\n--- old\n{}\n+++ new\n{}", part("TargetContent"), part("ReplacementContent"))
            };
            let chunks: String = input.get("ReplacementChunks").and_then(Value::as_array).into_iter().flatten().map(chunk).collect();
            format!("{}{chunks}", s("TargetFile"))
        }
        "Write" => write("file_path", "content"),
        "write" => write("path", "content"),
        "write_file" => write("Path", "Content"),
        "write_to_file" => write("TargetFile", "CodeContent"),
        _ => match input {
            Value::Object(map) if map.len() == 1 => match map.values().next() {
                Some(Value::String(v)) => v.clone(),
                Some(v) => v.to_string(),
                None => String::new(),
            },
            Value::Object(map) => map
                .iter()
                .map(|(k, v)| match v {
                    Value::String(v) if v.contains('\n') => format!("{k}:\n{v}"),
                    Value::String(v) => format!("{k}: {v}"),
                    v => format!("{k}: {v}"),
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Null => String::new(),
            v => v.to_string(),
        },
    }
}

/// Codex's calls to its agents, other than `spawn_agent`, whose arguments are a few scalars.
const CODEX_AGENT_CALLS: &[&str] = &["wait_agent", "list_agents", "interrupt_agent", "followup_task"];

/// One line naming what a call did.
pub fn call_summary(name: &str, input: &Value) -> String {
    match name {
        "Bash" | "!" | "task" | "run_command" | "exec_command" | "shell" => one_line(&input_text(name, input).replace('\n', " ⏎ "), 200),
        WORKFLOW_AGENT => workflow_agent_summary(input),
        "spawn_agent" => input.get("task_name").and_then(Value::as_str).unwrap_or_default().to_owned(),
        _ if CODEX_AGENT_CALLS.contains(&name) => match input {
            Value::Object(map) => {
                let pairs = map.iter().map(|(k, v)| format!("{k}: {}", v.as_str().map_or_else(|| v.to_string(), str::to_string)));
                one_line(&pairs.collect::<Vec<_>>().join(" · "), 200)
            }
            _ => display::tool_input_summary(name, input),
        },
        _ => display::tool_input_summary(name, input),
    }
}

/// The tool name a workflow document gives each of its agents' calls.
pub const WORKFLOW_AGENT: &str = "workflow_agent";

/// `<label> [<agentId first 8> · <model> · <n> calls · <secs>s]`, leaving out what the run did not record.
fn workflow_agent_summary(input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let n = |k: &str| input.get(k).and_then(Value::as_u64);
    let facts: Vec<String> = [
        s("agentId").map(|id| id.chars().take(8).collect()),
        s("model").map(str::to_string),
        n("toolCalls").map(|c| format!("{c} calls")),
        n("durationMs").map(|ms| format!("{}s", (ms + 500) / 1000)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let label = s("label").unwrap_or("agent");
    if facts.is_empty() {
        label.to_string()
    } else {
        format!("{label} [{}]", facts.join(" · "))
    }
}

/// What a question call's result says the user answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answers {
    /// One per question, in order; `None` where the result holds no answer to it.
    pub values: Vec<Option<String>>,
    /// Every question was dismissed: Antigravity answers each `User Skipped`, Codex none.
    pub skipped: bool,
}

const SKIPPED: &str = "User Skipped";

/// The answers in a question call's result, as the question card's `parseAnswers` reads them: Claude Code's
/// `"<question>"="<value>"` pairs, else Antigravity's `A<n>:` lines. Unparsed, it answers nothing.
pub fn answers(result: &str, questions: &[&str]) -> Answers {
    let mut values: Vec<Option<String>> = vec![None; questions.len()];
    let mut found: Vec<(usize, usize)> =
        questions.iter().enumerate().filter_map(|(i, q)| Some((result.find(&format!("\"{q}\"="))?, i))).collect();
    found.sort();
    for (j, &(at, i)) in found.iter().enumerate() {
        let start = at + questions[i].len() + 3;
        // ", " precedes the next pair; the last value runs into the closing sentence.
        let raw = match found.get(j + 1) {
            Some(&(next, _)) => result.get(start..next.saturating_sub(2)).unwrap_or_default(),
            None => before_closer(&result[start..]),
        };
        values[i] = quoted_value(raw);
    }
    if !found.is_empty() {
        return Answers { values, skipped: false };
    }
    let numbered = numbered(result);
    for (n, value) in &numbered {
        if let Some(slot) = n.checked_sub(1).and_then(|i| values.get_mut(i)) {
            if !value.is_empty() && value != SKIPPED {
                *slot = Some(value.clone());
            }
        }
    }
    Answers { values, skipped: !numbered.is_empty() && numbered.iter().all(|(_, v)| v == SKIPPED) }
}

/// What one entry of a question call's `questions` asks: its `question`, or Codex's `title` where the turn does not wait.
pub fn question_text(q: &Value) -> &str {
    ["question", "title"].iter().find_map(|k| q.get(*k)?.as_str()).unwrap_or_default()
}

/// A question call's answers, read against its input's questions; `None` for any other call or one with no result.
pub fn call_answers(c: &super::Call) -> Option<Answers> {
    let result = c.result.as_ref().filter(|_| c.op() == Some(Op::Ask))?;
    let questions: Vec<&Value> = c.input.get("questions").and_then(Value::as_array).into_iter().flatten().collect();
    let by_id = codex_answers(&result.text, &questions);
    Some(by_id.unwrap_or_else(|| answers(&result.text, &questions.into_iter().map(question_text).collect::<Vec<_>>())))
}

/// What Codex puts before the words typed beside an option.
const USER_NOTE: &str = "user_note: ";

/// Codex's answers, `{"answers":{"<question id>":{"answers":[…]}}}`; `None` for any other result.
fn codex_answers(result: &str, questions: &[&Value]) -> Option<Answers> {
    let result: Value = serde_json::from_str(result).ok()?;
    let by_id = result.get("answers")?.as_object()?;
    let said = |q: &&Value| {
        let list = by_id.get(q.get("id")?.as_str()?)?.get("answers")?.as_array()?;
        let list: Vec<&str> = list.iter().filter_map(Value::as_str).map(|a| a.strip_prefix(USER_NOTE).unwrap_or(a)).collect();
        Some(list.join(", ")).filter(|a| !a.is_empty())
    };
    let empty = |v: &Value| v.get("answers").and_then(Value::as_array).is_some_and(Vec::is_empty);
    Some(Answers { values: questions.iter().map(said).collect(), skipped: by_id.values().all(empty) })
}

/// What the user said to a question call: Codex's answers as Claude Code words them, any other tool's result as it is.
/// `None` for a call that failed, whose result says why; a Codex rollout marks none, so there a result without answers.
pub fn answer_text(c: &super::Call) -> Option<Cow<'_, str>> {
    let result = c.result.as_ref().filter(|r| !r.is_error)?;
    let questions: Vec<&Value> = c.input.get("questions").and_then(Value::as_array).into_iter().flatten().collect();
    let Some(said) = codex_answers(&result.text, &questions) else {
        return (c.name != "request_user_input").then_some(Cow::Borrowed(&result.text));
    };
    if said.skipped {
        return Some(Cow::Borrowed("Dismissed without an answer"));
    }
    if said.values.iter().all(Option::is_none) {
        return Some(Cow::Borrowed(&result.text));
    }
    let pairs = questions.iter().zip(&said.values).filter_map(|(q, a)| Some(format!("\"{}\"=\"{}\"", question_text(q), a.as_ref()?)));
    Some(Cow::Owned(pairs.collect::<Vec<_>>().join(", ")))
}

/// Antigravity's answers: each `A<n>:` line opens the nth question's answer, which runs to the next one.
fn numbered(result: &str) -> Vec<(usize, String)> {
    let mut heads: Vec<(usize, usize, usize)> = Vec::new();
    let mut offset = 0usize;
    for line in result.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix('A') {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 && rest[digits..].starts_with(':') {
                let after = &rest[digits + 1..];
                let pad = after.len() - after.trim_start_matches([' ', '\t']).len();
                if let Ok(n) = rest[..digits].parse() {
                    heads.push((n, offset, offset + 1 + digits + 1 + pad));
                }
            }
        }
        offset += line.len();
    }
    heads
        .iter()
        .enumerate()
        .map(|(i, &(n, _, body))| {
            let end = heads.get(i + 1).map_or(result.len(), |h| h.1);
            (n, result[body..end].trim().to_string())
        })
        .collect()
}

fn before_closer(s: &str) -> &str {
    [". You can now continue", ". Read the answers carefully"].iter().filter_map(|c| s.find(c)).min().map_or(s, |at| &s[..at])
}

/// One quoted value: a single pick, several comma-joined, a pick with a preview, or typed notes.
fn quoted_value(raw: &str) -> Option<String> {
    if let Some(label) = raw.strip_prefix('"').and_then(|r| r.split_once("\" selected preview:")).map(|(l, _)| l) {
        if !label.is_empty() {
            return Some(label.to_string());
        }
    }
    let mut raw = raw;
    // Unknown closing wording: a quoted value still ends at its last quote.
    if raw.starts_with('"') && !raw.ends_with('"') {
        raw = &raw[..raw.rfind('"').map_or(0, |i| i + 1)];
    }
    if raw.len() >= 4 && raw.starts_with("\"\"") && raw.ends_with("\"\"") {
        return Some(raw[2..raw.len() - 2].split("\", \"").collect::<Vec<_>>().join(", "));
    }
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        return Some(raw[1..raw.len() - 1].to_string());
    }
    let notes = raw.strip_prefix("(no option selected)")?.trim_start().strip_prefix("notes:")?.trim();
    (!notes.is_empty()).then(|| notes.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases the app's question card is tested on (`askQuestion.test.ts` reads the same file).
    const CASES: &str = include_str!("ask_answers.json");

    #[test]
    fn answers_read_as_the_question_card_reads_them() {
        let cases: Vec<Value> = serde_json::from_str(CASES).unwrap();
        assert!(cases.len() >= 8);
        for case in &cases {
            let questions: Vec<&str> = case["questions"].as_array().unwrap().iter().map(|q| q.as_str().unwrap()).collect();
            let want: Vec<Option<String>> =
                case["answers"].as_array().unwrap().iter().map(|a| a.as_str().map(str::to_string)).collect();
            let got = answers(case["result"].as_str().unwrap(), &questions);
            assert_eq!(got.values, want, "{}", case["name"]);
            assert_eq!(got.skipped, case["skipped"].as_bool().unwrap_or(false), "{}", case["name"]);
        }
    }

    #[test]
    fn every_tool_name_has_one_op() {
        assert_eq!(op("Bash"), op("run_command"));
        assert_eq!(op("Read").map(Op::as_str), Some("read"));
        assert_eq!(op("view_file"), Some(Op::Read));
        assert_eq!(op("multi_replace_file_content"), Some(Op::Edit));
        assert_eq!([op("ask_question"), op("request_user_input")], [Some(Op::Ask); 2]);
        assert_eq!([op("invoke_subagent"), op(WORKFLOW_AGENT)], [Some(Op::Agent); 2]);
        assert_eq!(op("run_workflow"), op("Workflow"));
        assert_eq!(op("Workflow").map(Op::as_str), Some("workflow"));
        assert_eq!([op("swarm"), op("swarm_wait"), op("manage_subagents")], [Some(Op::Swarm); 3]);
        assert_eq!([op("SendMessage"), op("send_message"), op("post_message"), op("read_board")], [Some(Op::Message); 4]);
        assert_eq!([op("exec_command"), op("view_image"), op("spawn_agent"), op("web__run"), op("wait_agent")], [
            Some(Op::Shell),
            Some(Op::Read),
            Some(Op::Agent),
            None,
            None
        ]);
        let opencode = ["shell", "read", "edit", "patch", "write", "question", "subagent", "execute"].map(op);
        assert_eq!(opencode, [Some(Op::Shell), Some(Op::Read), Some(Op::Edit), Some(Op::Edit), Some(Op::Write), Some(Op::Ask), Some(Op::Agent), None]);
        assert_eq!(op("Grep"), None);
        assert!(Op::ALL.iter().all(|o| Op::parse(o.as_str()) == Some(*o)));
    }

    #[test]
    fn codex_answers_read_by_question_id_with_a_typed_note_beside_the_option() {
        let input = serde_json::json!({ "questions": [{ "id": "b", "question": "Where?" }, { "id": "a", "question": "Which?" }] });
        let call = |result: &str| super::super::Call {
            k: 1,
            id: "c".into(),
            name: "request_user_input".into(),
            input: input.clone(),
            result: Some(super::super::CallResult { text: result.into(), is_error: false, images: 0 }),
        };
        let one = call(r#"{"answers":{"a":{"answers":["Rust","user_note: 2024 edition"]}}}"#);
        let said = call_answers(&one).unwrap();
        assert_eq!((said.values, said.skipped), (vec![None, Some("Rust, 2024 edition".to_string())], false));
        assert_eq!(answer_text(&one).as_deref(), Some(r#""Which?"="Rust, 2024 edition""#));
        for none in [r#"{"answers":{}}"#, r#"{"answers":{"a":{"answers":[]}}}"#] {
            assert!(call_answers(&call(none)).unwrap().skipped, "{none}");
            assert_eq!(answer_text(&call(none)).as_deref(), Some("Dismissed without an answer"));
        }
        let other = r#"{"answers":{"z":{"answers":["Rust"]}}}"#;
        assert!(!call_answers(&call(other)).unwrap().skipped, "an answer to no question it asked is no dismissal");
        assert_eq!(answer_text(&call(other)).as_deref(), Some(other));
        let failed = call("request_user_input is unavailable in Default mode");
        assert_eq!(call_answers(&failed).unwrap(), Answers { values: vec![None, None], skipped: false });
        assert_eq!(answer_text(&failed), None, "the CLI's words, not the user's");
    }

    #[test]
    fn a_question_call_that_failed_holds_no_answer_whichever_cli_made_it() {
        for name in ["AskUserQuestion", "ask_question", "question", "request_user_input"] {
            let call = |text: &str, is_error: bool| super::super::Call {
                k: 1,
                id: "c".into(),
                name: name.into(),
                input: serde_json::json!({ "questions": [{ "id": "a", "question": "Which?" }] }),
                result: Some(super::super::CallResult { text: text.into(), is_error, images: 0 }),
            };
            let said = r#"{"answers":{"a":{"answers":["Rust"]}}}"#;
            assert_eq!(answer_text(&call(said, false)).as_deref(), Some(r#""Which?"="Rust""#), "{name}");
            for failed in ["The user dismissed this question", said] {
                assert_eq!(answer_text(&call(failed, true)), None, "{name}: {failed}");
            }
        }
    }

    #[test]
    fn codex_apply_patch_writes_the_file_it_adds_and_edits_any_other() {
        let patch = |kind: &str| super::super::Call {
            k: 1,
            id: "c".into(),
            name: "apply_patch".into(),
            input: serde_json::json!({ "path": "/a", "kind": kind, "unified_diff": "" }),
            result: None,
        };
        assert_eq!([patch("add").op(), patch("update").op(), patch("delete").op()], [Some(Op::Write), Some(Op::Edit), Some(Op::Edit)]);
    }

    #[test]
    fn an_opencode_patch_touches_every_file_it_names() {
        let call = |name: &str, input: Value| super::super::Call { k: 1, id: "c".into(), name: name.into(), input, result: None };
        let text = "*** Begin Patch\n*** Add File: new.txt\n+*** Add File: quoted.txt\n*** Update File: a.txt\n@@\n-a\n+b\n*** Delete File: gone.txt\n*** End Patch";
        let patch = call("patch", serde_json::json!({ "patchText": text }));
        assert_eq!(patch.files(), [(Op::Write, "new.txt"), (Op::Edit, "a.txt"), (Op::Edit, "gone.txt")]);
        assert_eq!(call_path(&patch.input), Some("new.txt"));
        assert_eq!(input_text("patch", &patch.input), text);
        assert_eq!(call("read", serde_json::json!({ "path": "a.txt" })).files(), [(Op::Read, "a.txt")]);
        assert_eq!(call("grep", serde_json::json!({ "path": "src" })).files(), [], "naming a folder touches no file");
        assert_eq!(call("patch", serde_json::json!({ "patchText": "?" })).files(), []);
    }

    #[test]
    fn an_opencode_call_is_searched_by_what_it_ran_or_wrote() {
        let text = |name: &str, input: Value| input_text(name, &input);
        assert_eq!(text("shell", serde_json::json!({ "command": "ls", "description": "List" })), "ls");
        assert_eq!(text("edit", serde_json::json!({ "path": "a", "oldString": "x", "newString": "y" })), "a\n--- old\nx\n+++ new\ny");
        assert_eq!(text("write", serde_json::json!({ "path": "a", "content": "x" })), "a\nx");
        assert_eq!(call_summary("shell", &serde_json::json!({ "command": "a\nb", "description": "Both" })), "a ⏎ b");
    }

    #[test]
    fn a_call_names_its_path_in_either_spelling() {
        assert_eq!(call_path(&serde_json::json!({ "file_path": "/a" })), Some("/a"));
        assert_eq!(call_path(&serde_json::json!({ "Path": "/b", "StartLine": 1 })), Some("/b"));
        assert_eq!(call_path(&serde_json::json!({ "TargetFile": "/c" })), Some("/c"));
        assert_eq!(call_path(&serde_json::json!({ "path": "" })), None);
    }
}
