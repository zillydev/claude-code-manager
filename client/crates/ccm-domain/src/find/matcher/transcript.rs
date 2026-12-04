//! Find across a transcript: every searchable text field of every turn, addressed by segment id and ordered as the
//! transcript draws them.

use std::cmp::Ordering;

use super::{MAX_SPANS, Matcher, Span};
use crate::backend::transcript::{Block, Turn, TurnKind};

/// A searchable text field of a turn, or of one block of an assistant turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SegField {
    UserText,
    AssistantText,
    Thinking,
    Narration,
    /// A slash command or a `!` shell command.
    Command,
    CommandOutput,
    /// What a `!` shell command wrote to stderr.
    Stderr,
    System,
    TaskSummary,
    /// A task notification's result.
    TaskText,
    ApiError,
    /// A compaction's kept summary.
    Summary,
    ToolName,
    ToolSummary,
    ToolInput,
    ToolResult,
    PeerFrom,
    PeerBody,
}

const FIELDS: [SegField; 18] = [
    SegField::UserText,
    SegField::AssistantText,
    SegField::Thinking,
    SegField::Narration,
    SegField::Command,
    SegField::CommandOutput,
    SegField::Stderr,
    SegField::System,
    SegField::TaskSummary,
    SegField::TaskText,
    SegField::ApiError,
    SegField::Summary,
    SegField::ToolName,
    SegField::ToolSummary,
    SegField::ToolInput,
    SegField::ToolResult,
    SegField::PeerFrom,
    SegField::PeerBody,
];

impl SegField {
    /// The field's name in a segment id.
    pub fn as_str(self) -> &'static str {
        match self {
            SegField::UserText => "user-text",
            SegField::AssistantText => "assistant-text",
            SegField::Thinking => "thinking",
            SegField::Narration => "narration",
            SegField::Command => "command",
            SegField::CommandOutput => "command-output",
            SegField::Stderr => "stderr",
            SegField::System => "system",
            SegField::TaskSummary => "task-summary",
            SegField::TaskText => "task-text",
            SegField::ApiError => "api-error",
            SegField::Summary => "summary",
            SegField::ToolName => "tool-name",
            SegField::ToolSummary => "tool-summary",
            SegField::ToolInput => "tool-input",
            SegField::ToolResult => "tool-result",
            SegField::PeerFrom => "peer-from",
            SegField::PeerBody => "peer-body",
        }
    }

    /// The field named `name` in a segment id.
    pub fn parse(name: &str) -> Option<SegField> {
        FIELDS.into_iter().find(|f| f.as_str() == name)
    }

    /// Top-to-bottom position within its turn or block: a tool call draws name, summary, input, then result; a
    /// command its output (then stderr) below it; a task its summary above the result; a peer message its sender
    /// above the body.
    pub fn rank(self) -> u8 {
        match self {
            SegField::CommandOutput | SegField::ToolSummary | SegField::PeerBody | SegField::TaskText => 1,
            SegField::ToolInput | SegField::Stderr => 2,
            SegField::ToolResult => 3,
            _ => 0,
        }
    }
}

/// What a transcript search covers beyond the always-visible text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FindScope {
    /// The find bar's tools toggle: also search tool summaries, inputs and results (collapsed bodies).
    pub tools: bool,
    /// The appearance mode hides tool calls, so not even their names are searched.
    pub hide_tool_calls: bool,
}

/// One match: where it is in the transcript and its byte range in that field's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FindMatch {
    pub turn: usize,
    /// The block within an assistant turn; `None` for a turn-level field.
    pub block: Option<usize>,
    pub field: SegField,
    pub span: Span,
}

impl FindMatch {
    /// The segment the match is in, as `seg_id` spells it.
    pub fn seg_id(&self) -> String {
        seg_id(self.turn, self.block, self.field)
    }
}

/// Document order: turn, then block (turn-level fields first), then field rank, then offset.
impl Ord for FindMatch {
    fn cmp(&self, other: &Self) -> Ordering {
        let key = |m: &FindMatch| (m.turn, m.block, m.field.rank(), m.span.start, m.span.end, m.field);
        key(self).cmp(&key(other))
    }
}

