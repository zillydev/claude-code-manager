//! Which turns and blocks a mode draws.

use super::{Fold, Mode, Part, SummaryFold, TaskFold, Visibility};
use crate::backend::transcript::{Block, ToolResult, Turn, TurnKind};

/// The tool that asks the user a question, as each CLI names it.
pub fn is_ask_tool(name: &str) -> bool {
    matches!(name, "AskUserQuestion" | "ask_question" | "question" | "request_user_input") || is_posted_ask(name)
}

/// Codex's question that its turn does not wait on: its result says only that it was shown, and a later prompt answers it.
pub fn is_posted_ask(name: &str) -> bool {
    name == "request_user_input_async"
}

/// Tools whose input draws as a diff, so `Mode::diffs` governs it instead of `Mode::tool_input`.
pub fn is_diff_tool(name: &str) -> bool {
    matches!(
        name,
        "Edit"
            | "Update"
            | "Write"
            | "NotebookEdit"
            | "MultiEdit"
            | "edit_file"
            | "replace_file_content"
            | "write_file"
            | "write_to_file"
            | "multi_replace_file_content"
            | "edit"
            | "write"
            | "patch"
    )
}

/// Whether a question's `result` says that the user closed it unanswered, as Claude and OpenCode word it.
pub fn is_dismissed_ask(result: &str) -> bool {
    ["The user doesn't want to proceed with this tool use", "The user dismissed "].iter().any(|says| result.starts_with(says))
}

/// A question call whose result records the user's side: answers (`"<question>"="<value>"` from Claude and OpenCode,
/// `A1: …` from Agy, `{"answers":{…}}` from Codex), "Chat about this", or a dismissal. It draws as the user's answer, so it stays when tool calls are
/// hidden.
pub fn is_answered_ask(name: &str, result: Option<&ToolResult>) -> bool {
    let Some(text) = result.map(|r| r.text.as_str()).filter(|_| is_ask_tool(name)) else { return false };
    let numbered = numbered_answers(text);
    // Agy answers a dismissed card `User Skipped` throughout; an empty answer alone records nothing.
    let agy =
        numbered.iter().any(|a| !a.is_empty() && *a != AGY_SKIPPED) || (!numbered.is_empty() && numbered.iter().all(|a| *a == AGY_SKIPPED));
    let codex = name == "request_user_input" && text.starts_with("{\"answers\":{");
    text.contains("\"=") || agy || codex || text.contains("The user wants to clarify these questions") || is_dismissed_ask(text)
}

const AGY_SKIPPED: &str = "User Skipped";

/// Agy's answers: each line opening `A<n>:` starts the nth answer, which runs to the next such line; trimmed.
fn numbered_answers(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let head =
            line.strip_prefix('A').and_then(|r| r.split_once(':')).filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        match (head, out.last_mut()) {
            (Some((_, value)), _) => out.push(value.to_owned()),
            (None, Some(last)) => {
                last.push('\n');
                last.push_str(line);
            }
            (None, None) => {}
        }
    }
    out.iter().map(|a| a.trim().to_owned()).collect()
}

impl Mode {
    /// Whether this mode can drop any turn at all.
    pub fn hides_kinds(&self) -> bool {
        self.system_lines == Visibility::Hidden
            || self.task_notifications.show == TaskFold::Hidden
            || self.compaction_summary.show == SummaryFold::Hidden
            || self.narration == Visibility::Hidden
            || self.tool_calls == Visibility::Hidden
    }

    /// Whether a block draws: `None` for real thinking, which never draws in any mode.
    pub fn block_shown(&self, block: &Block) -> Option<bool> {
        match block {
            Block::Text { .. } => Some(true),
            Block::Narration { .. } | Block::Thinking { summarized: true, .. } => Some(self.narration == Visibility::Shown),
            Block::ToolCall { name, result, .. } => Some(self.tool_call_shown(name, result.as_ref())),
            Block::Thinking { summarized: false, .. } => None,
        }
    }

    /// A tool row draws when tool calls are shown; an answered question and one Codex posted always do.
    pub fn tool_call_shown(&self, name: &str, result: Option<&ToolResult>) -> bool {
        self.tool_calls == Visibility::Shown || is_posted_ask(name) || is_answered_ask(name, result)
    }

    /// Whether `turn` stays in the list. An interrupt line always does; an assistant turn stays when the mode hides
    /// none of its blocks (a reply of real thinking alone renders as in the default) or shows at least one.
    pub fn keep_turn(&self, turn: &Turn) -> bool {
        match &turn.kind {
            TurnKind::System { .. } => self.system_lines == Visibility::Shown,
            TurnKind::TaskNotification { .. } => self.task_notifications.show != TaskFold::Hidden,
            TurnKind::Compaction { .. } => self.compaction_summary.show != SummaryFold::Hidden,
            TurnKind::Interrupted => true,
            TurnKind::Assistant { blocks, .. } => {
                let shown: Vec<Option<bool>> = blocks.iter().map(|b| self.block_shown(b)).collect();
                !shown.contains(&Some(false)) || shown.contains(&Some(true))
            }
            TurnKind::User { .. }
            | TurnKind::Command { .. }
            | TurnKind::Bash { .. }
            | TurnKind::PeerMessage { .. }
            | TurnKind::ApiError { .. } => true,
        }
    }

    /// The indexes into `turns` this mode keeps, in order.
    pub fn kept(&self, turns: &[Turn]) -> Vec<usize> {
        let hides = self.hides_kinds();
        (0..turns.len()).filter(|&i| !hides || self.keep_turn(&turns[i])).collect()
    }

    /// The turns a window renders in this mode, borrowed from `turns` in order.
    pub fn apply<'a>(&self, turns: &'a [Turn]) -> Vec<&'a Turn> {
        self.kept(turns).into_iter().map(|i| &turns[i]).collect()
    }

    /// Whether a kept turn draws anything: a reply whose blocks all draw nothing (real thinking alone, or a call a
    /// pending request card stands in for, per `waiting`) has no header until one does.
    pub fn turn_draws(&self, turn: &Turn, waiting: impl Fn(&str) -> bool) -> bool {
        let TurnKind::Assistant { blocks, .. } = &turn.kind else { return true };
        blocks.iter().any(|b| {
            let waits = matches!(b, Block::ToolCall { id, result: None, .. } if waiting(id));
            !waits && self.block_shown(b) == Some(true)
        })
    }

    /// The knob governing a tool call's input: diffs for an edit or write, else `tool_input`.
    pub fn input_part(&self, tool_name: &str) -> Part<Fold> {
        if is_diff_tool(tool_name) { self.diffs } else { self.tool_input }
    }
}
