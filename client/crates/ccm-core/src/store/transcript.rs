//! Opening a session: its rendered `Transcript`, and the tail that carries on from exactly what the render covered.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use ccm_domain::backend::transcript::Transcript;
use ccm_domain::{Provider, SessionId};
use claude_code_manager_core::session::render::RenderedSession;
use claude_code_manager_core::session::render::{render_session, tail_seam};
use claude_code_manager_core::session::summary::Naming;
use claude_code_manager_core::session::tree;
use claude_code_manager_core::store::{agy, codex, open_session};

use super::tail::{ClaudeTail, RenderTail, Tail};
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

#[derive(Hash, PartialEq, Eq)]
struct OpenKey {
    path: PathBuf,
    branch: Option<String>,
    generating: Generating,
    file: FileStamp,
    wal: Option<FileStamp>,
}

/// In-memory cache of rendered transcripts keyed by `(path, branch, len, mtime)` (plus any SQLite `-wal`).
/// Callers opt in when many backends open the same immutable session files repeatedly.
#[derive(Default)]
pub struct OpenCache {
    entries: Mutex<HashMap<OpenKey, Opened>>,
}

impl OpenCache {
    pub fn new() -> OpenCache {
        OpenCache::default()
    }

    pub(super) fn open(&self, file: &SessionFile, branch: Option<&str>, generating: Generating) -> Result<Opened, String> {
        let Some(key) = open_key(&file.path, branch, generating) else {
            return open(file, branch, generating);
        };
        if let Some(hit) = self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
            return Ok(hit.clone());
        }
        let opened = open(file, branch, generating)?;
        self.entries.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, opened.clone());
        Ok(opened)
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn open_key(path: &Path, branch: Option<&str>, generating: Generating) -> Option<OpenKey> {
    let file = file_stamp(path)?;
    let mut wal_os = path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let wal = file_stamp(Path::new(&wal_os));
    Some(OpenKey { path: path.to_path_buf(), branch: branch.map(str::to_owned), generating, file, wal })
}

pub(super) fn open(file: &SessionFile, branch: Option<&str>, generating: Generating) -> Result<Opened, String> {
    match file.provider {
        Provider::Claude => open_claude(file, branch),
        // An Agy or Codex session has one branch.
        Provider::Agy => {
            let rendered = agy::transcript::open_with(&file.path, file.project.clone(), generating).map_err(|e| format!("{e:#}"))?;
            whole(file, &rendered, Tail::Agy)
        }
        Provider::Codex => {
            let rendered = codex::transcript::open(&file.path, file.project.clone(), true).map_err(|e| format!("{e:#}"))?;
            whole(file, &rendered, Tail::Codex)
        }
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
        session: session_id(&rendered.id)?,
        provider: Some(Provider::Claude),
        title: rendered.title.clone(),
        latest_prompt: rendered.latest_prompt.clone(),
        branch: rewound.then(|| branch.map(str::to_owned)).flatten(),
        stats: turns::stats(&rendered.stats, rendered.event_count),
        turns: shown,
    };
    let tail = (!rewound).then(|| {
        Tail::Claude(Box::new(ClaudeTail {
            path: file.path.clone(),
            offset: session.bytes_read,
            naming: Naming::of(&session.events),
            seam: tail_seam(&session, &rendered),
            stats: rendered.stats.clone(),
            events: rendered.event_count,
            count: transcript.turns.len(),
            last: transcript.turns.last().cloned(),
        }))
    });
    Ok(Opened { transcript, tail })
}

/// A session rendered whole, and the tail that renders it whole again.
fn whole(file: &SessionFile, rendered: &RenderedSession, tail: fn(RenderTail) -> Tail) -> Result<Opened, String> {
    let transcript = Transcript {
        session: session_id(&rendered.id)?,
        provider: Some(file.provider),
        title: rendered.title.clone(),
        latest_prompt: rendered.latest_prompt.clone(),
        branch: None,
        stats: turns::stats(&rendered.stats, rendered.event_count),
        turns: turns::map_all(&rendered.turns, &Default::default()),
    };
    let tail = tail(RenderTail {
        path: file.path.clone(),
        project: file.project.clone(),
        shown: transcript.turns.clone(),
        heading: (transcript.title.clone(), transcript.latest_prompt.clone()),
        stats: transcript.stats.clone(),
    });
    Ok(Opened { transcript, tail: Some(tail) })
}

fn session_id(id: &str) -> Result<SessionId, String> {
    SessionId::new(id).map_err(|e| e.to_string())
}
