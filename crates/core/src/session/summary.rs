use std::path::PathBuf;
use std::time::SystemTime;

use uuid::Uuid;

use super::display::{classify_user_text, command_label, BashBlock, UserText};
use crate::store::lineage::DerivedFork;
use crate::store::Provider;
use super::event::{Event, MessageContent, UserBlock};
use super::render::Heading;
use super::tree;

/// One row of the sessions list.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub file_path: PathBuf,
    pub project_label: String,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    /// What the session is called: its `/rename`, else its CLI's generated title, else its latest prompt.
    pub title: String,
    /// The CLI generated `title`: never a prompt, nor a rename the CLI's files tell apart.
    pub has_generated_title: bool,
    pub latest_prompt: Option<String>,
    pub mtime: SystemTime,
    /// Timestamp of the last real conversation turn (see `Event::is_activity_turn`).
    /// Drives the sidebar running/unread indicators; `None` for a session with no
    /// turns yet. Never reflects mtime, so a rename never looks like activity.
    pub last_event_at: Option<SystemTime>,
    /// Whether the last real turn is a completed (non-sidechain, `end_turn`)
    /// assistant turn — i.e. claude is done and it's the user's turn. When false
    /// the session is mid-turn (claude working/thinking). Distinguishes "running"
    /// from "unread" so a thinking pause doesn't flip a live session to unread.
    pub awaiting_input: bool,
    /// The calls that asked the user something their CLI does not wait on (Codex's `request_user_input_async`), with no
    /// prompt after them.
    pub open_asks: Vec<String>,
    /// Current context-window size — the last real assistant turn's full
    /// request input (input + cache_creation + cache_read). Matches the token
    /// count Claude Code's TUI shows, not a cumulative lifetime sum.
    pub total_tokens: u64,
    /// The model the last real reply ran on, as its CLI names it (`claude-opus-5-5`, `gpt-6.2-sol`, `gemini-4-neon`).
    pub model: Option<String>,
    /// The reasoning effort that reply ran at, when its CLI recorded one.
    pub effort: Option<String>,
    /// The session this one was forked from: the `forkedFrom.sessionId` of the last stamped message
    /// line, which the fork that created this session wrote. `store::discover` sets it, and the three
    /// fork fields below, for a fork its `derived-from` line names instead. `None` if not a fork.
    pub forked_from: Option<String>,
    /// Ancestor session this one's history was copied from, inferred from shared
    /// message uuids (fork / resume / background-restart copies that Claude Code
    /// does not record with an explicit `forkedFrom`). `None` when not a copy or
    /// when `forked_from` already links it. Resolved by `store::discover`.
    pub copied_from: Option<String>,
    /// Number of messages shared with `copied_from` (display: "N shared").
    pub copied_overlap: Option<usize>,
    /// The parent's message uuid this session forked at: `forkedFrom.messageUuid` from the same stamp
    /// as `forked_from`. `None` when that stamp has none, or when not a fork.
    pub forked_from_message: Option<String>,
    /// The parent MESSAGE uuid a detected copy branched at — the copy's head
    /// (shared root) uuid, which is a message in `copied_from`. Set by
    /// `store::discover`; `None` otherwise.
    pub copied_from_message: Option<String>,
    /// This file's own uuid for the last stamped message line: the last message copied from the
    /// parent. Every message after it was written in the fork. `None` when not a fork.
    pub fork_boundary: Option<String>,
    /// What to call this fork under its parent: the latest rename after the boundary, else the first
    /// prompt typed after it. `None` when neither exists, or when not a fork.
    pub fork_label: Option<String>,
    pub provider: Provider,
}

const TITLE_MAX_CHARS: usize = 60;

/// Walk events once and produce the display summary.
pub fn summarize(
    events: &[Event],
    id: Uuid,
    file_path: PathBuf,
    project_label: String,
    mtime: SystemTime,
) -> SessionSummary {
    let mut cwd: Option<String> = None;
    let mut git_branch: Option<String> = None;
    let mut forked_from: Option<String> = None;
    let mut forked_from_message: Option<String> = None;
    let mut boundary: Option<(usize, Option<String>)> = None;
    let mut last_event_at: Option<SystemTime> = None;
    let mut awaiting_input = false;
    let mut ran: Option<(String, Option<String>)> = None;

    for (i, ev) in events.iter().enumerate() {
        if ev.is_activity_turn() {
            if let Some(ts) = ev.timestamp() {
                last_event_at = Some(SystemTime::from(ts));
            }
            // Last activity turn wins. Shares `awaits_user` with the cheap tail
            // probe in `parse::last_activity` so the two can't disagree.
            awaiting_input = ev.awaits_user();
        }
        // Both come from the last stamp: a fork of a fork also carries the stamps it inherited, and each
        // fork stamps after them, so the last one names this session's direct parent and fork point.
        if let Some(src) = ev.forked_from_session() {
            forked_from = Some(src.to_string());
            forked_from_message = ev.forked_from_message().map(str::to_string);
            boundary = Some((i, ev.uuid().map(|u| u.to_string())));
        }
        if cwd.is_none() {
            if let Some(c) = ev.cwd() {
                cwd = Some(c.to_string());
            }
        }
        // Last wins: Claude Code stamps `gitBranch` on every line, so a session
        // that outlives a checkout carries the whole history of branches it ran
        // on. The useful answer is the one it was on most recently — taking the
        // first meant a long-lived session showed the branch it started on
        // (one here recorded 145 switches and displayed switch #1 forever).
        // Empty and detached (`HEAD`) values are skipped rather than kept, so a
        // detached checkout doesn't erase the last real branch name.
        if let Some(b) = ev.git_branch() {
            if !b.is_empty() && b != "HEAD" {
                git_branch = Some(b.to_string());
            }
        }
        // A subagent's reply runs on its own model, not the session's.
        if let Event::Assistant(a) = ev {
            if let Some(model) = a.message.model.as_deref().filter(|m| !m.is_empty() && *m != "<synthetic>" && !a.is_sidechain) {
                ran = Some((model.to_string(), a.turn_effort().map(str::to_string)));
            }
        }
    }
    // The context size the transcript's stats show: the active branch's, since its last compaction.
    let total_tokens = tree::latest_on_active_path(events, |ev| match ev {
        Event::Assistant(a) => a.context_tokens(),
        _ => None,
    })
    .unwrap_or(0);

    let (model, effort) = ran.map_or((None, None), |(m, e)| (Some(m), e));
    let naming = Naming::of(events);
    let heading = naming.heading();
    let (fork_boundary, fork_label) = match boundary {
        Some((at, uuid)) => (uuid, fork_label_of(&events[at + 1..])),
        None => (None, None),
    };

    SessionSummary {
        id: id.to_string(),
        file_path,
        project_label,
        cwd,
        git_branch,
        title: truncate_title(heading.title),
        has_generated_title: naming.generated(),
        latest_prompt: heading.latest_prompt.map(truncate_title),
        mtime,
        last_event_at,
        awaiting_input,
        open_asks: Vec::new(),
        total_tokens,
        model,
        effort,
        forked_from,
        copied_from: None,
        copied_overlap: None,
        forked_from_message,
        copied_from_message: None,
        fork_boundary,
        fork_label,
        provider: Provider::Claude,
    }
}

