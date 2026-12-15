// This module models the on-disk jsonl wire format. Several fields are
// documented here for future use (warnings page, cost roll-ups, attachment
// rendering) but not consumed in the current UI; the dead-code lint is
// silenced module-wide so the schema stays expressive.
#![allow(dead_code)]

use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

use super::status::Line;

mod provenance;
pub use provenance::{DerivedFromEvent, DerivedSession, ForkedFrom};

/// One line of a Claude Code session jsonl.
///
/// Forward-compat: unknown `type` values fall through to `Unknown` so that a
/// CLI version bump that introduces a new event type doesn't break us.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    User(UserEvent),
    Assistant(AssistantEvent),
    System(SystemEvent),
    Attachment(AttachmentEvent),
    Summary(SummaryEvent),
    AiTitle(AiTitleEvent),
    CustomTitle(CustomTitleEvent),
    AgentName(AgentNameEvent),
    LastPrompt(LastPromptEvent),
    PermissionMode(PermissionModeEvent),
    FileHistorySnapshot(FileHistorySnapshotEvent),
    PrLink(PrLinkEvent),
    DerivedFrom(DerivedFromEvent),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct UserEvent {
    #[serde(default)]
    pub uuid: Option<Uuid>,
    #[serde(default, rename = "parentUuid")]
    pub parent_uuid: Option<Uuid>,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default, rename = "isSidechain")]
    pub is_sidechain: bool,
    #[serde(default, rename = "isMeta")]
    pub is_meta: Option<bool>,
    /// The "continued from a previous conversation" summary a compaction writes as a user line.
    #[serde(default, rename = "isCompactSummary")]
    pub is_compact_summary: Option<bool>,
    pub message: Message,
    #[serde(default, rename = "toolUseResult")]
    pub tool_use_result: Option<serde_json::Value>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default, rename = "gitBranch")]
    pub git_branch: Option<String>,
    /// Claude Code provenance: the source session/message this line was forked
    /// from (also written by claude-code-manager's own forks; see `clone::clone_prefix`).
    #[serde(default, rename = "forkedFrom")]
    pub forked_from: Option<ForkedFrom>,
    /// The assistant message an INTERRUPT (Esc / "for tool use") cut short.
    /// Absent when nothing was in flight to cut — a third of interrupts in a
    /// real corpus — so the marker text is the signal; see `is_interrupt`.
    #[serde(default, rename = "interruptedMessageId")]
    pub interrupted_message_id: Option<String>,
    /// How the prompt arrived: `typed`, `queued`, `suggestion_accepted`, `sdk` or `system`. Older versions did not record it.
    #[serde(default, rename = "promptSource")]
    pub prompt_source: Option<String>,
    /// The uuids of the earlier prompts Claude took together with this one, which the line stands for too.
    #[serde(default, rename = "mergedSendUuids", skip_serializing_if = "Vec::is_empty")]
    pub merged_send_uuids: Vec<String>,
    /// The Claude Code version that wrote the line.
    #[serde(default)]
    pub version: Option<String>,
}

impl UserEvent {
    /// Whether this line records the user interrupting claude. Claude Code
    /// writes the marker text either way; the message id only when one existed.
    pub fn is_interrupt(&self) -> bool {
        if self.interrupted_message_id.is_some() {
            return true;
        }
        let text = match &self.message.content {
            MessageContent::Text(t) => Some(t.as_str()),
            MessageContent::Blocks(blocks) => blocks.iter().find_map(|b| match b {
                UserBlock::Text { text } => Some(text.as_str()),
                _ => None,
            }),
        };
        text.is_some_and(|t| t.starts_with("[Request interrupted by user"))
    }
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct AssistantEvent {
    #[serde(default)]
    pub uuid: Option<Uuid>,
    #[serde(default, rename = "parentUuid")]
    pub parent_uuid: Option<Uuid>,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default, rename = "isSidechain")]
    pub is_sidechain: bool,
    pub message: AssistantMessage,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default, rename = "gitBranch")]
    pub git_branch: Option<String>,
    #[serde(default, rename = "forkedFrom")]
    pub forked_from: Option<ForkedFrom>,
    /// The session whose request produced this reply. Claude Code writes it on each reply a `--fork-session` fork
    /// copies, naming the session that first wrote the reply; a reply a session wrote itself carries none.
    #[serde(default, rename = "requestSessionId")]
    pub request_session_id: Option<String>,
    /// Claude Code writes API failures ("Prompt is too long", "API Error: 529
    /// Overloaded") as a SYNTHETIC assistant line with this set. It is not a
    /// model turn, but it does end one: nothing further happens until the user
    /// acts.
    #[serde(default, rename = "isApiErrorMessage")]
    pub is_api_error: bool,
    /// Reasoning effort, written by Claude Code 2.1.226 and later.
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default, rename = "perTurnEffort")]
    pub per_turn_effort: Option<String>,
    /// The skill whose invocation this reply belongs to; it lapses with the reply.
    #[serde(default, rename = "attributionSkill")]
    pub attribution_skill: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

