//! The scenarios' builders: fixed ids from a per-session number, turns on a fixed clock, and rows and transcripts
//! derived from the turns the way discovery derives them.

use std::collections::BTreeMap;

use ccm_domain::backend::chat::{ImageAttachment, PromptId};
use ccm_domain::backend::meta::MetaDoc;
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::{Block, FileChanges, ToolResult, Transcript, Turn, TurnKind, TurnStats};
use ccm_domain::details::{duration_from_turns, models_from_turns};
use ccm_domain::{LineageRefs, Provider, SessionId, SessionRow, SessionState};

use super::{LiveStart, ScenarioData};
use crate::fake::script::{Beat, DriverScript, Reply};

/// 2026-12-03T00:00:00Z: every scenario turn is stamped from here.
pub const BASE_MS: i64 = 1_796_256_000_000;

/// The model and effort a Claude reply records unless a scenario names others.
pub(super) const OPUS: &str = "claude-opus-4-5";

/// How far apart a session's turns are, and its sessions' first turns.
const TURN_GAP_MS: i64 = 60_000;
const SESSION_GAP_MS: i64 = 3_600_000;

/// Where a fake driver's clock starts: a day past the latest session's first turn (`ns % 1000` gaps), so what a scripted
/// CLI writes is always newer than every scenario turn.
pub const LIVE_CLOCK_MS: i64 = BASE_MS + 1000 * SESSION_GAP_MS + 86_400_000;

/// Session `ns`'s id, a UUID with `ns` in its first and last groups.
pub(super) fn sid(ns: u32) -> SessionId {
    SessionId::new(format!("{ns:08x}-5e55-4000-8000-{ns:012x}")).unwrap_or_else(|e| panic!("scenario ids are UUIDs: {e}"))
}

/// The n-th prompt a scenario sends on session `ns` (a client-minted id).
pub(super) fn prompt(ns: u32, n: u32) -> PromptId {
    PromptId(format!("{ns:08x}-0000-4000-a000-{n:012x}"))
}

/// The n-th line uuid (from 1) of session `ns`'s scenario file.
pub(super) fn line(ns: u32, n: u64) -> String {
    format!("{ns:08x}-0000-4000-8000-{n:012x}")
}

/// One session's turns, with ids and times from its number.
pub(super) struct Book {
    ns: u32,
    n: u64,
    /// Tool calls minted, for their ids.
    calls: u64,
    at: i64,
    turns: Vec<Turn>,
}

impl Book {
    pub(super) fn new(ns: u32) -> Book {
        Book { ns, n: 0, calls: 0, at: BASE_MS + i64::from(ns % 1000) * SESSION_GAP_MS, turns: Vec::new() }
    }

    /// The book's clock started `turns` turn gaps earlier, so a long book can end before its scenario's other sessions.
    pub(super) fn rewound(mut self, turns: usize) -> Book {
        self.at = self.at.saturating_sub(i64::try_from(turns).unwrap_or(i64::MAX).saturating_mul(TURN_GAP_MS));
        self
    }

    /// A new line uuid of this session's file.
    pub(super) fn uuid(&mut self) -> String {
        self.n += 1;
        line(self.ns, self.n)
    }

    /// A one-line turn of `kind`.
    pub(super) fn push(&mut self, kind: TurnKind) -> &mut Book {
        let uuid = self.uuid();
        self.at += TURN_GAP_MS;
        let turn = Turn {
            uuids: vec![uuid.clone()],
            fork_uuid: Some(uuid.clone()),
            uuid,
            sent_as: None,
            merged_uuids: Vec::new(),
            message_ids: Vec::new(),
            at_ms: Some(self.at),
            kind,
        };
        self.turns.push(turn);
        self
    }

    pub(super) fn user(&mut self, text: &str) -> &mut Book {
        self.push(TurnKind::User { text: text.to_owned(), images: Vec::new() })
    }

    /// A prompt with pasted images.
    pub(super) fn user_with(&mut self, text: &str, images: Vec<ImageAttachment>) -> &mut Book {
        self.push(TurnKind::User { text: text.to_owned(), images })
    }

    /// An assistant reply of one API message from Opus at high effort.
    pub(super) fn reply(&mut self, blocks: Vec<Block>) -> &mut Book {
        self.reply_as(OPUS, Some("high"), blocks)
    }

    /// An assistant reply of one API message: a line per block, and a result line after each call that has one.
    pub(super) fn reply_as(&mut self, model: &str, effort: Option<&str>, blocks: Vec<Block>) -> &mut Book {
        let message = format!("msg_{:08x}_{:06}", self.ns, self.n + 1);
        let (mut uuids, mut message_ids) = (Vec::new(), Vec::new());
        for block in &blocks {
            uuids.push(self.uuid());
            message_ids.push(message.clone());
            if let Block::ToolCall { result: Some(_), .. } = block {
                uuids.push(self.uuid());
            }
        }
        self.at += TURN_GAP_MS;
        let (Some(uuid), Some(last)) = (uuids.first().cloned(), uuids.last().cloned()) else { return self };
        let kind = TurnKind::Assistant { model: Some(model.to_owned()), effort: effort.map(str::to_owned), blocks };
        let turn =
            Turn { uuid, uuids, sent_as: None, merged_uuids: Vec::new(), message_ids, fork_uuid: Some(last), at_ms: Some(self.at), kind };
        self.turns.push(turn);
        self
    }

