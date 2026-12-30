use std::collections::HashSet;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use uuid::Uuid;

use super::super::{StepKind, StepLine};
use super::Loaded;

/// One `[Message]` of a system step.
pub(super) struct Notice<'a> {
    pub(super) timestamp: Option<DateTime<Utc>>,
    pub(super) sender: &'a str,
    pub(super) body: &'a str,
}

/// A system step's text, out of the wrapper `agy` writes around it.
pub fn system_body(content: &str) -> &str {
    // The body sits between two lines that are the tag alone; the sentence above them names it too.
    const OPEN: &str = "\n<SYSTEM_MESSAGE>\n";
    let inner = match (content.find(OPEN), content.rfind("\n</SYSTEM_MESSAGE>")) {
        // An empty body's closing line starts on the newline that ends the opening one.
        (Some(open), Some(close)) if open + OPEN.len() <= close => &content[open + OPEN.len()..close],
        (Some(_), Some(_)) => "",
        _ => {
            let bare = content.trim();
            let bare = bare.strip_prefix("<SYSTEM_MESSAGE>").unwrap_or(bare);
            bare.strip_suffix("</SYSTEM_MESSAGE>").unwrap_or(bare)
        }
    };
    inner.trim()
}

/// The event and text of what a hook injected, when the system step `line` holds that.
pub fn hook_injection(line: &StepLine) -> Option<(&str, &str)> {
    if line.source != "SYSTEM_SDK" {
        return None;
    }
    let said = system_body(&line.content).strip_prefix("The following system message was injected by a ")?;
    said.split_once(" hook:").map(|(event, text)| (event, text.trim()))
}

/// The messages a system step delivers. A step with none is a reminder to the model.
pub(super) fn notices(content: &str) -> Vec<Notice<'_>> {
    static HEADER: OnceLock<Option<Regex>> = OnceLock::new();
    let header =
        HEADER.get_or_init(|| Regex::new(r"(?m)^\[Message\]\s+timestamp=(\S+)\s+sender=(\S+)\s+priority=(\S+)\s+content=").ok()).as_ref();
    let inner = system_body(content);
    let heads: Vec<regex::Captures<'_>> = header.into_iter().flat_map(|re| re.captures_iter(inner)).collect();
    let starts = heads.iter().skip(1).map(|next| next.get_match().start()).chain([inner.len()]);
    heads
        .iter()
        .zip(starts)
        .map(|(c, end)| Notice {
            timestamp: c.get(1).and_then(|t| t.as_str().parse().ok()),
            sender: c.get(2).map_or("", |s| s.as_str()),
            body: inner[c.get_match().end()..end].trim(),
        })
        .collect()
}

/// The conversation a spawn call's result names.
pub fn spawned_conversation(result: &str) -> Option<&str> {
    result.split(|c: char| !(c.is_ascii_hexdigit() || c == '-')).find(|t| t.len() == 36 && Uuid::parse_str(t).is_ok())
}

/// The result steps of commands that went on in the background: those a task notice names.
pub fn backgrounded(loaded: &Loaded) -> HashSet<u64> {
    let systems = loaded.lines.iter().filter(|l| l.step_kind() == StepKind::SystemMessage);
    systems.flat_map(|l| notices(&l.content).into_iter().filter_map(|n| task_step(n.sender))).collect()
}

/// The step a `<conversation>/task-<N>` sender names: the backgrounded command's result step.
pub(super) fn task_step(sender: &str) -> Option<u64> {
    sender.rsplit_once("/task-")?.1.parse().ok()
}

/// Whether a background task's notice reports failure: a nonzero exit code.
pub(super) fn task_failed(body: &str) -> bool {
    static EXIT: OnceLock<Option<Regex>> = OnceLock::new();
    let exit = EXIT.get_or_init(|| Regex::new(r"(?i)exit(?:ed)?(?:\s+with)?\s+(?:code|status)\s*[:=]?\s*(-?\d+)").ok()).as_ref();
    exit.and_then(|re| re.captures(body)).and_then(|c| c[1].parse::<i64>().ok()).is_some_and(|code| code != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_background_task_marks_its_command() {
        assert!(task_failed("Command finished with exit code 2."));
        assert!(task_failed("Process exited with status: 137"));
        assert!(!task_failed("Command finished with exit code 0."));
        assert!(!task_failed("done"));
        assert_eq!(task_step("f0abcd19-caa0-43bf-b141-b3187605af88/task-12"), Some(12));
        assert_eq!(task_step("f0abcd19-caa0-43bf-b141-b3187605af88"), None);
    }

    #[test]
    fn a_system_step_is_read_whatever_wraps_its_messages() {
        let message = "[Message] timestamp=2026-11-24T10:43:00Z sender=abc priority=MESSAGE_PRIORITY_HIGH content=report";
        let read = |content: &str| notices(content).iter().map(|n| (n.sender.to_string(), n.body.to_string())).collect::<Vec<_>>();
        let one = vec![("abc".to_string(), "report".to_string())];
        assert_eq!(read(&format!("Preamble naming <SYSTEM_MESSAGE>.\n\n<SYSTEM_MESSAGE>\n{message}\n</SYSTEM_MESSAGE>")), one);
        assert_eq!(read(&format!("<SYSTEM_MESSAGE>\n{message}\n</SYSTEM_MESSAGE>")), one, "no sentence above the tag");
        assert_eq!(read(message), one, "no wrapper at all");
        assert!(read("Preamble.\n\n<SYSTEM_MESSAGE>\n</SYSTEM_MESSAGE>").is_empty(), "an empty body");
        assert_eq!(system_body("Preamble.\n\n<SYSTEM_MESSAGE>\n</SYSTEM_MESSAGE>"), "");
        assert!(read("Reminder: work efficiently.").is_empty());
        assert_eq!(system_body("Preamble.\n\n<SYSTEM_MESSAGE>\nReminder: work efficiently.\n</SYSTEM_MESSAGE>"), "Reminder: work efficiently.");
    }
}
