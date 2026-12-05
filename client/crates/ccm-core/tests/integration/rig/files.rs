//! What the rig reads and writes on disk: the session's file in its lane, the backend's own `pending.json` and
//! `chat-info.rune.json`, and the run's record of groups and sessions for the wrapper. The backend writes its files
//! before it hands back the events of the same pass, so an event already seen means its write is on disk.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use ccm_core::persist::ConfigDir;
use ccm_core::real::agy_store;
use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatInfo;

use super::Rig;

impl Rig {
    /// The session's file on disk: Claude's `projects/*/<id>.jsonl`, Agy's `conversations/<id>.db`.
    pub fn session_files(&self) -> Vec<PathBuf> {
        let id = self.session();
        match self.provider {
            Provider::Claude => {
                let projects = std::fs::read_dir(self.claude_dir.join("projects")).unwrap_or_else(|e| panic!("projects/: {e}"));
                projects.filter_map(Result::ok).map(|p| p.path().join(format!("{id}.jsonl"))).filter(|p| p.is_file()).collect()
            }
            Provider::Agy => {
                Some(agy_store(&self.agy_home).join("conversations").join(format!("{id}.db"))).filter(|p| p.is_file()).into_iter().collect()
            }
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

    /// Appends `line` to `$CCM_REAL_RUN/<file>`, where the wrapper reads what to check once every test is done.
    pub(super) fn record(&self, file: &str, line: &str) {
        let path = self.run.join(file);
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        writeln!(f, "{line}").unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
}
