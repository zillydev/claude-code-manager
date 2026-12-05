//! The scenarios' builders: fixed ids from a per-session number, turns on a fixed clock, and rows and transcripts
//! derived from the turns the way discovery derives them.

use std::collections::BTreeMap;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::meta::MetaDoc;
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::{Transcript, Turn, TurnKind, TurnStats};
use ccm_domain::details::{duration_from_turns, models_from_turns};
use ccm_domain::{LineageRefs, Provider, SessionId, SessionRow, SessionState};

pub(super) use super::book::{Book, chat, line, narration, prompt, sid, text, thinking, with_changes, with_images, working};
use super::{LiveStart, ScenarioData};
use crate::fake::script::DriverScript;

/// 2026-12-03T00:00:00Z: every scenario turn is stamped from here.
pub const BASE_MS: i64 = 1_796_256_000_000;

/// The model and effort a Claude reply records unless a scenario names others.
pub(super) const OPUS: &str = "claude-opus-4-5";

/// How far apart a session's turns are, and its sessions' first turns.
pub(super) const TURN_GAP_MS: i64 = 60_000;
pub(super) const SESSION_GAP_MS: i64 = 3_600_000;

/// Where a fake driver's clock starts: a day past the latest session's first turn (`ns % 1000` gaps), so what a scripted
/// CLI writes is always newer than every scenario turn.
pub const LIVE_CLOCK_MS: i64 = BASE_MS + 1000 * SESSION_GAP_MS + 86_400_000;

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
            fresh: BTreeMap::new(),
            probes: BTreeMap::new(),
            composer: ccm_domain::backend::composer::ComposerDoc::default(),
            returned: BTreeMap::new(),
            pending: BTreeMap::new(),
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

    pub(super) fn composer(&mut self) -> &mut ccm_domain::backend::composer::ComposerDoc {
        &mut self.data.composer
    }

    /// What a session `NewSession` mints plays on `provider`.
    pub(super) fn fresh(&mut self, provider: Provider, script: DriverScript) {
        self.data.fresh.insert(provider, script);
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
