//! `RealBackend`: sessions read from a Claude Code root (`<root>/projects/*/<id>.jsonl`) through
//! claude-code-manager-core's discovery, the store `ccm` and the Tauri app read too.

use std::path::{Path, PathBuf};

use ccm_domain::{SessionId, SessionRow, SessionState};
use claude_code_manager_core::session::summary::SessionSummary;
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_core::store::{DiscoverCache, discover};

use crate::outbox::Outbox;
use crate::{Backend, Command, Event, Waker};

pub struct RealBackend {
    claude_root: PathBuf,
    outbox: Outbox,
}

impl RealBackend {
    /// A backend over the Claude Code root `claude_root` (the folder holding `projects/`).
    pub fn new(claude_root: impl Into<PathBuf>) -> RealBackend {
        RealBackend { claude_root: claude_root.into(), outbox: Outbox::default() }
    }

    /// The user's Claude Code root, as the `claude` CLI finds it (`$CLAUDE_CONFIG_DIR`, else `~/.claude`).
    pub fn default_root() -> Option<PathBuf> {
        claude_code_manager_core::store::paths::default_claude_root()
    }
}

/// Every session under `claude_root`, most recently changed first. Discovery parses into an in-memory
/// cache, so reading never writes ccm's on-disk cache.
pub fn load_sessions(claude_root: &Path) -> Result<Vec<SessionRow>, String> {
    let roots = Roots { claude: Some(claude_root.to_path_buf()), agy: None };
    let found = discover(&roots, &DiscoverCache::in_memory()).map_err(|e| format!("reading {}: {e:#}", claude_root.display()))?;
    Ok(found.sessions.iter().filter_map(row).collect())
}

/// A summary as a list row; a session found on disk has no live host here, so it is idle.
fn row(summary: &SessionSummary) -> Option<SessionRow> {
    let id = SessionId::new(summary.id.to_string()).ok()?;
    Some(SessionRow { id, title: summary.title.clone(), project: summary.project_label.clone(), state: SessionState::Idle })
}

impl Backend for RealBackend {
    fn add_waker(&self, waker: Waker) {
        self.outbox.add_waker(waker);
    }

    /// Reads on the caller's thread.
    fn send(&self, command: Command) {
        match command {
            Command::LoadSessions => {
                let event = match load_sessions(&self.claude_root) {
                    Ok(rows) => Event::Sessions(rows),
                    Err(err) => Event::Failed(err),
                };
                self.outbox.push([event]);
            }
        }
    }

    fn drain(&self) -> Vec<Event> {
        self.outbox.drain()
    }

    /// Each read finishes inside `send`, so nothing is left running; events no window will read are dropped.
    fn shutdown(&self) {
        self.outbox.drain();
    }
}