    /// A tool call with its result.
    pub(super) fn tool(&mut self, name: &str, input_json: &str, output: &str, is_error: bool) -> Block {
        let mut call = self.pending(name, input_json);
        if let Block::ToolCall { id, result, .. } = &mut call {
            *result = Some(ToolResult::text(id.clone(), output, is_error));
        }
        call
    }

    /// A tool call that never got a result, headed as the store heads it.
    pub(super) fn pending(&mut self, name: &str, input_json: &str) -> Block {
        self.calls += 1;
        let id = format!("toolu_{:08x}_{:06}", self.ns, self.calls);
        let summary = crate::store::tool_summary(name, input_json);
        Block::ToolCall { id, name: name.to_owned(), input_json: input_json.to_owned(), summary, result: None }
    }

    /// Adds `turn`, keeping its ids (a copy shares its parent's uuids) or giving every line a new one of this file.
    pub(super) fn copy(&mut self, turn: &Turn, keep_ids: bool) -> &mut Book {
        let mut turn = turn.clone();
        if !keep_ids {
            let fresh: Vec<String> = turn.uuids.iter().map(|_| self.uuid()).collect();
            let old = std::mem::replace(&mut turn.uuids, fresh.clone());
            let renamed = |id: &str| old.iter().position(|u| u == id).and_then(|at| fresh.get(at).cloned());
            turn.uuid = renamed(&turn.uuid).unwrap_or_else(|| turn.uuid.clone());
            turn.fork_uuid = turn.fork_uuid.as_deref().and_then(renamed);
        }
        self.at = self.at.max(turn.at_ms.unwrap_or(self.at));
        self.turns.push(turn);
        self
    }

    /// The uuid of the turn last added.
    pub(super) fn last(&self) -> String {
        self.turns.last().map(|t| t.uuid.clone()).unwrap_or_default()
    }

    pub(super) fn len(&self) -> usize {
        self.turns.len()
    }

    pub(super) fn turns(&self) -> Vec<Turn> {
        self.turns.clone()
    }
}

pub(super) fn text(text: &str) -> Block {
    Block::Text { text: text.to_owned() }
}

/// A `∴` summary, or real thinking when `text` is blank.
pub(super) fn thinking(text: &str) -> Block {
    Block::thinking(text)
}

pub(super) fn narration(text: &str) -> Block {
    Block::Narration { text: text.to_owned() }
}

/// `call` with `images` on its result.
pub(super) fn with_images(mut call: Block, images: Vec<ImageAttachment>) -> Block {
    if let Block::ToolCall { result: Some(r), .. } = &mut call {
        r.images = images;
    }
    call
}

/// `call` with the files its command changed on its result.
pub(super) fn with_changes(mut call: Block, changes: FileChanges) -> Block {
    if let Block::ToolCall { result: Some(r), .. } = &mut call {
        r.file_changes = Some(changes);
    }
    call
}

/// A scenario under construction.
pub(super) struct Scene {
    data: ScenarioData,
}

impl Scene {
    pub(super) fn new(name: &'static str) -> Scene {
        let settings = Config {
            sessions: ccm_domain::backend::settings::SessionsConfig { chat_pane_enabled: true, ..Default::default() },
            ..Config::default()
        };
        let data = ScenarioData {
            name,
            rows: Vec::new(),
            transcripts: BTreeMap::new(),
            branches: Vec::new(),
            meta: MetaDoc::default(),
            settings,
            scripts: BTreeMap::new(),
            live: Vec::new(),
            images: BTreeMap::new(),
        };
        Scene { data }
    }

    /// Adds session `ns` with `turns` as its file; its row is derived from them, idle and with no lineage.
    pub(super) fn session(&mut self, ns: u32, provider: Provider, title: &str, project: &str, turns: Vec<Turn>) -> SessionId {
        self.session_as(sid(ns), provider, title, project, turns)
    }