impl AssistantEvent {
    /// The reasoning effort this line ran at, if Claude Code recorded one.
    pub fn turn_effort(&self) -> Option<&str> {
        self.per_turn_effort.as_deref().or(self.effort.as_deref())
    }
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct SystemEvent {
    #[serde(default)]
    pub uuid: Option<Uuid>,
    #[serde(default, rename = "parentUuid")]
    pub parent_uuid: Option<Uuid>,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub content: String,
    /// `compact_boundary`: the line the new tree continues from.
    #[serde(default, rename = "logicalParentUuid", deserialize_with = "lenient")]
    pub logical_parent_uuid: Option<Uuid>,
    /// `turn_duration`: how long Claude Code says the reply took.
    #[serde(default, rename = "durationMs", deserialize_with = "lenient")]
    pub duration_ms: Option<u64>,
    #[serde(default, rename = "messageCount", deserialize_with = "lenient")]
    pub message_count: Option<u64>,
    /// `stop_hook_summary`: each hook that ran when the reply stopped, as `{command, durationMs}`.
    #[serde(default, rename = "hookInfos", deserialize_with = "lenient")]
    pub hook_infos: Option<Vec<serde_json::Value>>,
    #[serde(default, rename = "hookErrors", deserialize_with = "lenient")]
    pub hook_errors: Option<Vec<serde_json::Value>>,
    #[serde(default, rename = "preventedContinuation", deserialize_with = "lenient")]
    pub prevented_continuation: Option<bool>,
    #[serde(default, rename = "stopReason", deserialize_with = "lenient")]
    pub stop_reason: Option<String>,
    #[serde(default, rename = "compactMetadata", deserialize_with = "lenient")]
    pub compact: Option<CompactMetadata>,
    /// `model_refusal_fallback` and `model_refusal_no_fallback`.
    #[serde(default, rename = "originalModel", deserialize_with = "lenient")]
    pub original_model: Option<String>,
    #[serde(default, rename = "fallbackModel", deserialize_with = "lenient")]
    pub fallback_model: Option<String>,
    #[serde(default, rename = "apiRefusalCategory", deserialize_with = "lenient")]
    pub refusal_category: Option<String>,
    #[serde(default, rename = "apiRefusalExplanation", deserialize_with = "lenient")]
    pub refusal_explanation: Option<String>,
    /// A ccm fork's stamp, when its last drawn line is a `local_command` one.
    #[serde(default, rename = "forkedFrom", deserialize_with = "lenient")]
    pub forked_from: Option<ForkedFrom>,
}

/// Why a compaction fired and how large the context was around it.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct CompactMetadata {
    /// `manual` or `auto`.
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default, rename = "preTokens")]
    pub pre_tokens: Option<u64>,
    #[serde(default, rename = "postTokens")]
    pub post_tokens: Option<u64>,
    #[serde(default, rename = "durationMs")]
    pub duration_ms: Option<u64>,
}

