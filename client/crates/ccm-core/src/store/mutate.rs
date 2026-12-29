//! Fork and delete, always against the roots the store was given: a session file outside them is refused, so a stale
//! or forged path never reaches the user's own trees.

use std::path::{Path, PathBuf};

use ccm_domain::{Provider, SessionId};
use claude_code_manager_core::session::clone::{CloneOpts, CommitResult, clone_prefix};
use claude_code_manager_core::session::raw::{first_cwd, read_raw};
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_core::store::{agy, trash_session};
use uuid::Uuid;

use super::{SessionFile, is_under};

/// Why the store copies or removes no file of a provider whose CLI forks and archives its own sessions
/// (`Provider::forks_natively`): the backend has that CLI do it.
pub const NATIVE: &str = "this CLI forks and archives its own sessions";

/// The session a fork wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forked {
    pub session: SessionId,
    pub provider: Provider,
    pub path: PathBuf,
    /// What the copy had to repair to stay resumable (a tool call cut off before its result).
    pub repairs: Vec<String>,
}

/// What a delete did, per session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Deleted {
    pub sessions: Vec<SessionId>,
    /// Each session left in place, and why.
    pub refused: Vec<(SessionId, String)>,
    /// Deleted, but a cross-session index of `agy`'s still names it (`agy` rebuilds those on its next start).
    pub warnings: Vec<String>,
    /// Where each trashed Claude session went, beside its `.jsonl.trashinfo`.
    pub trashed: Vec<PathBuf>,
}

pub(super) fn fork(roots: &Roots, file: &SessionFile, at_message: &str) -> Result<Forked, String> {
    let cut = || Uuid::parse_str(at_message).map_err(|e| format!("not a message uuid: {at_message:?} ({e})"));
    let made = match file.provider {
        Provider::Claude => {
            let root = root_of(roots.claude.as_deref(), file, "projects")?;
            let lines = read_raw(&file.path).map_err(|e| format!("{e:#}"))?;
            let cwd = first_cwd(&lines).ok_or("could not determine the session's working directory")?;
            let made = clone_prefix(root, &lines, cut()?, &CloneOpts { target_cwd: cwd }).map_err(|e| format!("{e:#}"))?;
            beside_source(made, &file.path)?
        }
        Provider::Agy => {
            root_of(roots.agy.as_deref(), file, "conversations")?;
            agy::fork::fork(&file.path, cut()?).map_err(|e| format!("{e:#}"))?
        }
        Provider::Codex | Provider::OpenCode => return Err(NATIVE.into()),
    };
    Ok(Forked {
        session: SessionId::new(made.new_session_id).map_err(|e| e.to_string())?,
        provider: file.provider,
        path: PathBuf::from(made.new_path),
        repairs: made.repairs.into_iter().map(|v| format!("{}: {}", v.kind, v.detail)).collect(),
    })
}

/// Moves a Claude fork into its source's project folder. Claude names that folder from the realpath of its cwd and
/// shortens long ones, which `encode_project_dir(first_cwd)` does not, and `claude --resume` looks only there.
fn beside_source(mut made: CommitResult, source: &Path) -> Result<CommitResult, String> {
    let written = PathBuf::from(&made.new_path);
    let (Some(dir), Some(name)) = (source.parent(), written.file_name()) else { return Ok(made) };
    if written.parent() == Some(dir) {
        return Ok(made);
    }
    let moved = dir.join(name);
    std::fs::rename(&written, &moved).map_err(|e| format!("could not move the fork beside its source: {e}"))?;
    // Only a folder the fork alone created comes out: remove_dir refuses one that holds anything else.
    if let Some(made_dir) = written.parent() {
        let _ = std::fs::remove_dir(made_dir);
    }
    made.new_path = moved.display().to_string();
    Ok(made)
}

pub(super) fn delete(roots: &Roots, files: &[SessionFile]) -> Deleted {
    let mut out = Deleted::default();
    for file in files {
        match delete_one(roots, file) {
            Ok((trashed, warnings)) => {
                out.sessions.push(file.id.clone());
                out.trashed.extend(trashed);
                out.warnings.extend(warnings.into_iter().map(|w| format!("{}: {w}", file.id)));
            }
            Err(why) => out.refused.push((file.id.clone(), why)),
        }
    }
    out
}

fn delete_one(roots: &Roots, file: &SessionFile) -> Result<(Option<PathBuf>, Vec<String>), String> {
    match file.provider {
        Provider::Claude => {
            let root = root_of(roots.claude.as_deref(), file, "projects")?;
            let trashed = trash_session(root, &file.path).map_err(|e| format!("{e:#}"))?;
            Ok((Some(trashed), Vec::new()))
        }
        // Refused while an `agy` process holds the session's presence lock: its files would go out from under it.
        Provider::Agy => {
            root_of(roots.agy.as_deref(), file, "conversations")?;
            Ok((None, agy::delete::delete(&file.path).map_err(|e| format!("{e:#}"))?))
        }
        Provider::Codex | Provider::OpenCode => Err(NATIVE.into()),
    }
}

/// The provider's root, once `file` is known to lie in its `sub` folder.
fn root_of<'r>(root: Option<&'r Path>, file: &SessionFile, sub: &str) -> Result<&'r Path, String> {
    let name = match file.provider {
        Provider::Claude => "Claude Code",
        Provider::Agy => "Antigravity CLI",
        Provider::Codex => "Codex CLI",
        Provider::OpenCode => "OpenCode",
    };
    let root = root.ok_or_else(|| format!("no {name} root is configured"))?;
    if !is_under(&file.path, &root.join(sub)) {
        return Err(format!("{} is not under the {name} root in use ({})", file.path.display(), root.display()));
    }
    Ok(root)
}
