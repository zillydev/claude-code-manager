//! What a tool call does, whichever CLI made it: its kind, the file it names, and the answers a
//! question call got back.

use serde_json::Value;

/// What a call does, the same for every CLI's spelling of the tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Shell,
    Read,
    Edit,
    Write,
    Ask,
    Agent,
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
        }
    }

    pub const ALL: [Op; 6] = [Op::Shell, Op::Read, Op::Edit, Op::Write, Op::Ask, Op::Agent];

    pub fn parse(s: &str) -> Option<Op> {
        Op::ALL.into_iter().find(|o| o.as_str() == s)
    }
}

/// What the tool `name` does: Claude Code's and Antigravity's names, and `!`, the user's own shell command.
pub fn op(name: &str) -> Option<Op> {
    Some(match name {
        "Bash" | "run_command" | "!" => Op::Shell,
        "Read" | "read_file" | "view_file" => Op::Read,
        "Edit" | "MultiEdit" | "NotebookEdit" | "edit_file" | "replace_file_content" | "multi_replace_file_content" => Op::Edit,
        "Write" | "write_file" | "write_to_file" => Op::Write,
        "AskUserQuestion" | "ask_question" => Op::Ask,
        "Agent" | "Task" | "invoke_subagent" => Op::Agent,
        _ => return None,
    })
}

/// The file or directory a call names: Claude Code's `file_path`, `notebook_path` or `path`, Antigravity's `Path`,
/// `TargetFile` or `AbsolutePath`.
pub fn call_path(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path", "path", "Path", "TargetFile", "AbsolutePath"]
        .iter()
        .find_map(|k| input.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()))
}

/// What a question call's result says the user answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answers {
    /// One per question, in order; `None` where the result holds no answer to it.
    pub values: Vec<Option<String>>,
    /// Every question was dismissed: Antigravity answers each `User Skipped`.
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
        assert_eq!(op("ask_question"), Some(Op::Ask));
        assert_eq!(op("invoke_subagent"), Some(Op::Agent));
        assert_eq!(op("Grep"), None);
        assert!(Op::ALL.iter().all(|o| Op::parse(o.as_str()) == Some(*o)));
    }

    #[test]
    fn a_call_names_its_path_in_either_spelling() {
        assert_eq!(call_path(&serde_json::json!({ "file_path": "/a" })), Some("/a"));
        assert_eq!(call_path(&serde_json::json!({ "Path": "/b", "StartLine": 1 })), Some("/b"));
        assert_eq!(call_path(&serde_json::json!({ "TargetFile": "/c" })), Some("/c"));
        assert_eq!(call_path(&serde_json::json!({ "path": "" })), None);
    }
}
