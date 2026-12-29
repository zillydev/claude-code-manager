//! What the daemon reads from disk itself: a session a verb names that it never hosted (its provider, folder and full
//! id, from the CLIs' own files through crates/core), the session a subagent works for, where a report's reader should
//! start (the last prompt's turn), and the free space `ls` reports.

use std::path::Path;

use ccm_domain::session::Provider;
use claude_code_manager_core::session::reader::address;
use claude_code_manager_core::store::opencode;
use claude_code_manager_core::store::paths::Roots;

use crate::config::OrchConfig;

/// A session found in a CLI's files.
pub struct Found {
    pub session: String,
    pub provider: Provider,
    pub cwd: String,
}

pub fn roots(cfg: &OrchConfig) -> Roots {
    Roots {
        claude: Some(cfg.claude_root.clone()),
        agy: Some(cfg.agy_root.clone()),
        codex: Some(cfg.codex_root.clone()),
        opencode: cfg.opencode.clone(),
    }
}

/// `id` (a session id or a unique prefix of one) as the CLIs' files name it.
pub fn find(roots: &Roots, id: &str) -> Result<Found, String> {
    let opened = address::open(roots, id).map_err(|e| e.to_string())?;
    if opened.family.is_some() {
        return Err(format!(
            "{id} names a subagent or workflow, not a session a CLI can resume"
        ));
    }
    let doc = opened.doc;
    let cwd = doc
        .cwd
        .filter(|c| !c.is_empty())
        .ok_or_else(|| format!("session {id} names no working folder to resume it in"))?;
    Ok(Found {
        session: doc.session_id,
        provider: ccm_core::store::provider(doc.provider),
        cwd,
    })
}

/// The session that the caller `id` works for: an OpenCode subagent's commands name the subagent itself, which nothing
/// hosts or lists.
pub fn caller(roots: &Roots, id: &str) -> String {
    let home = roots.opencode.as_ref();
    home.and_then(|home| opencode::Locator::parse(&home.db.join(id)))
        .map_or_else(|| id.to_owned(), |session| opencode::top_of(&session).id)
}

/// The turn number of `session`'s last prompt, where `ccm session read <id> --from <turn>` shows its latest exchange.
pub fn last_prompt_turn(roots: &Roots, session: &str) -> Option<usize> {
    let doc = address::open(roots, session).ok()?.doc;
    doc.last_prompt().map(|i| doc.turns[i].n)
}

/// Free bytes on the volume holding `dir`.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: an all-zero statvfs is a valid out-parameter for statvfs(3).
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: statvfs(3) reads the NUL-terminated `path` and writes only into `stat`, both alive for the call.
    let rc = unsafe { libc::statvfs(path.as_ptr(), &mut stat) };
    #[allow(clippy::useless_conversion)]
    (rc == 0).then(|| u64::from(stat.f_bavail).saturating_mul(u64::from(stat.f_frsize)))
}