/// What a Claude Code session is called, and what it last asked: the title is its latest `/rename`, else Claude
/// Code's `ai-title`, else its latest prompt.
#[derive(Debug, Clone, Default)]
pub struct Naming {
    rename: Option<String>,
    ai_title: Option<String>,
    prompt: Option<String>,
}

impl Naming {
    /// A whole session's naming. With no prompt among its lines, the prompt is Claude Code's `last-prompt` record,
    /// which it flushes lazily, so it can lag the real one.
    pub fn of(events: &[Event]) -> Naming {
        let mut naming = Naming::default();
        naming.extend(events);
        if naming.prompt.is_none() {
            naming.prompt = events.iter().rev().find_map(|ev| match ev {
                Event::LastPrompt(lp) => lp.last_prompt.as_deref().and_then(prompt_text),
                _ => None,
            });
        }
        naming
    }

    /// Takes in lines appended after the ones already seen. A `last-prompt` record never counts here: the tail
    /// already saw the prompt it lags.
    pub fn extend(&mut self, batch: &[Event]) {
        let named = |t: &str| Some(t.to_string()).filter(|t| !t.trim().is_empty());
        for ev in batch {
            match ev {
                Event::CustomTitle(t) => self.rename = named(&t.custom_title).or(self.rename.take()),
                Event::AiTitle(t) => self.ai_title = named(&t.ai_title).or(self.ai_title.take()),
                ev => self.prompt = prompt_of(ev).or(self.prompt.take()),
            }
        }
    }

    /// Whether `heading`'s title is Claude Code's `ai-title`.
    pub fn generated(&self) -> bool {
        self.rename.is_none() && self.ai_title.is_some()
    }

    /// Untruncated; a session with nothing to go by is `(untitled)`. `prompt` is already display text: `prompt_text`
    /// turned a command echo into `/x args` and kept prose that quotes command tags whole.
    pub fn heading(&self) -> Heading {
        let title = self.rename.as_deref().or(self.ai_title.as_deref()).map(title_text).or_else(|| self.prompt.clone());
        Heading { title: title.unwrap_or_else(|| "(untitled)".to_string()), latest_prompt: self.prompt.clone() }
    }
}

/// What to call a fork whose own lines are `own`. A fork copies its parent's renames too, so only lines after its
/// boundary describe it: the latest rename there, else the first prompt typed there.
fn fork_label_of(own: &[Event]) -> Option<String> {
    latest_custom_title(own).or_else(|| own.iter().find_map(typed_prompt_of)).map(truncate_title)
}

/// How session `id` was forked with `--fork-session`, with the messages and labels `DerivedFork::branch` needs to
/// place it against its parent: the parent its `derived-from` line names, else the author of its last copied reply.
pub fn derived_fork(events: &[Event], id: Uuid) -> Option<DerivedFork> {
    // A ccm fork stamps its last copied line and copies the replies above it byte for byte, authors and all, so only
    // a reply after the last stamp names a newer parent: one a `--fork-session` fork of the ccm fork copied.
    let unstamped = events.iter().rposition(|e| e.forked_from_session().is_some()).map_or(0, |s| s + 1);
    let (parent, copied_reply) = match events.iter().find_map(Event::derived_fork_parent) {
        Some(named) => (named.parse().ok()?, None),
        None => events[unstamped..].iter().rev().find_map(|e| {
            let author = e.copied_reply_author()?.parse().ok().filter(|a| *a != id)?;
            Some((author, Some(e.uuid()?)))
        })?,
    };
    // `fork_label_of` for the lines after each message, linear in the file: the latest rename after one is the
    // file's latest if that comes after it, and the first typed prompt is rarely past the next prompt.
    let rename = events.iter().rposition(|e| matches!(e, Event::CustomTitle(_)));
    let label = |at: usize| match rename.filter(|&r| r > at) {
        Some(r) => fork_label_of(&events[r..]),
        None => events[at + 1..].iter().find_map(typed_prompt_of).map(truncate_title),
    };
    let mut messages = Vec::new();
    let mut labels: Vec<(u32, Option<String>)> = Vec::new();
    let mut copied_through = None;
    for (i, ev) in events.iter().enumerate() {
        let (Event::User(_) | Event::Assistant(_), Some(uuid)) = (ev, ev.uuid()) else { continue };
        let here = label(i);
        if labels.last().is_none_or(|(_, l)| *l != here) {
            labels.push((messages.len() as u32, here));
        }
        if copied_reply == Some(uuid) {
            copied_through = Some(messages.len() as u32);
        }
        messages.push(uuid);
    }
    Some(DerivedFork { parent, messages: messages.into(), labels: labels.into(), copied_through })
}

/// The most recent `/rename` in these events.
pub fn latest_custom_title(events: &[Event]) -> Option<String> {
    events.iter().rev().find_map(|ev| match ev {
        Event::CustomTitle(t) => Some(t.custom_title.clone()),
        _ => None,
    })
}

/// The prompt a line carries, in the form Claude Code's `lastPrompt` uses; `None` for a line that
/// isn't one (machinery, a subagent's or compaction's line, a tool result).
pub(crate) fn prompt_of(ev: &Event) -> Option<String> {
    match ev {
        Event::User(u) => {
            if u.is_meta.unwrap_or(false) || u.is_compact_summary.unwrap_or(false) || u.is_sidechain {
                return None;
            }
            prompt_text(&u.message.content.text())
        }
        // A prompt typed while Claude works is recorded only as this attachment.
        Event::Attachment(a) if a.attachment.get("type").and_then(|t| t.as_str()) == Some("queued_command") => {
            let text = match a.attachment.get("prompt")? {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Array(blocks) => blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                    .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => return None,
            };
            prompt_text(&text)
        }
        _ => None,
    }
}

/// Text the user typed as a prompt: stricter than [`prompt_of`], which also takes slash commands,
/// `!` shell commands and queued commands.
fn typed_prompt_of(ev: &Event) -> Option<String> {
    let Event::User(u) = ev else { return None };
    if u.is_meta.unwrap_or(false) || u.is_compact_summary.unwrap_or(false) || u.is_sidechain {
        return None;
    }
    if let MessageContent::Blocks(blocks) = &u.message.content {
        if blocks.iter().any(|b| matches!(b, UserBlock::ToolResult { .. })) {
            return None;
        }
    }
    let text = u.message.content.text();
    let t = text.trim();
    let typed = !t.is_empty() && !t.starts_with("[Request interrupted") && matches!(classify_user_text(t), UserText::Prompt);
    typed.then(|| t.to_string())
}

fn prompt_text(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.starts_with("[Request interrupted") {
        return None;
    }
    match classify_user_text(t) {
        UserText::Command(command) => Some(command),
        UserText::Bash(BashBlock::Input(cmd)) => Some(format!("! {cmd}")),
        UserText::Prompt => Some(t.to_string()),
        UserText::Hidden | UserText::Bash(BashBlock::Output { .. }) | UserText::Task(_) | UserText::Peer(_) => None,
    }
}

/// A rename or AI title that is wholly a slash-command echo, as `/x args`; prose quoting the tags stays whole.
fn title_text(title: &str) -> String {
    let t = title.trim();
    let echo = t.starts_with("<command-") && only_echo_tags(t);
    echo.then(|| command_label(t)).flatten().unwrap_or_else(|| title.to_string())
}