    /// `session` under an id of the caller's.
    pub(super) fn session_as(&mut self, id: SessionId, provider: Provider, title: &str, project: &str, mut turns: Vec<Turn>) -> SessionId {
        if provider == Provider::Agy {
            turns.iter_mut().for_each(as_agy);
        }
        let file_path = match provider {
            Provider::Claude => format!("/fake/home/.claude/projects/-fake-code-{project}/{id}.jsonl"),
            Provider::Agy => format!("/fake/home/.gemini/antigravity-cli/conversations/{id}.db"),
        };
        let last_event_ms = turns.iter().rev().find_map(|t| t.at_ms);
        let latest_prompt = latest_prompt(&turns);
        let awaiting_input = hands_over(&turns);
        let total_tokens = 1200 * u64::try_from(turns.len()).unwrap_or(u64::MAX);
        let row = SessionRow {
            id: id.clone(),
            title: title.to_owned(),
            project: project.to_owned(),
            state: SessionState::Idle,
            provider,
            cwd: Some(format!("/fake/code/{project}")),
            git_branch: Some("main".to_owned()),
            file_path,
            mtime_ms: last_event_ms.unwrap_or(BASE_MS),
            last_event_ms,
            latest_prompt: latest_prompt.clone(),
            awaiting_input,
            total_tokens,
            lineage: LineageRefs::default(),
        };
        let messages = u32::try_from(turns.len()).unwrap_or(u32::MAX);
        let stats = TurnStats {
            input_tokens: total_tokens * 3,
            output_tokens: total_tokens / 4,
            context_tokens: total_tokens,
            messages,
            // Agy records no cache writes, so its Details line leaves them out.
            cache_write_tokens: if provider == Provider::Agy { 0 } else { total_tokens / 2 },
            cache_read_tokens: total_tokens * 2,
            duration_secs: duration_from_turns(&turns),
            models: models_from_turns(&turns),
        };
        let transcript = Transcript { session: id.clone(), provider, title: title.to_owned(), latest_prompt, turns, branch: None, stats };
        self.data.transcripts.insert(id.clone(), transcript);
        self.data.rows.push(row);
        id
    }

    pub(super) fn transcript(&self, id: &SessionId) -> Option<&Transcript> {
        self.data.transcripts.get(id)
    }

    pub(super) fn row(&mut self, id: &SessionId) -> Option<&mut SessionRow> {
        self.data.rows.iter_mut().find(|r| r.id == *id)
    }

    pub(super) fn script(&mut self, id: &SessionId, script: DriverScript) {
        self.data.scripts.insert(id.clone(), script);
    }

    /// Starts session `ns` on load with `prompts` (numbered from 1), holding `hold`.
    pub(super) fn live(&mut self, ns: u32, hold: &[&str], prompts: &[&str]) {
        self.live_as(sid(ns), ns, hold, prompts);
    }

    /// `live` on session `id`, its prompts numbered under `ns`.
    pub(super) fn live_as(&mut self, session: SessionId, ns: u32, hold: &[&str], prompts: &[&str]) {
        let prompts = (1..).zip(prompts).map(|(n, text)| (prompt(ns, n), (*text).to_owned())).collect();
        self.data.live.push(LiveStart { session, hold: hold.iter().map(|h| (*h).to_owned()).collect(), prompts });
    }

    pub(super) fn meta(&mut self) -> &mut MetaDoc {
        &mut self.data.meta
    }

    /// An image file at `path` on the fake's disk.
    pub(super) fn image(&mut self, path: &str, image: ImageAttachment) {
        self.data.images.insert(path.to_owned(), image);
    }

    pub(super) fn branch(&mut self, transcript: Transcript) {
        self.data.branches.push(transcript);
    }

    /// The scenario, rows most recently changed first.
    pub(super) fn finish(mut self) -> ScenarioData {
        self.data.rows.sort_by(|a, b| b.mtime_ms.cmp(&a.mtime_ms).then_with(|| a.id.cmp(&b.id)));
        self.data
    }
}

/// The first line of the newest typed prompt, as discovery lists it.
pub(in crate::fake) fn latest_prompt(turns: &[Turn]) -> Option<String> {
    turns.iter().rev().find_map(|t| match &t.kind {
        TurnKind::User { text, .. } if !text.trim().is_empty() => text.lines().next().map(|l| l.chars().take(120).collect()),
        _ => None,
    })
}

/// Whether the file's last turn hands the turn to the user (a finished reply).
pub(in crate::fake) fn hands_over(turns: &[Turn]) -> bool {
    matches!(turns.last(), Some(Turn { kind: TurnKind::Assistant { .. }, .. }))
}

/// `turn` as the Agy store renders it: steps carry no API message ids, and a Gemini model answers a reply built for
/// Claude.
fn as_agy(turn: &mut Turn) {
    turn.message_ids.clear();
    if let TurnKind::Assistant { model: Some(model), .. } = &mut turn.kind
        && model.starts_with("claude-")
    {
        *model = "gemini-3-pro-high".to_owned();
    }
}

/// A session of plain exchanges: each prompt answered by one text reply.
pub(super) fn chat(ns: u32, exchanges: &[(&str, &str)]) -> Book {
    let mut book = Book::new(ns);
    for (prompt, answer) in exchanges {
        book.user(prompt).reply(vec![text(answer)]);
    }
    book
}

/// A reply that thinks, reads a file and answers: every block kind once.
pub(super) fn working(topic: &str) -> Reply {
    Reply::new(vec![
        Beat::thinking(&format!("The user wants {topic}. I should look at the code before I change anything, then explain the plan.")),
        Beat::tool("Read", r#"{"file_path":"/fake/code/src/main.rs"}"#, "fn main() {\n    println!(\"hello\");\n}"),
        Beat::text(&format!(
            "Here is how I would approach {topic}: first add a failing test, then make the smallest change that passes it."
        )),
    ])
}
