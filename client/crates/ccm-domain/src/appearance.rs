//! Appearance modes: how much of a session's transcript shows. Each mode is one complete set of display levels, one per
//! kind of content; `⌘⇧D` cycles them in `MODES` order, a session keeps the one picked for it (`SessionMeta::mode`) and
//! `settings.appearance.default_mode` names the one the rest show in.

mod keep;
#[cfg(test)]
pub(crate) mod testkit;
#[cfg(test)]
mod tests;

pub use keep::{is_answered_ask, is_ask_tool, is_diff_tool, is_dismissed_ask, is_posted_ask};

/// How tall an open body may grow. `Scroll` is that kind's fixed box (`SCROLL_PX`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Height {
    Scroll,
    /// At most this many lines, with a "show all" toggle.
    Clamp(u32),
    Full,
}

/// Whether a kind of content draws at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Visibility {
    Shown,
    Hidden,
}

/// Whether a collapsible body starts folded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fold {
    Collapsed,
    Open,
}

/// A task notification: dropped, or a folded or open body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskFold {
    Hidden,
    Collapsed,
    Open,
}

/// A compaction's kept summary: dropped, or open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SummaryFold {
    Hidden,
    Open,
}

/// One kind of content: whether it starts shown, and how tall it may be once open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Part<S> {
    pub show: S,
    pub height: Height,
}

/// One preset: a display level for every kind of content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mode {
    pub id: &'static str,
    /// Label in the mode menu and the jump banner.
    pub name: &'static str,
    pub description: &'static str,
    /// The whole tool row; an answered question stays visible either way (`is_answered_ask`).
    pub tool_calls: Visibility,
    /// Non-diff input: a Bash snippet, a question card, JSON.
    pub tool_input: Part<Fold>,
    /// Result text and returned images, or "(no result)".
    pub tool_output: Part<Fold>,
    /// An edit or write tool's input (`is_diff_tool`) and a shell call's file changes.
    pub diffs: Part<Fold>,
    pub task_notifications: Part<TaskFold>,
    pub compaction_summary: Part<SummaryFold>,
    /// `!` shell-mode stdout and stderr.
    pub shell_output: Height,
    /// Summaries of the reasoning: Claude's `· summary` lines (`Block::Narration`) and `∴` lines (summarized
    /// `Block::Thinking`).
    pub narration: Visibility,
    /// A `∴` line: one clipped line, or the whole text.
    pub thinking: Fold,
    pub system_lines: Visibility,
}

/// The fixed box, in logical pixels, each kind scrolls inside under `Height::Scroll`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollPx {
    pub tool_input: u32,
    pub tool_output: u32,
    pub diffs: u32,
    pub task_notifications: u32,
    pub compaction_summary: u32,
    pub shell_output: u32,
}

/// The default fixed boxes.
pub const SCROLL_PX: ScrollPx =
    ScrollPx { tool_input: 300, tool_output: 400, diffs: 300, task_notifications: 400, compaction_summary: 400, shell_output: 400 };

const SCROLL: Height = Height::Scroll;
const FULL: Height = Height::Full;

const fn part<S>(show: S, height: Height) -> Part<S> {
    Part { show, height }
}

const DEFAULT: Mode = Mode {
    id: "default",
    name: "Default",
    description: "Tool calls collapsed",
    tool_calls: Visibility::Shown,
    tool_input: part(Fold::Collapsed, SCROLL),
    tool_output: part(Fold::Collapsed, SCROLL),
    diffs: part(Fold::Collapsed, SCROLL),
    task_notifications: part(TaskFold::Collapsed, SCROLL),
    compaction_summary: part(SummaryFold::Open, FULL),
    shell_output: SCROLL,
    narration: Visibility::Shown,
    thinking: Fold::Collapsed,
    system_lines: Visibility::Shown,
};

/// The five presets, in `⌘⇧D` cycle order.
pub static MODES: [Mode; 5] = [
    DEFAULT,
    Mode {
        id: "conversation",
        name: "Conversation",
        description: "Prose only",
        tool_calls: Visibility::Hidden,
        task_notifications: part(TaskFold::Hidden, SCROLL),
        narration: Visibility::Hidden,
        system_lines: Visibility::Hidden,
        ..DEFAULT
    },
    Mode {
        id: "inputs",
        name: "Inputs",
        description: "Tool inputs open",
        tool_input: part(Fold::Open, SCROLL),
        diffs: part(Fold::Open, SCROLL),
        ..DEFAULT
    },
    Mode {
        id: "truncated",
        name: "Truncated",
        description: "Everything open, clipped to a few lines",
        tool_input: part(Fold::Open, Height::Clamp(12)),
        tool_output: part(Fold::Open, Height::Clamp(15)),
        diffs: part(Fold::Open, Height::Clamp(30)),
        task_notifications: part(TaskFold::Open, Height::Clamp(15)),
        compaction_summary: part(SummaryFold::Open, Height::Clamp(20)),
        shell_output: Height::Clamp(15),
        thinking: Fold::Open,
        ..DEFAULT
    },
    Mode {
        id: "everything",
        name: "Everything",
        description: "Everything open, in full",
        tool_input: part(Fold::Open, FULL),
        tool_output: part(Fold::Open, FULL),
        diffs: part(Fold::Open, FULL),
        task_notifications: part(TaskFold::Open, FULL),
        shell_output: FULL,
        thinking: Fold::Open,
        ..DEFAULT
    },
];

/// The mode a session shows in when neither it nor the settings name one this build knows.
pub fn default_mode() -> &'static Mode {
    &MODES[0]
}

/// The preset named `id`; an unknown id (a hand-edited config, a removed preset) reads as the default.
pub fn by_id(id: &str) -> &'static Mode {
    MODES.iter().find(|m| m.id == id).unwrap_or(&MODES[0])
}

/// The preset after `id` in cycle order, wrapping from the last to the first.
pub fn next(id: &str) -> &'static Mode {
    let at = MODES.iter().position(|m| m.id == id).unwrap_or(0);
    &MODES[(at + 1) % MODES.len()]
}

/// Logical lines in `s`, as find sees the text: its `\n` count + 1.
pub fn line_count(s: &str) -> usize {
    s.matches('\n').count() + 1
}

/// A clamp toggle's label. A clamp cuts wrapped lines, so a count no larger than the clamp would offer less than is
/// already showing; it is left out then.
pub fn clamp_label(lines: usize, clamp_lines: u32, lifted: bool) -> String {
    if lifted {
        "show less".to_owned()
    } else if lines > clamp_lines as usize {
        format!("show all {lines} lines")
    } else {
        "show all".to_owned()
    }
}
