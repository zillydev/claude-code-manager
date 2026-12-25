//! The Manager's own files in its config dir: `config.json` (settings), `session-meta.json` (tags, aliases, notes,
//! bookmarks), `returned.json` (prompts a CLI never read) with `returned-prompts.json` (the ids handed back), the session
//! status file (published for other tools), `composer.json` (drafts and model picks), `pending.json` (prompts written
//! ahead of their CLI) and `chat-info.json` (each provider's models and commands); plus opening a folder in Zed. Every
//! store takes an explicit path (from `ConfigDir`), never the process env, so tests run against temp dirs only. Every
//! write goes through `file::write_atomic` under the file's lock.

mod composer;
mod config;
mod file;
pub(crate) use file::write_json;
mod infos;
mod media;
mod merge;
mod meta;
mod pending;
mod returned;
mod stash;
mod status;
mod zed;

use std::path::{Path, PathBuf};

pub use composer::{ComposerStore, StoredComposer};
pub use config::ConfigStore;
pub use file::{private_dir, tmp_path, write_via};
pub use infos::InfoStore;
pub use media::{DEFAULT_BUDGET_BYTES, MediaStore, media_blob_name, valid_media_blob};
pub use merge::{merged, normalized};
pub use meta::{MetaStore, PENDING_PREFIX, Stored, TAG_PALETTE, aliased, edited, next_palette_color};
pub use pending::PendingStore;
pub use returned::{ReturnedStore, Unread};
pub use stash::{StashBlobStore, sha256_hex, stash_blob_name, valid_blob_name};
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

    /// Content-addressed image attachments for stashed composer drafts.
    pub fn stash_attachments_dir(&self) -> PathBuf {
        self.0.join("stash-attachments")
    }

    /// Content-addressed per-turn archive of referenced local transcript images.
    pub fn media_dir(&self) -> PathBuf {
        self.0.join("media")
    }

    /// Prompts written ahead of their CLI.
    pub fn pending_json(&self) -> PathBuf {
        self.0.join("pending.json")
    }

    /// Each provider's last `ChatInfo`.
    pub fn chat_info_json(&self) -> PathBuf {
        self.0.join("chat-info.json")
    }

    /// The same cache as the Rune bundle named it, read until the first save to `chat_info_json` removes it.
    pub fn rune_chat_info_json(&self) -> PathBuf {
        self.0.join("chat-info.rune.json")
    }

    /// Each live session's lock (`session_lock`), which the app and the `ccm session` daemon share.
    pub fn locks_dir(&self) -> PathBuf {
        self.0.join("locks")
    }

    /// The status file this app publishes, a dev build's apart from the installed one's, so the two never overwrite
    /// each other's file.
    pub fn status_json(&self, dev_build: bool) -> PathBuf {
        self.0.join(if dev_build { "session-status.dev.json" } else { "session-status.json" })
    }
}
