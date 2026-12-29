//! Opening a session: its rendered `Transcript`, and the tail that carries on from exactly what the render covered.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ccm_domain::backend::transcript::Transcript;
use ccm_domain::{Provider, SessionId};
use claude_code_manager_core::session::render::render_session;
use claude_code_manager_core::session::tree;
use claude_code_manager_core::store::open_session;
use claude_code_manager_core::store::opencode::{Home, Locator};

use super::tail::{self, ClaudeTail, RenderTail, Tail};
use super::turns;
use super::{Generating, SessionFile};

/// A rendered session and, unless it shows a rewound branch, the tail to follow it with.
#[derive(Debug, Clone)]
pub struct Opened {
    pub transcript: Transcript,
    /// `None` for a branch view: new lines extend the live branch, and splicing them in would join diverged histories.
    pub tail: Option<Tail>,
}

type FileStamp = (u64, Option<SystemTime>);

/// What changes with a session on disk.
#[derive(Hash, PartialEq, Eq)]
enum Stamp {
    /// Its file, and the `-wal` beside an SQLite one.
    File(FileStamp, Option<FileStamp>),
    /// An OpenCode session's newest stored change; its file is every other session's too.
    Change(i64),
}

#[derive(Hash, PartialEq, Eq)]
struct OpenKey {
    path: PathBuf,
    branch: Option<String>,
    generating: Generating,
    stamp: Stamp,
}

/// In-memory cache of rendered transcripts, each used again until its session changes on disk.
/// Callers opt in when many backends open the same immutable session files repeatedly.
#[derive(Default)]
pub struct OpenCache {
    entries: Mutex<HashMap<OpenKey, Opened>>,
}

impl OpenCache {
    pub fn new() -> OpenCache {
        OpenCache::default()
    }

    fn open(&self, key: OpenKey, open: impl FnOnce() -> Result<Opened, String>) -> Result<Opened, String> {
        if let Some(hit) = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
            return Ok(hit.clone());
        }
        let opened = open()?;
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, opened.clone());
        Ok(opened)
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn stamp(path: &Path) -> Option<Stamp> {
    if let Some(session) = Locator::parse(path) {
        return session.stamp().map(Stamp::Change);
    }
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    Some(Stamp::File(file_stamp(path)?, file_stamp(Path::new(&wal))))
}

/// Opens sessions: through the renders already in `cache`, if there is one, and with OpenCode's pictures from the folders
/// `opencode` names.
#[derive(Clone, Default)]
pub(super) struct Opener {
    pub cache: Option<Arc<OpenCache>>,
    pub opencode: Option<Home>,
}

impl Opener {
    pub fn open(&self, file: &SessionFile, branch: Option<&str>, generating: Generating) -> Result<Opened, String> {
        let open = || match file.provider {
            Provider::Claude => open_claude(file, branch),
            // These sessions have one branch.
            Provider::Agy | Provider::Codex | Provider::OpenCode => open_whole(file, generating, self.opencode.as_ref()),
        };
        let Some(cache) = &self.cache else { return open() };
        // Stamped before the read, so what is written meanwhile is read again.
        let Some(stamp) = stamp(&file.path) else { return open() };
        cache.open(OpenKey { path: file.path.clone(), branch: branch.map(str::to_owned), generating, stamp }, open)
    }
}

fn open_claude(file: &SessionFile, branch: Option<&str>) -> Result<Opened, String> {
    let mut session = open_session(file.path.clone(), file.project.clone()).map_err(|e| format!("{e:#}"))?;
    // An unknown or malformed branch falls back to the live one: showing the session beats refusing to open it.
    let leaf = branch.and_then(|b| uuid::Uuid::parse_str(b).ok()).and_then(|b| tree::branch_leaf(&session.events, b));
    let rewound = leaf.is_some() && leaf != session.leaf;
    if rewound {
        session.leaf = leaf;
    }
    let rendered = render_session(&session);
    let compact = turns::compact_summaries(&session.events);
    let shown = turns::map_all(&rendered.turns, &compact);
    let transcript = Transcript {
        machine: Default::default(),
        session: session_id(&rendered.id)?,
        provider: Some(Provider::Claude),
        title: rendered.title.clone(),
        latest_prompt: rendered.latest_prompt.clone(),
        branch: rewound.then(|| branch.map(str::to_owned)).flatten(),
        stats: turns::stats(&rendered.stats, rendered.event_count),
        turns: shown,
    };
    let tail = (!rewound).then(|| Tail::Claude(Box::new(ClaudeTail::after(&session, &rendered, &transcript.turns, file.project.clone()))));
    Ok(Opened { transcript, tail })
}

/// A session rendered whole, and the tail that renders it whole again.
fn open_whole(file: &SessionFile, generating: Generating, opencode: Option<&Home>) -> Result<Opened, String> {
    let mark = tail::mark(file, generating);
    let rendered = tail::render(file, generating, opencode)?;
    let transcript = Transcript {
        machine: Default::default(),
        session: session_id(&rendered.id)?,
        provider: Some(file.provider),
        title: rendered.title.clone(),
        latest_prompt: rendered.latest_prompt.clone(),
        branch: None,
        stats: turns::stats(&rendered.stats, rendered.event_count),
        turns: turns::map_all(&rendered.turns, &Default::default()),
    };
    let tail = RenderTail {
        file: file.clone(),
        opencode: opencode.cloned(),
        mark,
        shown: transcript.turns.clone(),
        heading: (transcript.title.clone(), transcript.latest_prompt.clone()),
        stats: transcript.stats.clone(),
    };
    Ok(Opened { transcript, tail: Some(Tail::Whole(Box::new(tail))) })
}

fn session_id(id: &str) -> Result<SessionId, String> {
    SessionId::new(id).map_err(|e| e.to_string())
}