/// A harness fact whose shape has changed across versions: a value of another type reads as absent, not as a broken line.
fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct AttachmentEvent {
    #[serde(default)]
    pub uuid: Option<Uuid>,
    #[serde(default, rename = "parentUuid")]
    pub parent_uuid: Option<Uuid>,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub attachment: serde_json::Value,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct SummaryEvent {
    #[serde(default)]
    pub uuid: Option<Uuid>,
    #[serde(default, rename = "parentUuid")]
    pub parent_uuid: Option<Uuid>,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct AiTitleEvent {
    #[serde(rename = "aiTitle")]
    pub ai_title: String,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct CustomTitleEvent {
    #[serde(rename = "customTitle")]
    pub custom_title: String,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct AgentNameEvent {
    #[serde(default, rename = "agentName")]
    pub agent_name: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct LastPromptEvent {
    #[serde(rename = "leafUuid")]
    pub leaf_uuid: Uuid,
    /// The prompt text Claude Code caches inline for the resume picker. This is
    /// the most reliable source for the "last user message" used as a title,
    /// since it survives even when the underlying user event is edited.
    #[serde(default, rename = "lastPrompt")]
    pub last_prompt: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct PermissionModeEvent {
    #[serde(rename = "permissionMode")]
    pub mode: String,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct FileHistorySnapshotEvent {
    #[serde(default, rename = "messageId")]
    pub message_id: Option<Uuid>,
}

/// A pull request the session opened or pushed to.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct PrLinkEvent {
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default, rename = "prNumber", deserialize_with = "lenient")]
    pub number: Option<u64>,
    #[serde(default, rename = "prUrl", deserialize_with = "lenient")]
    pub url: Option<String>,
    #[serde(default, rename = "prRepository", deserialize_with = "lenient")]
    pub repository: Option<String>,
}

/// The `message` field of a `user` event.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct Message {
    #[serde(default)]
    pub role: Option<String>,
    pub content: MessageContent,
}

/// The `message` field of an `assistant` event.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct AssistantMessage {
    /// The API message id. Claude Code writes one line per content block, each carrying this id and the message's
    /// usage so far.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub content: Vec<Block>,
    #[serde(default)]
    pub usage: Option<Usage>,
}

/// User message content is either a plain string or an array of blocks
/// (tool_result, sometimes text). We model both shapes.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    Text(String),
    Blocks(Vec<UserBlock>),
}

impl MessageContent {
    /// The conversation text: the whole string, or every `text` block joined.
    /// Tool results, images and other blocks contribute nothing.
    pub fn text(&self) -> String {
        match self {
            MessageContent::Text(t) => t.clone(),
            MessageContent::Blocks(blocks) => blocks
                .iter()
                .filter_map(|b| match b {
                    UserBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UserBlock {
    Text {
        text: String,
    },
    /// An attached/pasted image (base64 in the jsonl).
    Image {
        source: ImageSource,
    },
    ToolResult {
        tool_use_id: String,
        #[serde(default)]
        content: ToolResultContent,
        #[serde(default)]
        is_error: bool,
    },
    #[serde(other)]
    Unknown,
}

/// An image block's source. CC stores attachments inline: `{type:"base64",
/// media_type:"image/png", data:"…"}`. Fields are defaulted so an unexpected
/// variant (e.g. a future `type:"url"`) parses instead of failing the line.
#[derive(Debug, Clone, serde::Serialize, Deserialize, Default)]
pub struct ImageSource {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub data: String,
}

/// Tool result content can be a string or an array of typed blocks (text/image).
#[derive(Debug, Clone, serde::Serialize, Deserialize, Default)]
#[serde(untagged)]
pub enum ToolResultContent {
    #[default]
    None,
    Text(String),
    Blocks(Vec<ToolResultBlock>),
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolResultBlock {
    Text { text: String },
    /// An image a tool returned (e.g. a browser screenshot).
    Image { source: ImageSource },
    #[serde(other)]
    Unknown,
}

impl ToolResultContent {
    /// Best-effort flatten into a single string for rendering.
    pub fn as_text(&self) -> String {
        match self {
            ToolResultContent::None => String::new(),
            ToolResultContent::Text(s) => s.clone(),
            ToolResultContent::Blocks(blocks) => blocks
                .iter()
                .filter_map(|b| match b {
                    ToolResultBlock::Text { text } => Some(text.as_str()),
                    ToolResultBlock::Image { .. } | ToolResultBlock::Unknown => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Thinking {
        #[serde(default)]
        thinking: String,
        /// Signed blob; from CC 2.1.263 it tags the block `narration` or `thinking`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: serde_json::Value,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize, Default)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
    #[serde(default)]
    pub cache_read_input_tokens: u64,
}

impl Usage {
    /// The request's whole input (fresh, cache writes and cache reads): the context window it filled.
    pub fn context(&self) -> u64 {
        self.input_tokens.saturating_add(self.cache_creation_input_tokens).saturating_add(self.cache_read_input_tokens)
    }
}

/// Tools whose `tool_use` parks the session on the USER rather than on claude:
/// the client renders them as a selection / approval UI and nothing advances
/// until the user acts on it.
pub const USER_BLOCKING_TOOLS: &[&str] = &["AskUserQuestion", "ExitPlanMode", "ask_question"];

/// Injected machinery that Claude Code writes as a user-role line: skill
/// bodies, slash-command echoes, session caveats. The transcript never shows
/// these, so nothing may point at one — a search result that opens nothing is
/// worse than no result at all.
///
/// Whether the transcript renders nothing at all for a user message carrying
/// this text. `<local-command-…>` is CLI machinery (a slash command's stdout or
/// caveat); a `<command-…>` echo only becomes a turn when it names the command
/// that ran. Search consults this too, so it never offers a result that has
/// nothing to scroll to.
pub fn user_text_hidden_from_transcript(text: &str) -> bool {
    use super::display::{command_label, is_command_echo, is_local_command};
    is_local_command(text) || (is_command_echo(text) && command_label(text).is_none())
}

/// The raw-line twin of [`Event::hidden_from_transcript`], for the paths that
/// prefilter lines before parsing them. Kept adjacent so the two cannot drift;
/// `both_say_hidden` in the tests below holds them to it.
pub fn raw_line_hidden_from_transcript(v: &serde_json::Value) -> bool {
    if v.get("isMeta").and_then(|x| x.as_bool()).unwrap_or(false) {
        return true;
    }
    if v.get("type").and_then(|x| x.as_str()) != Some("user") {
        return false;
    }
    let text = match v.pointer("/message/content") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(|x| x.as_str()) == Some("text"))
            .filter_map(|b| b.get("text").and_then(|x| x.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    user_text_hidden_from_transcript(&text)
}

impl Event {
    /// Whether the transcript drops this event entirely — see
    /// [`raw_line_hidden_from_transcript`].
    pub fn hidden_from_transcript(&self) -> bool {
        match self {
            Event::User(u) => {
                u.is_meta.unwrap_or(false)
                    || user_text_hidden_from_transcript(&u.message.content.text())
            }
            _ => false,
        }
    }

    /// A user line holding nothing but tool results: what a call returned, not something the user said.
    pub fn is_tool_results_only(&self) -> bool {
        match self {
            Event::User(u) => match &u.message.content {
                MessageContent::Blocks(b) => !b.is_empty() && b.iter().all(|b| matches!(b, UserBlock::ToolResult { .. })),
                MessageContent::Text(_) => false,
            },
            _ => false,
        }
    }

    /// UUID of this event, if any.
    pub fn uuid(&self) -> Option<Uuid> {
        match self {
            Event::User(e) => e.uuid,
            Event::Assistant(e) => e.uuid,
            Event::System(e) => e.uuid,
            Event::Attachment(e) => e.uuid,
            Event::Summary(e) => e.uuid,
            _ => None,
        }
    }

    /// Parent UUID, if any.
    pub fn parent_uuid(&self) -> Option<Uuid> {
        match self {
            Event::User(e) => e.parent_uuid,
            Event::Assistant(e) => e.parent_uuid,
            Event::System(e) => e.parent_uuid,
            Event::Attachment(e) => e.parent_uuid,
            Event::Summary(e) => e.parent_uuid,
            _ => None,
        }
    }

    pub fn timestamp(&self) -> Option<DateTime<Utc>> {
        match self {
            Event::User(e) => e.timestamp,
            Event::Assistant(e) => e.timestamp,
            Event::System(e) => e.timestamp,
            Event::Attachment(e) => e.timestamp,
            Event::Summary(e) => e.timestamp,
            _ => None,
        }
    }

    pub fn is_sidechain(&self) -> bool {
        match self {
            Event::User(e) => e.is_sidechain,
            Event::Assistant(e) => e.is_sidechain,
            _ => false,
        }
    }

    /// Whether this turn leaves the conversation waiting on the USER; see [`Line`].
    pub fn awaits_user(&self) -> bool {
        Line::of(self).is_some_and(Line::hands_turn_to_user)
    }

    /// Whether this event is a conversation turn, the signal for session activity; see [`Line`].
    pub fn is_activity_turn(&self) -> bool {
        Line::of(self).is_some()
    }

    pub fn cwd(&self) -> Option<&str> {
        match self {
            Event::User(e) => e.cwd.as_deref(),
            Event::Assistant(e) => e.cwd.as_deref(),
            _ => None,
        }
    }

    pub fn git_branch(&self) -> Option<&str> {
        match self {
            Event::User(e) => e.git_branch.as_deref(),
            Event::Assistant(e) => e.git_branch.as_deref(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_user_text() {
        let line = r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","parentUuid":null,"timestamp":"2026-05-22T10:48:22.486Z","isSidechain":false,"message":{"role":"user","content":"hello"}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        match ev {
            Event::User(u) => match u.message.content {
                MessageContent::Text(t) => assert_eq!(t, "hello"),
                _ => panic!("expected text"),
            },
            _ => panic!("expected user"),
        }
    }

    #[test]
    fn parse_user_tool_result() {
        let line = r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000002","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"abc","content":"out"}]}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        match ev {
            Event::User(u) => match u.message.content {
                MessageContent::Blocks(blocks) => {
                    assert_eq!(blocks.len(), 1);
                    match &blocks[0] {
                        UserBlock::ToolResult { tool_use_id, content, .. } => {
                            assert_eq!(tool_use_id, "abc");
                            assert_eq!(content.as_text(), "out");
                        }
                        _ => panic!("expected tool_result"),
                    }
                }
                _ => panic!("expected blocks"),
            },
            _ => panic!("expected user"),
        }
    }

    #[test]
    fn parse_assistant_thinking_then_text() {
        let line = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-000000000003","message":{"model":"claude-opus-4-7","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"hi"}],"usage":{"input_tokens":1,"output_tokens":2}}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        match ev {
            Event::Assistant(a) => {
                assert_eq!(a.message.model.as_deref(), Some("claude-opus-4-7"));
                assert_eq!(a.message.content.len(), 2);
                match &a.message.content[0] {
                    Block::Thinking { thinking, .. } => assert_eq!(thinking, "hmm"),
                    _ => panic!("expected thinking"),
                }
                match &a.message.content[1] {
                    Block::Text { text } => assert_eq!(text, "hi"),
                    _ => panic!("expected text"),
                }
            }
            _ => panic!("expected assistant"),
        }
    }

    fn assistant_with(fields: &str) -> AssistantEvent {
        let line = format!(
            r#"{{"type":"assistant",{fields}"message":{{"model":"claude-opus-5-5","content":[]}}}}"#
        );
        match serde_json::from_str(&line).unwrap() {
            Event::Assistant(a) => a,
            _ => panic!("expected assistant"),
        }
    }

    #[test]
    fn turn_effort_reads_the_line_and_is_absent_on_older_lines() {
        assert_eq!(assistant_with(r#""effort":"xhigh","perTurnEffort":"xhigh","#).turn_effort(), Some("xhigh"));
        assert_eq!(assistant_with(r#""effort":"high","#).turn_effort(), Some("high"));
        assert_eq!(assistant_with(r#""perTurnEffort":"max","#).turn_effort(), Some("max"));
        assert_eq!(assistant_with(r#""effort":"high","perTurnEffort":"ultra","#).turn_effort(), Some("ultra"));
        assert_eq!(assistant_with("").turn_effort(), None);
    }

    #[test]
    fn harness_facts_are_read_and_a_changed_shape_does_not_break_the_line() {
        let line = r#"{"type":"assistant","version":"2.1.300","attributionSkill":"kb","message":{"id":"msg_1","model":"m","content":[]}}"#;
        let Event::Assistant(a) = serde_json::from_str(line).unwrap() else { panic!("expected assistant") };
        assert_eq!((a.message.id.as_deref(), a.version.as_deref(), a.attribution_skill.as_deref()), (Some("msg_1"), Some("2.1.300"), Some("kb")));

        let line = r#"{"type":"system","subtype":"turn_duration","durationMs":70418,"messageCount":52}"#;
        let Event::System(s) = serde_json::from_str(line).unwrap() else { panic!("expected system") };
        assert_eq!(s.duration_ms, Some(70418));

        let line = r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":956000}}"#;
        let Event::System(s) = serde_json::from_str(line).unwrap() else { panic!("expected system") };
        assert_eq!(s.compact.and_then(|c| c.pre_tokens), Some(956_000));

        let line = r#"{"type":"system","subtype":"local_command","content":"x","durationMs":"soon","hookInfos":{}}"#;
        let Event::System(s) = serde_json::from_str(line).unwrap() else { panic!("expected system") };
        assert_eq!((s.content.as_str(), s.duration_ms, s.hook_infos), ("x", None, None));

        let line = r#"{"type":"pr-link","prNumber":7,"prUrl":"https://example.test/pull/7","prRepository":"a/b","timestamp":"2026-06-19T09:44:22.303Z"}"#;
        let Event::PrLink(p) = serde_json::from_str(line).unwrap() else { panic!("expected pr-link") };
        assert_eq!((p.number, p.repository.as_deref()), (Some(7), Some("a/b")));

        let line = r#"{"type":"derived-from","v":1,"sessions":[{"type":"claude_code_session","id":"a","via":"fork"},{"type":"claude_code_session","id":"b","via":"fork"}]}"#;
        assert_eq!(serde_json::from_str::<Event>(line).unwrap().derived_fork_parent(), Some("b"), "the last source is the parent");
        let line = r#"{"type":"derived-from","sessions":[{"id":"a","via":"fork"},{"id":"b","via":"resume"}]}"#;
        assert_eq!(serde_json::from_str::<Event>(line).unwrap().derived_fork_parent(), None, "a parent that did not fork it");
        let line = r#"{"type":"derived-from","sessions":[{"via":"fork"}]}"#;
        assert!(matches!(serde_json::from_str::<Event>(line).unwrap(), Event::DerivedFrom(DerivedFromEvent { sessions: None })));
    }

    #[test]
    fn parse_ai_title() {
        let line = r#"{"type":"ai-title","aiTitle":"my title","sessionId":"x"}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        match ev {
            Event::AiTitle(t) => assert_eq!(t.ai_title, "my title"),
            _ => panic!("expected ai-title"),
        }
    }

    #[test]
    fn parse_unknown_type_falls_through() {
        let line = r#"{"type":"some-future-type","x":1}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(matches!(ev, Event::Unknown));
    }

    #[test]
    fn an_interrupted_user_line_awaits_the_user() {
        // Real shape: Esc mid-turn writes a USER line carrying
        // `interruptedMessageId`. Without it this reads as an ordinary user
        // turn (claude working) and a cancelled session shows as running.
        let line = r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e1","parentUuid":"00000000-0000-0000-0000-0000000000e0","timestamp":"2026-08-20T23:28:34.090Z","isSidechain":false,"interruptedMessageId":"msg_x","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(ev.awaits_user(), "an interrupt hands the turn back to the user");
        assert!(ev.is_activity_turn(), "and it is still a real turn");

        // An ordinary prompt does NOT await the user — claude is now working.
        let line = r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e2","timestamp":"2026-08-20T23:28:35.090Z","isSidechain":false,"message":{"role":"user","content":"do the thing"}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(!ev.awaits_user());
    }

    #[test]
    fn an_interrupt_with_nothing_in_flight_still_awaits_the_user() {
        // Esc while nothing is streaming (a queued prompt, a task notification
        // being absorbed) writes the marker with NO interruptedMessageId — a
        // third of the interrupts in a 700-session corpus. Read as an ordinary
        // prompt, a hosted session stayed "running" until the next Stop.
        for text in ["[Request interrupted by user]", "[Request interrupted by user for tool use]"] {
            let line = format!(
                r#"{{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e3","parentUuid":"00000000-0000-0000-0000-0000000000e2","timestamp":"2026-09-08T22:15:45.000Z","isSidechain":false,"entrypoint":"cli","promptId":"p1","session_id":"s","message":{{"role":"user","content":[{{"type":"text","text":"{text}"}}]}}}}"#
            );
            let ev: Event = serde_json::from_str(&line).unwrap();
            assert!(ev.awaits_user(), "{text:?} without an id must still end the turn");
        }
        // A prompt that merely mentions the phrase is not an interrupt.
        let line = r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000e4","timestamp":"2026-09-08T22:15:46.000Z","isSidechain":false,"message":{"role":"user","content":"why did [Request interrupted by user] appear?"}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(!ev.awaits_user());
    }

    #[test]
    fn every_terminal_stop_reason_awaits_the_user() {
        // The corpus carries five: tool_use (claude continues) and end_turn,
        // stop_sequence, max_tokens, refusal (all finished). Whitelisting
        // end_turn left a session that stopped on stop_sequence reading as
        // "running" indefinitely.
        let ev = |stop: &str| -> Event {
            let line = format!(
                r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f1","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"message":{{"role":"assistant","stop_reason":"{stop}","content":[{{"type":"text","text":"done"}}]}}}}"#
            );
            serde_json::from_str(&line).unwrap()
        };
        for stop in ["end_turn", "stop_sequence", "max_tokens", "refusal"] {
            assert!(ev(stop).awaits_user(), "{stop} ends the turn");
        }
        for stop in ["tool_use", "pause_turn"] {
            assert!(!ev(stop).awaits_user(), "{stop} keeps claude working");
        }

        // No stop_reason yet (a streaming/partial line) is mid-turn.
        let line = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f2","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"message":{"role":"assistant","content":[{"type":"thinking","thinking":"…"}]}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(!ev.awaits_user());

        // A user-blocking tool still parks on the user despite `tool_use`.
        let line = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f3","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"message":{"role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{}}]}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(ev.awaits_user());
    }

    #[test]
    fn an_api_error_ends_the_turn() {
        // Real shape (130 in the corpus): a synthetic assistant line flagged
        // isApiErrorMessage, stop_reason stop_sequence or refusal. It must
        // count as activity — otherwise the probe falls back to the previous
        // tool_use turn and the session reads as running forever — and it
        // awaits the user, since nothing proceeds until they act.
        let line = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f4","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"isApiErrorMessage":true,"message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","content":[{"type":"text","text":"Prompt is too long"}]}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(ev.is_activity_turn(), "an API error is a real event");
        assert!(ev.awaits_user(), "and the turn is the user's again");

        // An ordinary synthetic line (no error flag) stays excluded.
        let line = r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f5","timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"message":{"role":"assistant","model":"<synthetic>","stop_reason":"stop_sequence","content":[{"type":"text","text":"(no content)"}]}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert!(!ev.is_activity_turn());
    }

    #[test]
    fn parse_forked_from_provenance() {
        let line = r#"{"type":"user","sessionId":"new","forkedFrom":{"sessionId":"src-session","messageUuid":"m1"},"message":{"role":"user","content":"hi"}}"#;
        let ev: Event = serde_json::from_str(line).unwrap();
        assert_eq!(ev.forked_from_session(), Some("src-session"));

        // Absent forkedFrom -> None, and a line without it still parses.
        let plain = r#"{"type":"user","message":{"role":"user","content":"hi"}}"#;
        let ev2: Event = serde_json::from_str(plain).unwrap();
        assert_eq!(ev2.forked_from_session(), None);
    }

    /// Helper: a user-role jsonl line carrying `text` as its content.
    fn user_line(text: &str) -> String {
        format!(
            r#"{{"type":"user","uuid":"00000000-0000-0000-0000-0000000000a1","parentUuid":null,"timestamp":"2026-08-21T13:29:12.117Z","isSidechain":false,"message":{{"role":"user","content":{}}}}}"#,
            serde_json::to_string(text).unwrap()
        )
    }

    /// Both predicates must agree — search asks the raw-line one, the renderer
    /// the typed one, and a disagreement is a result that opens nothing.
    fn both_say_hidden(text: &str) -> (bool, bool) {
        let line = user_line(text);
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        let ev: Event = serde_json::from_str(&line).unwrap();
        (raw_line_hidden_from_transcript(&v), ev.hidden_from_transcript())
    }

    #[test]
    fn local_command_output_is_hidden_from_transcript() {
        let (raw, typed) =
            both_say_hidden("<local-command-stdout>Set model to Opus 5</local-command-stdout>");
        assert!(typed, "the renderer drops it");
        assert!(raw, "so search must not offer it");
    }

    #[test]
    fn command_echo_without_a_name_is_hidden_from_transcript() {
        let (raw, typed) = both_say_hidden("<command-message>reading</command-message>");
        assert!(typed, "no <command-name>, so no Command turn is rendered");
        assert!(raw);
    }

    #[test]
    fn a_named_command_invocation_is_shown() {
        let (raw, typed) = both_say_hidden(
            "<command-name>/deploy</command-name><command-args>gateway</command-args>",
        );
        assert!(!typed, "renders as a Command turn, which carries a uuid");
        assert!(!raw, "so it is a legitimate result");
    }

    #[test]
    fn a_plain_prompt_is_shown() {
        let (raw, typed) = both_say_hidden("can you fix the scroll bug");
        assert!(!typed);
        assert!(!raw);
    }
}
