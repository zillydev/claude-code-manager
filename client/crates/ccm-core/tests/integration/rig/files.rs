//! What the rig reads and writes on disk: the session's file in its sandbox (Codex's rollout, archived or not, too), the backend's own `pending.json`,
//! `chat-info.json` and `session-status.json`. The backend writes its files before it hands back the events
//! of the same pass, so an event already seen means its write is on disk.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ccm_core::opencode::Locator;
use ccm_core::persist::ConfigDir;
use ccm_core::real::agy_store;
use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::status::{Indicator, StatusDoc};
use ccm_domain::{Command, Provider};

use super::Rig;

impl Rig {
    /// The session's file on disk: Claude's `projects/*/<id>.jsonl`, Agy's `conversations/<id>.db`, Codex's
    /// `sessions/YYYY/MM/DD/rollout-…-<id>.jsonl`, OpenCode's `<database>/<id>`; none before the CLI made its folder.
    pub fn session_files(&self) -> Vec<PathBuf> {
        let id = self.session();
        match self.provider {
            Provider::Claude => {
                let projects = match std::fs::read_dir(self.claude_dir.join("projects")) {
                    Ok(projects) => projects,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
                    Err(e) => panic!("projects/: {e}"),
                };
                projects.filter_map(Result::ok).map(|p| p.path().join(format!("{id}.jsonl"))).filter(|p| p.is_file()).collect()
            }
            Provider::Agy => {
                Some(agy_store(&self.agy_home).join("conversations").join(format!("{id}.db"))).filter(|p| p.is_file()).into_iter().collect()
            }
            Provider::Codex => rollouts(&self.codex_home.join("sessions"), id.as_str()),
            Provider::OpenCode => {
                let session = Locator { db: self.opencode().home.db.clone(), id: id.to_string() };
                Some(session).filter(Locator::exists).map(|session| session.path()).into_iter().collect()
            }
        }
    }

    /// `session`'s rollout in Codex's archive (`archived_sessions/`, flat), once Delete moved it there.
    pub fn archived_rollouts(&self, session: &str) -> Vec<PathBuf> {
        rollouts(&self.codex_home.join("archived_sessions"), session)
    }

    /// The session's rollout lines whose `type` is `kind`, as JSON.
    pub fn rollout_lines(&self, kind: &str) -> Vec<serde_json::Value> {
        let text: String = self.session_files().iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        let lines = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok());
        lines.filter(|v| v["type"] == kind).collect()
    }

    /// The last `aiTitle` of the Claude session's file, once Claude wrote one.
    pub fn ai_title(&self) -> Option<String> {
        let text: String = self.session_files().iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        let lines = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok());
        lines.filter(|v| v["type"] == "ai-title").filter_map(|v| v["aiTitle"].as_str().map(str::to_string)).next_back()
    }

    /// The conversation's ids that `pending.json` still holds prompts for; none once the CLI took every prompt.
    pub fn pending_ids(&self) -> Vec<String> {
        let path = ConfigDir::new(self.config_path()).pending_json();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => panic!("{}: {e}", path.display()),
        };
        let pending: BTreeMap<String, Vec<serde_json::Value>> =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}: {text}", path.display()));
        pending
            .into_iter()
            .filter(|(id, entries)| !entries.is_empty() && self.ids.iter().any(|ours| ours.as_str() == id))
            .map(|(id, _)| id)
            .collect()
    }

    /// Each provider's info as the backend cached it in `chat-info.json`.
    pub fn cached_infos(&self) -> BTreeMap<Provider, ChatInfo> {
        let path = ConfigDir::new(self.config_path()).chat_info_json();
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}: {text}", path.display()))
    }

    /// Turns on `integrations.publishStatus`, so the backend writes `session-status.json`.
    pub fn publish_status(&self) {
        let mut settings = Config::default();
        settings.integrations.publish_status = true;
        self.send(Command::SaveSettings(settings));
    }

    /// The session's state as `session-status.json` shows it now; `None` while the file or its entry is missing.
    pub fn published_state(&self) -> Option<Indicator> {
        let text = std::fs::read_to_string(ConfigDir::new(self.config_path()).status_json(false)).ok()?;
        let doc: StatusDoc = serde_json::from_str(&text).ok()?;
        doc.sessions.get(self.session().as_str()).map(|s| s.state)
    }
}

/// Every rollout under `dir` (any depth) whose name ends in `-<id>.jsonl`.
fn rollouts(dir: &std::path::Path, id: &str) -> Vec<PathBuf> {
    let suffix = format!("-{id}.jsonl");
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for path in entries.filter_map(Result::ok).map(|e| e.path()) {
            if path.is_dir() {
                dirs.push(path);
            } else if path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&suffix)) {
                found.push(path);
            }
        }
    }
    found
}
