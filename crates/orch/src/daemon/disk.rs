//! What the daemon reads from disk itself: a session a verb names that it never hosted (its provider, folder and full
//! id, from the CLIs' own files through crates/core), where a report's reader should start (the last prompt's turn),
//! and the free space `ls` reports.

use std::path::Path;

use ccm_domain::session::Provider;
use claude_code_manager_core::session::reader::{Kind, address};
use claude_code_manager_core::store::{self, paths::Roots};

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
    let provider = match doc.provider {
        store::Provider::Claude => Provider::Claude,
        store::Provider::Agy => Provider::Agy,
        store::Provider::Codex => Provider::Codex,
    };
    Ok(Found {
        session: doc.session_id,
        provider,
        cwd,
    })
}

/// The turn number of `session`'s last prompt, where `ccm session read <id> --from <turn>` shows its latest exchange.
pub fn last_prompt_turn(roots: &Roots, session: &str) -> Option<usize> {
    let doc = address::open(roots, session).ok()?.doc;
    doc.turns
        .iter()
        .rev()
        .find(|t| t.kind == Kind::User)
        .map(|t| t.n)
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
