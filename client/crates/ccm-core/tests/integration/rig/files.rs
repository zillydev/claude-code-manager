//! What the rig reads and writes on disk: the session's file in its sandbox, the backend's own `pending.json`,
//! `chat-info.rune.json` and `session-status.rune.json`. The backend writes its files before it hands back the events
//! of the same pass, so an event already seen means its write is on disk.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ccm_core::persist::ConfigDir;
use ccm_core::real::agy_store;
use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::status::{Indicator, StatusDoc};
use ccm_domain::{Command, Provider};

use super::Rig;

impl Rig {
    /// The session's file on disk: Claude's `projects/*/<id>.jsonl`, Agy's `conversations/<id>.db`; none before the CLI
    /// made its folder.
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
            Provider::Codex => unreachable!("no Codex host runs: its sessions are only read"),
        }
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

    /// Each provider's info as the backend cached it in `chat-info.rune.json`.
    pub fn cached_infos(&self) -> BTreeMap<Provider, ChatInfo> {
        let path = ConfigDir::new(self.config_path()).chat_info_json();
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}: {text}", path.display()))
    }

    /// Turns on `integrations.publishStatus`, so the backend writes `session-status.rune.json`.
    pub fn publish_status(&self) {
        let mut settings = Config::default();
        settings.integrations.publish_status = true;
        self.send(Command::SaveSettings(settings));
    }

    /// The session's state as `session-status.rune.json` shows it now; `None` while the file or its entry is missing.
    pub fn published_state(&self) -> Option<Indicator> {
        let text = std::fs::read_to_string(ConfigDir::new(self.config_path()).status_json(false)).ok()?;
        let doc: StatusDoc = serde_json::from_str(&text).ok()?;
        doc.sessions.get(self.session().as_str()).map(|s| s.state)
    }
}
