//! The Manager's own files in its config dir: in the Tauri app's formats `config.json` (settings), `session-meta.json`
//! (tags, aliases, notes, bookmarks), `returned.json` (prompts a CLI never read) and the session status file (published
//! for other tools); the client's own `composer.json` (drafts and model picks), `pending.json` (prompts written ahead of
//! their CLI) and `chat-info.rune.json` (each provider's models and commands); plus opening a folder in Zed. Every store
//! takes an explicit path (from `ConfigDir`), never the process env, so tests run against temp dirs only. Every write
//! goes through `file::write_atomic` under the file's lock.

mod composer;
mod config;
mod file;
mod infos;
mod merge;
mod meta;
mod pending;
mod returned;
mod status;
mod zed;

use std::path::{Path, PathBuf};

pub use composer::{ComposerStore, StoredComposer};
pub use config::ConfigStore;
pub use file::{tmp_path, write_via};
pub use infos::InfoStore;
pub use merge::{merged, normalized};
pub use meta::{MetaStore, PENDING_PREFIX, Stored, TAG_PALETTE, aliased, edited, next_palette_color};
pub use pending::PendingStore;
pub use returned::ReturnedStore;
pub use status::{Holder, HostedSession, Outside, Probed, Published, STATUS_VERSION, StatusInputs, StatusPublisher, status_doc};
pub use zed::{Opener, RecordingOpener, ZedOpener, open_in_zed, zed_cli};

/// The directory every Manager file lives in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigDir(PathBuf);

impl ConfigDir {
    /// The config dir at `dir`, as given.
    pub fn new(dir: impl Into<PathBuf>) -> ConfigDir {
        ConfigDir(dir.into())
    }

    /// The first non-empty of `$CLAUDE_CODE_MANAGER_CONFIG_DIR`, `$XDG_CONFIG_HOME/claude-code-manager` and
    /// `$HOME/.config/claude-code-manager` (`./.config/…` with no `HOME`). `env` looks a variable up, so tests pass a map.
    pub fn resolve(env: impl Fn(&str) -> Option<String>) -> ConfigDir {
        let set = |key: &str| env(key).filter(|v| !v.is_empty());
        if let Some(dir) = set("CLAUDE_CODE_MANAGER_CONFIG_DIR") {
            return ConfigDir::new(dir);
        }
        if let Some(xdg) = set("XDG_CONFIG_HOME") {
            return ConfigDir::new(PathBuf::from(xdg).join("claude-code-manager"));
        }
        let home = env("HOME").unwrap_or_else(|| ".".to_owned());
        ConfigDir::new(PathBuf::from(home).join(".config").join("claude-code-manager"))
    }

    /// `resolve` over this process's environment; only the app's startup calls it.
    pub fn from_process_env() -> ConfigDir {
        ConfigDir::resolve(|key| std::env::var(key).ok())
    }

    /// The directory itself.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The settings file.
    pub fn config_json(&self) -> PathBuf {
        self.0.join("config.json")
    }

    /// The session meta file.
    pub fn meta_json(&self) -> PathBuf {
        self.0.join("session-meta.json")
    }

    /// The returned-prompts file.
    pub fn returned_json(&self) -> PathBuf {
        self.0.join("returned.json")
    }

    /// The drafts and model picks.
    pub fn composer_json(&self) -> PathBuf {
        self.0.join("composer.json")
    }

    /// Prompts written ahead of their CLI.
    pub fn pending_json(&self) -> PathBuf {
        self.0.join("pending.json")
    }

    /// Each provider's last `ChatInfo`: the Tauri app keeps its own per-root cache as `chat-info.json` in a shape this
    /// one cannot read, so the two never share a name.
    pub fn chat_info_json(&self) -> PathBuf {
        self.0.join("chat-info.rune.json")
    }

    /// The status file this app publishes: its own, apart from the Tauri app's `session-status.json` and
    /// `session-status.dev.json` while both are installed, and a dev build's apart from the installed one's, so no two
    /// apps overwrite each other's file.
    pub fn status_json(&self, dev_build: bool) -> PathBuf {
        self.0.join(if dev_build { "session-status.rune.dev.json" } else { "session-status.rune.json" })
    }
}
