//! The session store as the backend reads and changes it: plain synchronous adapters over claude-code-manager-core
//! (discovery, transcripts, the live tail, fork, delete and global find) that speak `ccm_domain` types. Every
//! call blocks on disk, so the backend runs them on worker threads; nothing here reads the user's default roots: the
//! caller names both roots and the discovery cache.

mod branch;
mod discover;
mod follow;
mod mutate;
mod previews;
mod search;
mod tail;
mod transcript;
mod turns;

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use ccm_domain::backend::MessagePreview;
use ccm_domain::backend::find::FindPage;
use ccm_domain::{Provider, SessionId, SessionRow};
use claude_code_manager_core::session::status::RUNNING_STALE_SECS;

pub use branch::branch_of;
pub use claude_code_manager_core::store::agy::transcript::Generating;
pub use claude_code_manager_core::store::paths::Roots;
pub use claude_code_manager_core::store::{DiscoverCache, External};
pub use discover::{Activity, Discovered};
pub use follow::Follower;
pub use mutate::{Deleted, Forked, NATIVE};
pub use search::{PAGE as FIND_PAGE, SearchRequest, Selection, search_request};
pub use tail::Tail;
pub use transcript::{OpenCache, Opened};
pub use turns::tool_summary;

/// How far back `Store::activity` reads files: core counts an unfinished turn as running until it is this quiet, so the
/// probe reads every turn that can still run.
pub const ACTIVITY_SECS: u64 = RUNNING_STALE_SECS.unsigned_abs();

/// One session's file, as an operation needs it: what discovery listed, or what a caller resolved itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFile {
    pub id: SessionId,
    pub provider: Provider,
    /// A Claude `.jsonl` or an Agy `conversations/<id>.db`.
    pub path: PathBuf,
    /// The project label the transcript header shows.
    pub project: String,
}

impl From<&SessionRow> for SessionFile {
    fn from(row: &SessionRow) -> SessionFile {
        SessionFile { id: row.id.clone(), provider: row.provider, path: PathBuf::from(&row.file_path), project: row.project.clone() }
    }
}

/// Both providers' roots and the one discovery cache every poll shares. `Send + Sync`: one per process, used from any
/// worker thread.
pub struct Store {
    roots: Roots,
    cache: DiscoverCache,
    open_cache: Option<Arc<OpenCache>>,
}

impl Store {
    /// A store over exactly `roots`; `cache` is `DiscoverCache::in_memory()` or one in a directory the caller owns.
    pub fn new(roots: Roots, cache: DiscoverCache) -> Store {
        Store { roots, cache, open_cache: None }
    }

    /// Reuses rendered transcripts from `open_cache` whenever the file's length and mtime are unchanged.
    pub fn with_open_cache(mut self, open_cache: Arc<OpenCache>) -> Store {
        self.open_cache = Some(open_cache);
        self
    }

    /// The roots every call reads and changes.
    pub fn roots(&self) -> &Roots {
        &self.roots
    }

    /// Every session under both roots, most recently changed first, as idle rows.
    pub fn discover(&self) -> Result<Discovered, String> {
        discover::discover(&self.roots, &self.cache)
    }

    /// A cheap hash that changes when a session appears, goes, grows or is renamed. Take it before `discover` so a
    /// file written during the walk changes the next one.
    pub fn signature(&self) -> u64 {
        claude_code_manager_core::store::dir_signature(&self.roots)
    }

    /// Sessions touched within `ACTIVITY_SECS`, and Agy sessions another process holds open, with what their files say.
    pub fn activity(&self) -> Vec<Activity> {
        discover::activity(&self.roots, ACTIVITY_SECS)
    }

    /// Renders `file` (the rewound branch ending at message `branch`, when that names one) and the tail that follows
    /// it; a branch view has none. `generating` is what an Agy render does with the reply agy is still writing.
    pub fn open(&self, file: &SessionFile, branch: Option<&str>, generating: Generating) -> Result<Opened, String> {
        match &self.open_cache {
            Some(cache) => cache.open(file, branch, generating),
            None => transcript::open(file, branch, generating),
        }
    }

    /// What reads a regenerated title's slice, on any thread: it holds only the open cache, so a long session's read
    /// never holds up the caller.
    pub fn title_slicer(&self) -> TitleSlicer {
        TitleSlicer { open_cache: self.open_cache.clone() }
    }

    /// Copies `file` up to and including message `at_message` into a new session beside it.
    pub fn fork(&self, file: &SessionFile, at_message: &str) -> Result<Forked, String> {
        mutate::fork(&self.roots, file, at_message)
    }

    /// Deletes each of `files`: a Claude session moves to its root's trash, an Agy one is removed unless an `agy`
    /// process holds it open. One refusal never stops the rest.
    pub fn delete(&self, files: &[SessionFile]) -> Deleted {
        mutate::delete(&self.roots, files)
    }

    /// One-line previews of `messages` in `file`, in the order asked; a message the file does not hold is left out.
    pub fn previews(&self, file: &SessionFile, messages: &[String]) -> Vec<MessagePreview> {
        previews::previews(file, messages)
    }

    /// Global find over the sessions `rows` lists, narrowed by `request`; see [`SearchRequest`].
    pub fn search(&self, rows: &[SessionRow], request: &SearchRequest) -> FindPage {
        search::search(rows, request)
    }
}

/// Reads what a regenerated title is asked with; `Store::title_slicer` makes one, and the default opens files uncached.
#[derive(Clone, Default)]
pub struct TitleSlicer {
    open_cache: Option<Arc<OpenCache>>,
}

impl TitleSlicer {
    /// `naming::title_slice` of `file`'s own main-chain turns, those after message `fork_boundary` for a fork; `None`
    /// when they hold too little to name.
    pub fn slice(&self, file: &SessionFile, fork_boundary: Option<&str>) -> Result<Option<String>, String> {
        let opened = match &self.open_cache {
            Some(cache) => cache.open(file, None, Generating::Draw),
            None => transcript::open(file, None, Generating::Draw),
        }?;
        Ok(ccm_domain::naming::title_slice(file.provider, &opened.transcript.turns, fork_boundary))
    }
}

/// Whether `path` lies under `dir`, compared as given and, failing that, with symlinks resolved. A `..` refuses outright:
/// `Path::starts_with` compares components, so `<dir>/../elsewhere` would pass.
fn is_under(path: &Path, dir: &Path) -> bool {
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    path.starts_with(dir) || matches!((path.canonicalize(), dir.canonicalize()), (Ok(p), Ok(d)) if p.starts_with(&d))
}