/// Whether `s` is nothing but Claude Code's command-echo tag blocks (`<command-…>`, `<skill-format>`) and whitespace.
fn only_echo_tags(mut s: &str) -> bool {
    loop {
        s = s.trim_start();
        let Some(rest) = s.strip_prefix('<') else { return s.is_empty() };
        let Some((tag, _)) = rest.split_once('>') else { return false };
        if !tag.starts_with("command-") && tag != "skill-format" {
            return false;
        }
        let Some(end) = rest.find(&format!("</{tag}>")) else { return false };
        s = &rest[end + tag.len() + 3..];
    }
}

/// A session's title on one line, untruncated: its name, else its latest prompt.
pub(crate) fn pick_title(name: Option<&str>, latest_prompt: Option<&str>) -> String {
    let title = [name, latest_prompt].into_iter().flatten().map(str::trim).find(|t| !t.is_empty());
    one_line(title.unwrap_or("(untitled)"))
}

/// Every run of whitespace, line breaks included, as one space.
pub(crate) fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn truncate_title(s: String) -> String {
    let collapsed = one_line(&s);
    if collapsed.chars().count() <= TITLE_MAX_CHARS {
        collapsed
    } else {
        let truncated: String = collapsed.chars().take(TITLE_MAX_CHARS - 1).collect();
        format!("{}…", truncated)
    }
}

/// "2m", "3h", "5d" relative time string.
/// How many times each tool was called in these events, by raw name. Every line counts, rewound
/// branches included, because global find's `tool:` filter matches them too.
pub fn tool_call_counts(events: &[Event]) -> std::collections::HashMap<String, usize> {
    let mut counts = std::collections::HashMap::new();
    for ev in events {
        if let Event::Assistant(a) = ev {
            for b in &a.message.content {
                if let super::event::Block::ToolUse { name, .. } = b {
                    *counts.entry(name.clone()).or_insert(0) += 1;
                }
            }
        }
    }
    counts
}

pub fn relative_time(t: SystemTime) -> String {
    let now = SystemTime::now();
    let dur = now.duration_since(t).unwrap_or_default();
    let secs = dur.as_secs();
    if secs < 60 {
        return format!("{}s", secs);
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{}m", mins);
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{}h", hours);
    }
    let days = hours / 24;
    format!("{}d", days)
}