impl PartialOrd for FindMatch {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A segment's stable address, `turn:block:field` with `-` for a turn-level field (`3:-:user-text`, `4:2:tool-input`).
pub fn seg_id(turn: usize, block: Option<usize>, field: SegField) -> String {
    match block {
        Some(b) => format!("{turn}:{b}:{}", field.as_str()),
        None => format!("{turn}:-:{}", field.as_str()),
    }
}

/// The parts of a `seg_id`, or `None` when it is not one.
pub fn parse_seg_id(id: &str) -> Option<(usize, Option<usize>, SegField)> {
    let mut parts = id.splitn(3, ':');
    let turn = parts.next()?.parse().ok()?;
    let block = match parts.next()? {
        "-" => None,
        b => Some(b.parse().ok()?),
    };
    Some((turn, block, SegField::parse(parts.next()?)?))
}

/// Every match in `turns` (the turns the transcript draws, so indexes address its rows) in document order, at most
/// `MAX_SPANS`. Offsets index each field's text as the turn stores it.
pub fn transcript_matches(turns: &[Turn], matcher: &Matcher, scope: FindScope) -> Vec<FindMatch> {
    let mut out = Vec::new();
    let mut spans = Vec::new();
    for (ti, turn) in turns.iter().enumerate() {
        for (block, field, text) in fields(turn, scope) {
            spans.clear();
            matcher.find_into(text, MAX_SPANS - out.len(), &mut spans);
            out.extend(spans.iter().map(|&span| FindMatch { turn: ti, block, field, span }));
            if out.len() >= MAX_SPANS {
                return out;
            }
        }
    }
    out
}

/// A turn's searchable fields in the order they draw, which is also `FindMatch`'s order.
fn fields(turn: &Turn, scope: FindScope) -> Vec<(Option<usize>, SegField, &str)> {
    let whole = |field, text| seg(None, field, text);
    match &turn.kind {
        TurnKind::User { text, .. } => vec![whole(SegField::UserText, text)],
        TurnKind::Command { command, output } => {
            std::iter::once(whole(SegField::Command, command)).chain(output.iter().map(|o| whole(SegField::CommandOutput, o))).collect()
        }
        TurnKind::Bash { command, output, stderr } => {
            let output = output.iter().map(|o| whole(SegField::CommandOutput, o));
            let stderr = stderr.iter().map(|e| whole(SegField::Stderr, e));
            std::iter::once(whole(SegField::Command, command)).chain(output).chain(stderr).collect()
        }
        TurnKind::System { text } => vec![whole(SegField::System, text)],
        TurnKind::TaskNotification { text, summary, .. } => {
            summary.iter().map(|s| whole(SegField::TaskSummary, s)).chain([whole(SegField::TaskText, text)]).collect()
        }
        TurnKind::ApiError { text } => vec![whole(SegField::ApiError, text)],
        TurnKind::PeerMessage { from, text, .. } => vec![whole(SegField::PeerFrom, from), whole(SegField::PeerBody, text)],
        TurnKind::Compaction { summary, .. } => summary.iter().map(|s| whole(SegField::Summary, s)).collect(),
        TurnKind::Interrupted => Vec::new(),
        TurnKind::Assistant { blocks, .. } => blocks.iter().enumerate().flat_map(|(bi, b)| block_fields(bi, b, scope)).collect(),
    }
}

fn seg(block: Option<usize>, field: SegField, text: &str) -> (Option<usize>, SegField, &str) {
    (block, field, text)
}

fn block_fields(bi: usize, block: &Block, scope: FindScope) -> Vec<(Option<usize>, SegField, &str)> {
    let at = |field, text| seg(Some(bi), field, text);
    match block {
        Block::Text { text } => vec![at(SegField::AssistantText, text)],
        Block::Thinking { text, .. } => vec![at(SegField::Thinking, text)],
        Block::Narration { text } => vec![at(SegField::Narration, text)],
        Block::ToolCall { .. } if scope.hide_tool_calls => Vec::new(),
        Block::ToolCall { name, .. } if !scope.tools => vec![at(SegField::ToolName, name)],
        Block::ToolCall { name, input_json, summary, result, .. } => {
            let mut v = vec![at(SegField::ToolName, name), at(SegField::ToolSummary, summary), at(SegField::ToolInput, input_json)];
            v.extend(result.iter().map(|r| at(SegField::ToolResult, &r.text)));
            v
        }
    }
}