/// "48k", "1.2M" compact token count.
pub fn compact_tokens(n: u64) -> String {
    if n < 1_000 {
        format!("{}", n)
    } else if n < 1_000_000 {
        format!("{}k", n / 1_000)
    } else {
        format!("{:.1}M", (n as f64) / 1_000_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::event::{
        AiTitleEvent, AssistantEvent, AssistantMessage, Block, CustomTitleEvent, ForkedFrom,
        Message, MessageContent, Usage, UserEvent,
    };
    use chrono::{TimeZone, Utc};
    use std::time::UNIX_EPOCH;

    fn assistant_with_usage(input: u64, cache_creation: u64, cache_read: u64) -> Event {
        Event::Assistant(AssistantEvent {
            uuid: Some(uuid::Uuid::new_v4()),
            parent_uuid: None,
            timestamp: Some(Utc::now()),
            is_sidechain: false,
            message: AssistantMessage {
                id: None,
                model: Some("claude-opus-4-8".into()),
                stop_reason: None,
                content: vec![],
                usage: Some(Usage {
                    input_tokens: input,
                    output_tokens: 0,
                    cache_creation_input_tokens: cache_creation,
                    cache_read_input_tokens: cache_read,
                }),
            },
            cwd: None, git_branch: None, forked_from: None, request_session_id: None,
            is_api_error: false,
            effort: None,
            per_turn_effort: None,
            attribution_skill: None,
            version: None,
        })
    }

    fn user(text: &str, meta: bool) -> Event {
        Event::User(UserEvent {
            uuid: Some(uuid::Uuid::new_v4()),
            parent_uuid: None,
            timestamp: Some(Utc::now()),
            is_sidechain: false,
            is_meta: Some(meta),
            is_compact_summary: None,
            message: Message {
                role: Some("user".into()),
                content: MessageContent::Text(text.into()),
            },
            tool_use_result: None,
            cwd: None, git_branch: None, forked_from: None,
            interrupted_message_id: None,
            prompt_source: None,
            merged_send_uuids: Vec::new(),
            version: None,
        })
    }

    /// A user event carrying a specific branch (and cwd), for branch tests.
    fn user_on_branch(text: &str, branch: &str) -> Event {
        let mut ev = user(text, false);
        if let Event::User(u) = &mut ev {
            u.git_branch = Some(branch.to_string());
        }
        ev
    }

    #[test]
    fn git_branch_is_the_most_recent_one() {
        // A session outlives checkouts: Claude Code stamps gitBranch on every
        // line, and the useful answer is where it ended up, not where it began.
        let events = vec![
            user_on_branch("start", "feat/one"),
            user_on_branch("later", "main"),
            user_on_branch("latest", "fix/two"),
        ];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/tmp/x.jsonl"),
            "proj".into(),
            SystemTime::UNIX_EPOCH,
        );
        assert_eq!(s.git_branch.as_deref(), Some("fix/two"));
    }

    fn reply_on(model: &str, effort: Option<&str>, per_turn: Option<&str>, sidechain: bool) -> Event {
        let Event::Assistant(mut a) = assistant_with_usage(1, 0, 0) else { unreachable!() };
        a.message.model = Some(model.into());
        a.effort = effort.map(Into::into);
        a.per_turn_effort = per_turn.map(Into::into);
        a.is_sidechain = sidechain;
        Event::Assistant(a)
    }

    #[test]
    fn the_model_and_effort_are_the_last_real_replys() {
        let ran = |events: &[Event]| {
            let s = summarize_events(events);
            (s.model, s.effort)
        };
        let named = |m: &str, e: Option<&str>| (Some(m.to_string()), e.map(str::to_string));
        assert_eq!(ran(&[user("hi", false)]), (None, None), "no reply yet");
        let switched = [reply_on("claude-sonnet-5-5", Some("low"), None, false), reply_on("claude-opus-5-5", Some("high"), None, false)];
        assert_eq!(ran(&switched), named("claude-opus-5-5", Some("high")), "a /model switch: the latest wins");
        let per_turn = [reply_on("claude-opus-5-5", Some("high"), Some("max"), false)];
        assert_eq!(ran(&per_turn), named("claude-opus-5-5", Some("max")), "a turn's own effort over the session's");
        let older = [reply_on("claude-opus-5-5", Some("high"), None, false), reply_on("claude-fable-5-2", None, None, false)];
        assert_eq!(ran(&older), named("claude-fable-5-2", None), "the effort goes with its reply");
        let tail = [
            reply_on("claude-opus-5-5", Some("high"), None, false),
            reply_on("claude-haiku-5-5", Some("low"), None, true),
            reply_on("<synthetic>", None, None, false),
            reply_on("", None, None, false),
        ];
        assert_eq!(ran(&tail), named("claude-opus-5-5", Some("high")), "never a subagent's, an API error's or a blank one");
    }

    #[test]
    fn detached_and_empty_branches_dont_erase_the_last_real_one() {
        let events = vec![
            user_on_branch("start", "feat/one"),
            user_on_branch("detached", "HEAD"),
            user_on_branch("blank", ""),
        ];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/tmp/x.jsonl"),
            "proj".into(),
            SystemTime::UNIX_EPOCH,
        );
        assert_eq!(s.git_branch.as_deref(), Some("feat/one"));
    }

    #[test]
    fn custom_title_wins() {
        let events = vec![
            Event::AiTitle(AiTitleEvent { ai_title: "ai-one".into() }),
            Event::CustomTitle(CustomTitleEvent { custom_title: "custom".into() }),
            user("a user message", false),
        ];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.title, "custom");
        assert!(!s.has_generated_title, "the user chose it");
    }

    #[test]
    fn last_custom_title_wins() {
        // Claude Code appends a fresh custom-title event on every /rename, so the
        // CURRENT title is the most recent one. An early stray title (here, a
        // local-command echo that got captured) must not win.
        let events = vec![
            Event::CustomTitle(CustomTitleEvent {
                custom_title: "<local-command-caveat>old garbage".into(),
            }),
            user("a user message", false),
            Event::CustomTitle(CustomTitleEvent { custom_title: "stripe-branch".into() }),
        ];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.title, "stripe-branch");
    }

    #[test]
    fn the_ai_title_names_the_session_and_the_latest_prompt_stays_beside_it() {
        let events = vec![
            user("an opening question", false),
            Event::AiTitle(AiTitleEvent { ai_title: "ai-one".into() }),
            user("a follow-up", false),
        ];
        let s = summarize(&events, uuid::Uuid::new_v4(), PathBuf::from("/x.jsonl"), "proj".into(), UNIX_EPOCH);
        assert_eq!((s.title.as_str(), s.latest_prompt.as_deref()), ("ai-one", Some("a follow-up")));
        assert!(s.has_generated_title);
    }

    #[test]
    fn last_user_message_used() {
        let events = vec![user("first msg", false), user("last msg", false)];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.title, "last msg");
        assert!(!s.has_generated_title, "a prompt is no title");
    }

    #[test]
    fn meta_user_message_skipped() {
        let events = vec![user("a meta thing", true), user("real user", false)];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.title, "real user");
    }

    #[test]
    fn last_event_at_is_last_real_turn_ignoring_title() {
        let t1 = Utc.timestamp_opt(1_000, 0).unwrap();
        let t2 = Utc.timestamp_opt(2_000, 0).unwrap();
        let mut u = match user("hi", false) {
            Event::User(u) => u,
            _ => unreachable!(),
        };
        u.timestamp = Some(t1);
        let mut a = match assistant_with_usage(1, 1, 1) {
            Event::Assistant(a) => a,
            _ => unreachable!(),
        };
        a.timestamp = Some(t2);
        // A trailing /rename custom-title line must NOT count as activity.
        let events = vec![
            Event::User(u),
            Event::Assistant(a),
            Event::CustomTitle(CustomTitleEvent { custom_title: "renamed".into() }),
        ];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.last_event_at, Some(SystemTime::from(t2)));
    }

    #[test]
    fn last_event_at_ignores_meta_user() {
        let t1 = Utc.timestamp_opt(1_000, 0).unwrap();
        let t2 = Utc.timestamp_opt(2_000, 0).unwrap();
        let mut real = match user("real", false) {
            Event::User(u) => u,
            _ => unreachable!(),
        };
        real.timestamp = Some(t1);
        let mut meta = match user("meta", true) {
            Event::User(u) => u,
            _ => unreachable!(),
        };
        meta.timestamp = Some(t2);
        let s = summarize(
            &[Event::User(real), Event::User(meta)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.last_event_at, Some(SystemTime::from(t1)));
    }

    #[test]
    fn last_event_at_none_when_no_turns() {
        let s = summarize(
            &[Event::CustomTitle(CustomTitleEvent { custom_title: "x".into() })],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.last_event_at, None);
    }

    fn assistant_stop(reason: &str, sidechain: bool) -> Event {
        let mut a = match assistant_with_usage(1, 1, 1) {
            Event::Assistant(a) => a,
            _ => unreachable!(),
        };
        a.message.stop_reason = Some(reason.into());
        a.is_sidechain = sidechain;
        Event::Assistant(a)
    }

    #[test]
    fn awaiting_input_true_when_last_turn_is_assistant_end_turn() {
        let s = summarize(
            &[user("hi", false), assistant_stop("end_turn", false)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert!(s.awaiting_input);
    }

    #[test]
    fn awaiting_input_false_when_last_turn_is_user() {
        let s = summarize(
            &[assistant_stop("end_turn", false), user("hi", false)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert!(!s.awaiting_input, "user spoke last → claude's turn (mid-turn)");
    }

    #[test]
    fn awaiting_input_false_when_assistant_still_using_tools() {
        let s = summarize(
            &[assistant_stop("tool_use", false)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert!(!s.awaiting_input, "pending tool_use → mid-turn");
    }

    #[test]
    fn awaiting_input_true_for_a_pending_question() {
        // Same rule as the cheap tail probe: AskUserQuestion stops with
        // `tool_use` but parks on the user, so it is "your turn". Both paths
        // feed the sidebar (`act?.awaiting ?? s.awaiting_input`), so they must
        // agree — this pins the full-parse side.
        let ev = Event::Assistant(AssistantEvent {
            uuid: Some(uuid::Uuid::new_v4()),
            parent_uuid: None,
            timestamp: Some(Utc::now()),
            is_sidechain: false,
            message: AssistantMessage {
                id: None,
                model: Some("claude".into()),
                stop_reason: Some("tool_use".into()),
                content: vec![Block::ToolUse {
                    id: "t1".into(),
                    name: "AskUserQuestion".into(),
                    input: serde_json::Value::Null,
                }],
                usage: None,
            },
            cwd: None,
            git_branch: None,
            forked_from: None,
            request_session_id: None,
            is_api_error: false,
            effort: None,
            per_turn_effort: None,
            attribution_skill: None,
            version: None,
        });
        let s = summarize(
            &[ev],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert!(s.awaiting_input, "pending question → your turn");
    }

    #[test]
    fn awaiting_input_false_when_only_a_subagent_finished() {
        // A sub-agent's end_turn doesn't mean the main agent is done.
        let s = summarize(
            &[user("hi", false), assistant_stop("end_turn", true)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert!(!s.awaiting_input, "sidechain end_turn → main thread still working");
    }

    #[test]
    fn untitled_when_no_signal() {
        let events: Vec<Event> = vec![];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.title, "(untitled)");
    }

    #[test]
    fn forked_from_read_from_provenance() {
        let mut u = match user("hi", false) {
            Event::User(u) => u,
            _ => unreachable!(),
        };
        u.forked_from = Some(ForkedFrom { session_id: "src-session".into(), message_uuid: None });
        let s = summarize(
            &[Event::User(u)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.forked_from.as_deref(), Some("src-session"));

        // A non-derived session leaves it None.
        let plain = summarize(
            &[user("hi", false)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(plain.forked_from, None);
    }

    #[test]
    fn forked_from_message_read_from_provenance() {
        let mut u = match user("hi", false) {
            Event::User(u) => u,
            _ => unreachable!(),
        };
        u.forked_from = Some(ForkedFrom {
            session_id: "src-session".into(),
            message_uuid: Some("msg-7".into()),
        });
        let s = summarize(
            &[Event::User(u)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.forked_from.as_deref(), Some("src-session"));
        assert_eq!(s.forked_from_message.as_deref(), Some("msg-7"));

        // No provenance => both None.
        let plain = summarize(
            &[user("hi", false)],
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(plain.forked_from_message, None);
    }

    #[test]
    fn forked_from_message_is_the_deepest_copied_turn() {
        // Every copied line carries forkedFrom with its OWN original uuid, so the
        // fork POINT is the deepest (last) copied message, not the first.
        let mk = |msg: &str| {
            let mut u = match user("x", false) {
                Event::User(u) => u,
                _ => unreachable!(),
            };
            u.forked_from =
                Some(ForkedFrom { session_id: "src".into(), message_uuid: Some(msg.into()) });
            Event::User(u)
        };
        let events = vec![mk("first-copied"), mk("deepest-copied")];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "p".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.forked_from.as_deref(), Some("src"));
        assert_eq!(
            s.forked_from_message.as_deref(),
            Some("deepest-copied"),
            "fork point is the deepest copied message"
        );
    }

    /// A `--fork-session` fork as Claude Code 2.1.337 writes it: the `derived-from` line, the copied messages with
    /// their own uuids (ending on a `prompt_snapshot` attachment), then the fork's, the first an image with no
    /// caption; `rename_at` puts a `/rename` after that many lines.
    fn derived_fork_lines(rename_at: Option<usize>) -> Vec<Event> {
        let uuid = |n: u8| format!("00000000-0000-0000-0000-0000000000{n:02}");
        let user = |n: u8, content: &str| format!(r#"{{"type":"user","uuid":"{}","message":{{"role":"user","content":{content}}}}}"#, uuid(n));
        let text = |t: &str| format!("\"{t}\"");
        let reply = |n: u8| format!(r#"{{"type":"assistant","uuid":"{}","message":{{"role":"assistant","content":[{{"type":"text","text":"ok"}}]}}}}"#, uuid(n));
        let parent = "00000000-0000-0000-0000-00000000000b";
        let mut lines = vec![
            format!(r#"{{"type":"derived-from","sessions":[{{"id":"00000000-0000-0000-0000-00000000000a","via":"fork"}},{{"id":"{parent}","via":"fork"}}]}}"#),
            user(1, &text("copied prompt")),
            reply(2),
            format!(r#"{{"type":"attachment","uuid":"{}","attachment":{{"type":"prompt_snapshot"}}}}"#, uuid(3)),
            user(4, r#"[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}]"#),
            reply(5),
            user(6, &text("/compact")),
            user(7, &text("typed later")),
        ];
        if let Some(at) = rename_at {
            lines.insert(at + 1, r#"{"type":"custom-title","customTitle":"renamed"}"#.to_owned());
        }
        lines.iter().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
    }

    #[test]
    fn a_derived_from_line_is_read_for_the_store_and_leaves_the_summary_unforked() {
        let events = derived_fork_lines(None);
        let s = summarize_events(&events);
        assert_eq!((s.forked_from, s.forked_from_message, s.fork_boundary, s.fork_label), (None, None, None, None));
        let d = derived_fork(&events, Uuid::nil()).unwrap();
        let u = |n: u128| Uuid::from_u128(n);
        assert_eq!(d.parent, u(0xb), "the last source is the direct parent");
        assert_eq!(&*d.messages, [u(1), u(2), u(4), u(5), u(6), u(7)], "user and assistant lines, an image-only one too");
        assert_eq!(d.copied_through, None, "a parent the line names needs no copied reply to vouch for it");
        assert!(derived_fork(&[stamped("other", None)], Uuid::nil()).is_none());
    }

    fn line(l: String) -> Event {
        serde_json::from_str(&l).unwrap_or_else(|e| panic!("{l}: {e}"))
    }

    fn prompt(n: u128) -> Event {
        line(format!(r#"{{"type":"user","uuid":"{}","message":{{"role":"user","content":"p{n}"}}}}"#, Uuid::from_u128(n)))
    }

    /// Reply `n`, naming `author` as a `--fork-session` fork's copy of it does.
    fn reply(n: u128, author: Option<u128>) -> Event {
        let author = author.map_or(String::new(), |a| format!(r#""requestSessionId":"{}","#, Uuid::from_u128(a)));
        line(format!(r#"{{"type":"assistant","uuid":"{}",{author}"message":{{"role":"assistant","content":[]}}}}"#, Uuid::from_u128(n)))
    }

    /// Reply `n` as the cut line of a ccm fork of `source`.
    fn stamped_reply(n: u128, source: u128) -> Event {
        let (n, source) = (Uuid::from_u128(n), Uuid::from_u128(source));
        let ff = format!(r#""forkedFrom":{{"sessionId":"{source}","messageUuid":"{n}"}}"#);
        line(format!(r#"{{"type":"assistant","uuid":"{n}",{ff},"message":{{"role":"assistant","content":[]}}}}"#))
    }

    #[test]
    fn a_fork_without_a_derived_from_line_takes_its_parent_from_its_last_copied_reply() {
        let u = |n: u128| Uuid::from_u128(n);
        let (root, fork_a, me) = (0xa, 0xb, 0xc);
        let fork_of_fork = [prompt(1), reply(2, Some(root)), prompt(3), reply(4, Some(fork_a)), prompt(5), reply(6, None)];
        let d = derived_fork(&fork_of_fork, u(me)).unwrap();
        assert_eq!((d.parent, d.copied_through), (u(fork_a), Some(3)), "the nearest ancestor that wrote a reply");
        assert_eq!(&*d.messages, [1, 2, 3, 4, 5, 6].map(u));

        let names_itself = [prompt(1), reply(2, Some(root)), prompt(3), reply(4, Some(me))];
        assert_eq!(derived_fork(&names_itself, u(me)).map(|d| (d.parent, d.copied_through)), Some((u(root), Some(1))));
        assert!(derived_fork(&[prompt(1), reply(2, None)], u(me)).is_none(), "a session that copied no reply");

        let ccm_fork_of_fork_a = [prompt(1), reply(2, Some(root)), stamped_reply(4, fork_a), prompt(5)];
        assert!(derived_fork(&ccm_fork_of_fork_a, u(me)).is_none(), "a ccm fork's stamp names its parent, not the replies it copied");
    }

    /// A `--fork-session` fork of a ccm fork copies the ccm fork's stamp along with the replies the ccm fork wrote.
    #[test]
    fn a_reply_copied_after_an_inherited_stamp_names_the_parent() {
        let u = |n: u128| Uuid::from_u128(n);
        let (root, ccm_fork, me) = (0xa, 0xb, 0xc);
        let cli_fork_of_ccm_fork = [prompt(1), stamped_reply(2, root), prompt(3), reply(4, Some(ccm_fork)), prompt(5), reply(6, None)];
        let d = derived_fork(&cli_fork_of_ccm_fork, u(me)).unwrap();
        assert_eq!((d.parent, d.copied_through), (u(ccm_fork), Some(3)), "the ccm fork wrote reply 4, after its own stamp");
    }

    #[test]
    fn a_derived_forks_labels_are_those_a_cut_after_each_message_would_get() {
        for rename_at in [None, Some(0), Some(2), Some(5)] {
            let events = derived_fork_lines(rename_at);
            let d = derived_fork(&events, Uuid::nil()).unwrap();
            for (i, m) in d.messages.iter().enumerate() {
                let run = d.labels.iter().rposition(|(from, _)| *from as usize <= i).unwrap();
                let at = events.iter().position(|e| e.uuid() == Some(*m)).unwrap();
                assert_eq!(d.labels[run].1, fork_label_of(&events[at + 1..]), "rename after {rename_at:?}, cut after {m}");
            }
        }
    }

    fn stamped(session: &str, msg: Option<&str>) -> Event {
        let mut u = match user("x", false) {
            Event::User(u) => u,
            _ => unreachable!(),
        };
        u.forked_from = Some(ForkedFrom { session_id: session.into(), message_uuid: msg.map(Into::into) });
        Event::User(u)
    }

    fn summarize_events(events: &[Event]) -> SessionSummary {
        summarize(events, uuid::Uuid::new_v4(), PathBuf::from("/x.jsonl"), "p".into(), UNIX_EPOCH)
    }

    #[test]
    fn a_fork_of_a_fork_names_its_direct_parent_and_that_parents_message() {
        let s = summarize_events(&[
            stamped("grandparent", Some("gp-msg")),
            user("added in the parent", false),
            stamped("parent", Some("parent-msg")),
        ]);
        assert_eq!(s.forked_from.as_deref(), Some("parent"));
        assert_eq!(s.forked_from_message.as_deref(), Some("parent-msg"));
    }

    #[test]
    fn a_stamp_on_every_copied_line_gives_the_last_lines_message() {
        let s = summarize_events(&[
            stamped("src", Some("m1")),
            stamped("src", Some("m2")),
            stamped("src", Some("m3")),
            user("typed in the fork", false),
        ]);
        assert_eq!(s.forked_from.as_deref(), Some("src"));
        assert_eq!(s.forked_from_message.as_deref(), Some("m3"));
    }

    #[test]
    fn a_last_stamp_without_a_message_does_not_keep_an_earlier_one() {
        let s = summarize_events(&[stamped("grandparent", Some("gp-msg")), stamped("parent", None)]);
        assert_eq!(s.forked_from.as_deref(), Some("parent"));
        assert_eq!(s.forked_from_message, None);
    }

    #[test]
    fn context_tokens_uses_last_turn_full_input() {
        // total_tokens reflects the current context-window size: the LAST real
        // assistant turn's full request input (input + cache_creation +
        // cache_read), not a cumulative sum across turns.
        let events = vec![
            assistant_with_usage(100, 50, 200), // earlier turn — ignored
            assistant_with_usage(10, 5, 700),   // last turn → 10 + 5 + 700 = 715
        ];
        let s = summarize(
            &events,
            uuid::Uuid::new_v4(),
            PathBuf::from("/x.jsonl"),
            "proj".into(),
            UNIX_EPOCH,
        );
        assert_eq!(s.total_tokens, 715);
    }

    #[test]
    fn an_all_zero_usage_line_keeps_the_last_context_size() {
        let s = summarize_events(&[linked("reply", 1, None, 715), linked("reply", 2, Some(1), 0)]);
        assert_eq!(s.total_tokens, 715);
        assert_eq!(summarize_events(&[assistant_with_usage(0, 0, 0)]).total_tokens, 0);
    }

    /// A line `n` hanging off line `parent` (`None` for a root), shaped as Claude Code writes it.
    fn linked(kind: &str, n: u8, parent: Option<u8>, context: u64) -> Event {
        let id = |n: u8| format!("\"00000000-0000-0000-0000-0000000000{n:02x}\"");
        let parent = parent.map_or("null".to_string(), id);
        let head = format!(r#""uuid":{},"parentUuid":{parent},"timestamp":"2026-12-15T10:00:00Z""#, id(n));
        let line = match kind {
            "prompt" => format!(r#"{{"type":"user",{head},"message":{{"role":"user","content":"go on"}}}}"#),
            "boundary" => format!(r#"{{"type":"system","subtype":"compact_boundary",{head},"content":"Conversation compacted"}}"#),
            "summary" => format!(
                r#"{{"type":"user",{head},"isCompactSummary":true,"message":{{"role":"user","content":"This session is being continued"}}}}"#
            ),
            _ => format!(
                r#"{{"type":"assistant",{head},"message":{{"role":"assistant","model":"claude-opus-5-5","content":[],"usage":{{"input_tokens":{context},"output_tokens":3,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}}}}"#
            ),
        };
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    fn a_compaction_with_no_measured_reply_yet_holds_no_context() {
        let before = [linked("prompt", 1, None, 0), linked("reply", 2, Some(1), 150_000)];
        let compacted = [linked("boundary", 3, None, 0), linked("summary", 4, Some(3), 0)];
        let events: Vec<Event> = before.iter().chain(&compacted).cloned().collect();
        assert_eq!(summarize_events(&events).total_tokens, 0, "the transcript's active segment has no reply yet");
        let mut zero = events.clone();
        zero.extend([linked("prompt", 5, Some(4), 0), linked("reply", 6, Some(5), 0)]);
        assert_eq!(summarize_events(&zero).total_tokens, 0, "an all-zero reply measures nothing after the boundary either");
    }

    #[test]
    fn a_measured_reply_after_a_compaction_sets_the_context() {
        let events = [
            linked("prompt", 1, None, 0),
            linked("reply", 2, Some(1), 150_000),
            linked("boundary", 3, None, 0),
            linked("summary", 4, Some(3), 0),
            linked("prompt", 5, Some(4), 0),
            linked("reply", 6, Some(5), 12_000),
        ];
        assert_eq!(summarize_events(&events).total_tokens, 12_000);
    }

    #[test]
    fn a_rewind_reads_the_active_branch_not_the_abandoned_one() {
        let base = [linked("prompt", 1, None, 0), linked("reply", 2, Some(1), 40_000)];
        // The abandoned branch is written first; the rewound one re-prompts off reply 2.
        let abandoned = [linked("prompt", 3, Some(2), 0), linked("reply", 4, Some(3), 90_000)];
        let active = linked("prompt", 5, Some(2), 0);
        let mut events: Vec<Event> = base.iter().chain(&abandoned).cloned().collect();
        events.push(active.clone());
        assert_eq!(summarize_events(&events).total_tokens, 40_000, "before the new branch's reply, the fork point's");
        events.push(linked("reply", 6, Some(5), 55_000));
        assert_eq!(summarize_events(&events).total_tokens, 55_000);
        // An abandoned branch's line written after the active reply never outranks the leaf's branch.
        events.extend([linked("reply", 7, Some(4), 95_000), linked("prompt", 8, Some(6), 0)]);
        assert_eq!(summarize_events(&events).total_tokens, 55_000);
    }

    #[test]
    fn truncate_long_title() {
        let long = "x".repeat(100);
        let out = truncate_title(long);
        assert!(out.ends_with('…'));
        assert_eq!(out.chars().count(), TITLE_MAX_CHARS);
    }

    #[test]
    fn compact_tokens_works() {
        assert_eq!(compact_tokens(500), "500");
        assert_eq!(compact_tokens(48_000), "48k");
        assert_eq!(compact_tokens(1_234_000), "1.2M");
    }

    #[test]
    fn tool_call_counts_tally_every_call_by_name() {
        let line = |content: &str| -> Event {
            serde_json::from_str(&format!(
                r#"{{"type":"assistant","uuid":"00000000-0000-0000-0000-00000000000{}","message":{{"role":"assistant","content":{content}}}}}"#,
                content.len() % 10
            ))
            .unwrap()
        };
        let events = vec![
            line(r#"[{"type":"tool_use","id":"a","name":"Bash","input":{}}]"#),
            line(r#"[{"type":"text","text":"hi"},{"type":"tool_use","id":"b","name":"Bash","input":{}},{"type":"tool_use","id":"c","name":"mcp__srv__run","input":{}}]"#),
            line(r#"[{"type":"text","text":"no tools here"}]"#),
        ];
        let counts = tool_call_counts(&events);
        assert_eq!(counts.get("Bash"), Some(&2));
        assert_eq!(counts.get("mcp__srv__run"), Some(&1));
        assert_eq!(counts.len(), 2, "text blocks count for nothing");
    }

    /// Events from raw jsonl lines, in the shapes Claude Code actually writes.
    fn lines(raw: &[&str]) -> Vec<Event> {
        raw.iter().map(|l| serde_json::from_str(l).expect("valid line")).collect()
    }

    fn title_of(events: &[Event]) -> String {
        summarize(events, uuid::Uuid::new_v4(), PathBuf::from("/x.jsonl"), "proj".into(), UNIX_EPOCH).title
    }

    const PROMPT_A: &str = r#"{"type":"user","message":{"role":"user","content":"first question"}}"#;

    #[test]
    fn a_prompt_newer_than_the_last_prompt_line_wins() {
        // Claude Code flushes `last-prompt` periodically; a session can stop before it records the final prompt.
        let events = lines(&[
            PROMPT_A,
            r#"{"type":"last-prompt","leafUuid":"00000000-0000-0000-0000-000000000001","lastPrompt":"first question"}"#,
            r#"{"type":"user","message":{"role":"user","content":"what is the translation of their latest message"}}"#,
        ]);
        assert_eq!(title_of(&events), "what is the translation of their latest message");
    }

    #[test]
    fn every_kind_of_prompt_counts() {
        let cases = [
            (r#"{"type":"user","message":{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}},{"type":"text","text":"[Image #1] it shows like this"}]}}"#, "[Image #1] it shows like this"),
            (r#"{"type":"user","message":{"role":"user","content":"<command-message>deploy</command-message>\n<command-name>/deploy</command-name>\n<command-args>gateway</command-args>"}}"#, "/deploy gateway"),
            (r#"{"type":"user","message":{"role":"user","content":"<bash-input>git status</bash-input>"}}"#, "! git status"),
            (r#"{"type":"user","message":{"role":"user","content":"Explain <bash-stderr>permission denied</bash-stderr>"}}"#, "Explain <bash-stderr>permission denied</bash-stderr>"),
            (r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"typed while it worked"}}"#, "typed while it worked"),
            (r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":[{"type":"text","text":"queued with blocks"}]}}"#, "queued with blocks"),
        ];
        for (line, want) in cases {
            assert_eq!(title_of(&lines(&[PROMPT_A, line])), want, "for {line}");
        }
    }

    #[test]
    fn lines_that_are_not_prompts_do_not_replace_the_last_one() {
        let not_prompts = [
            r#"{"type":"user","message":{"role":"user","content":"<task-notification>\n<task-id>x</task-id>\n</task-notification>"}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#,
            r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to Opus</local-command-stdout>"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"<bash-stdout>ok</bash-stdout><bash-stderr></bash-stderr>"}}"#,
            r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"Base directory for this skill"}}"#,
            r#"{"type":"user","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued from a previous conversation"}}"#,
            r#"{"type":"user","isSidechain":true,"message":{"role":"user","content":"subagent prompt"}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"out"}]}}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"<task-notification>\n<task-id>y</task-id>\n</task-notification>"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"Another Claude session sent a message:\n<teammate-message teammate_id=\"greeter\" color=\"blue\">\n{\"type\":\"idle_notification\",\"result\":\"HELLO\"}\n</teammate-message>\n\nThis came from another Claude session."}}"#,
            r#"{"type":"user","origin":{"kind":"peer"},"message":{"role":"user","content":"Another Claude session sent a message:\n<cross-session-message from=\"uds:/tmp/s.sock\" from-name=\"e8\">\nhi\n</cross-session-message>"}}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"<agent-message from=\"a1\">\ndone\n</agent-message>"}}"#,
        ];
        for line in not_prompts {
            assert_eq!(title_of(&lines(&[PROMPT_A, line])), "first question", "for {line}");
        }
    }

    #[test]
    fn a_prompt_that_starts_with_a_tag_names_the_session() {
        for text in ["<div> why is this misaligned?", "<script>alert(1)</script> & more", "<pasted_content>a log</pasted_content> what broke?"] {
            assert_eq!(title_of(&lines(&[PROMPT_A, &typed(text)])), text);
            assert_eq!(title_of(&lines(&[&typed(text)])), text, "the only prompt");
            let s = fork_of(&[STAMP, &typed(text)]);
            assert_eq!(s.fork_label.as_deref(), Some(text), "a fork's first typed prompt");
        }
    }

    fn heading_of(raw: &[&str]) -> (String, Option<String>) {
        let h = Naming::of(&lines(raw)).heading();
        (h.title, h.latest_prompt)
    }

    fn title_line(kind: &str, key: &str, text: &str) -> String {
        serde_json::json!({ "type": kind, key: text }).to_string()
    }

    #[test]
    fn a_command_echo_reads_as_the_command_in_prompts_and_titles() {
        let echoes = [
            ("<command-message>deploy</command-message>\n<command-name>/deploy</command-name>\n<command-args>gateway</command-args>", "/deploy gateway"),
            ("<command-name>/clear</command-name>\n<command-message>clear</command-message>\n<command-args></command-args>", "/clear"),
            ("<command-message>swarm</command-message>\n<command-name>/swarm</command-name>\n<command-args>audit</command-args>\n<skill-format>true</skill-format>", "/swarm audit"),
        ];
        for (echo, want) in echoes {
            assert_eq!(heading_of(&[&typed(echo)]), (want.to_string(), Some(want.to_string())), "a prompt: {echo}");
            for (kind, key) in [("custom-title", "customTitle"), ("ai-title", "aiTitle")] {
                let (title, _) = heading_of(&[PROMPT_A, &title_line(kind, key, echo)]);
                assert_eq!(title, want, "a {kind}: {echo}");
            }
        }
    }

    #[test]
    fn prose_quoting_command_tags_keeps_its_full_text() {
        let quoting = [
            "Compare <bash-stderr>err</bash-stderr> with <command-name>/clear</command-name>",
            "what does <command-name>/clear</command-name> mean",
            "  why <command-message>x</command-message> and <command-args>y</command-args>?",
        ];
        for text in quoting {
            let t = text.trim().to_string();
            assert_eq!(heading_of(&[&typed(text)]), (t.clone(), Some(t)), "a prompt: {text}");
        }
        let opens_with_echo = [
            "<command-name>/clear</command-name> wipes the context, right?",
            "<command-name>/clear</command-name><p>What does this do?</p>",
        ];
        for text in quoting.into_iter().chain(opens_with_echo) {
            for (kind, key) in [("custom-title", "customTitle"), ("ai-title", "aiTitle")] {
                let (title, prompt) = heading_of(&[PROMPT_A, &title_line(kind, key, text)]);
                assert_eq!((title.as_str(), prompt.as_deref()), (text, Some("first question")), "a {kind}: {text}");
            }
        }
    }

    #[test]
    fn the_last_prompt_line_is_only_a_fallback() {
        let events = lines(&[
            r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>noise</local-command-stdout>"}}"#,
            r#"{"type":"last-prompt","leafUuid":"00000000-0000-0000-0000-000000000001","lastPrompt":"recorded only here"}"#,
        ]);
        assert_eq!(title_of(&events), "recorded only here", "used when the conversation has no readable prompt");
    }

    #[test]
    fn appended_lines_change_the_heading_only_as_the_full_rule_would() {
        let prompt = r#"{"type":"user","message":{"role":"user","content":"a newer prompt"}}"#;
        let ai = r#"{"type":"ai-title","aiTitle":"Generated name"}"#;
        let rename = r#"{"type":"custom-title","customTitle":"renamed"}"#;
        let record = r#"{"type":"last-prompt","leafUuid":"00000000-0000-0000-0000-000000000001","lastPrompt":"an older prompt"}"#;
        let after = |opened: &[&str], batches: &[&[&str]]| {
            let mut naming = Naming::of(&lines(opened));
            batches.iter().for_each(|b| naming.extend(&lines(b)));
            let h = naming.heading();
            (h.title, h.latest_prompt)
        };
        let both = |t: &str, p: &str| (t.to_string(), Some(p.to_string()));

        assert_eq!(after(&[PROMPT_A], &[&[prompt]]), both("a newer prompt", "a newer prompt"));
        assert_eq!(after(&[PROMPT_A], &[&[ai]]), both("Generated name", "first question"), "the ai-title lands after its prompt");
        assert_eq!(after(&[PROMPT_A, ai], &[&[prompt]]), both("Generated name", "a newer prompt"));
        assert_eq!(after(&[PROMPT_A, rename], &[&[ai, prompt]]), both("renamed", "a newer prompt"), "a /rename outranks it");
        assert_eq!(after(&[PROMPT_A, ai], &[&[rename]]), both("renamed", "first question"));
        assert_eq!(after(&[PROMPT_A], &[&[record]]), both("first question", "first question"), "a lagging record never counts");
        assert_eq!(after(&[PROMPT_A], &[&[r#"{"type":"ai-title","aiTitle":"  "}"#]]), both("first question", "first question"));
    }

    #[test]
    fn a_custom_title_still_outranks_the_latest_prompt() {
        let events = lines(&[
            r#"{"type":"custom-title","customTitle":"renamed"}"#,
            r#"{"type":"user","message":{"role":"user","content":"a newer prompt"}}"#,
        ]);
        assert_eq!(title_of(&events), "renamed");
    }

    const STAMP: &str = r#"{"type":"user","uuid":"00000000-0000-0000-0000-00000000000b","forkedFrom":{"sessionId":"parent","messageUuid":"00000000-0000-0000-0000-00000000000b"},"message":{"role":"user","content":"copied from the parent"}}"#;
    const RENAME: &str = r#"{"type":"custom-title","customTitle":"named fork"}"#;

    fn typed(text: &str) -> String {
        format!(r#"{{"type":"user","message":{{"role":"user","content":{}}}}}"#, serde_json::Value::String(text.into()))
    }

    fn fork_of(raw: &[&str]) -> SessionSummary {
        summarize_events(&lines(raw))
    }

    #[test]
    fn a_fork_with_nothing_after_the_boundary_has_a_boundary_and_no_label() {
        let s = fork_of(&[STAMP]);
        assert_eq!(s.fork_boundary.as_deref(), Some("00000000-0000-0000-0000-00000000000b"));
        assert_eq!(s.fork_label, None);
    }

    #[test]
    fn the_first_prompt_typed_after_the_boundary_is_the_label_and_stays() {
        let first = typed("why does the test hang?");
        let later = typed("now fix it");
        let s = fork_of(&[&typed("asked in the parent"), STAMP, &first, &later]);
        assert_eq!(s.fork_label.as_deref(), Some("why does the test hang?"));
        assert_eq!(s.title, "now fix it", "the title still follows the latest prompt");
    }

    #[test]
    fn commands_queued_prompts_and_tool_results_are_not_typed_prompts() {
        let skipped = [
            r#"{"type":"user","message":{"role":"user","content":"<command-message>deploy</command-message>\n<command-name>/deploy</command-name>"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"<bash-input>git status</bash-input>"}}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"typed while it worked"}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"T1","content":"ok"},{"type":"text","text":"beside a result"}]}}"#,
            r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"inserted by the system"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"Another Claude session sent a message:\n<agent-message from=\"a1\">\nreport\n</agent-message>\n\nThat other Claude session is an agent."}}"#,
        ];
        let first = typed("the real question");
        let mut raw = vec![STAMP];
        raw.extend(skipped);
        raw.push(&first);
        assert_eq!(fork_of(&raw).fork_label.as_deref(), Some("the real question"));
    }

    #[test]
    fn only_a_rename_after_the_boundary_labels_the_fork() {
        let prompt = typed("the fork's question");
        let inherited = fork_of(&[RENAME, STAMP, &prompt]);
        assert_eq!(inherited.fork_label.as_deref(), Some("the fork's question"), "the parent's rename is ignored");
        let own = fork_of(&[STAMP, &prompt, RENAME]);
        assert_eq!(own.fork_label.as_deref(), Some("named fork"), "a rename outranks the first prompt");
    }

    #[test]
    fn a_session_with_no_stamp_has_no_boundary_or_label() {
        let s = fork_of(&[&typed("hello"), RENAME]);
        assert_eq!(s.fork_boundary, None);
        assert_eq!(s.fork_label, None);
    }

    #[test]
    fn the_boundary_is_the_forks_own_id_even_when_the_stamp_names_another() {
        let s = fork_of(&[
            r#"{"type":"user","uuid":"00000000-0000-0000-0000-0000000000f1","forkedFrom":{"sessionId":"p","messageUuid":"00000000-0000-0000-0000-0000000000a1"},"message":{"role":"user","content":"a"}}"#,
            r#"{"type":"assistant","uuid":"00000000-0000-0000-0000-0000000000f2","forkedFrom":{"sessionId":"p","messageUuid":"00000000-0000-0000-0000-0000000000a2"},"message":{"role":"assistant","content":[]}}"#,
        ]);
        assert_eq!(s.fork_boundary.as_deref(), Some("00000000-0000-0000-0000-0000000000f2"));
        assert_eq!(s.forked_from_message.as_deref(), Some("00000000-0000-0000-0000-0000000000a2"));
    }

    #[test]
    fn a_title_is_the_name_else_the_latest_prompt() {
        assert_eq!(pick_title(Some("Named"), Some("prompt")), "Named");
        assert_eq!(pick_title(Some("  "), Some("prompt")), "prompt");
        assert_eq!(pick_title(None, Some("the\nprompt")), "the prompt");
        assert_eq!(pick_title(None, None), "(untitled)");
        assert_eq!(pick_title(None, Some(&"x".repeat(200))).chars().count(), 200, "the header shows it whole");
    }
}
