//! Starting `agy` in a terminal tab: finding it, its flags, where its home is, and binding a `+ New` tab to the
//! conversation `agy` creates on its first prompt (it takes no id to start one under).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claude_code_manager_core::store::agy::{self, presence, SessionFiles};
use claude_code_manager_core::store::paths;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

use crate::agent_bridge::canonicalize_with_ancestor;
use crate::config::AgySettings;
use crate::terminal::{self, Entrypoint, Launch, Rekey, TerminalState};

const AGY_FALLBACK_DIRS: &[&str] = &["~/.local/bin", "/opt/homebrew/bin", "/usr/local/bin"];

/// The `--mode` values `agy` takes; anything else in the config leaves the flag off.
const MODES: &[&str] = &["auto", "accept-edits", "plan"];

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// The `agy` to run: the Settings override when one is set, else the one on the user's PATH.
pub fn find_agy(override_path: &str) -> Result<Entrypoint, String> {
    let override_path = override_path.trim();
    if !override_path.is_empty() {
        let p = expand_home(override_path);
        if !terminal::is_executable(&p) {
            return Err(format!("{} is not an executable file. Fix it under Settings → Sessions.", p.display()));
        }
        return Ok(Entrypoint { program: p.to_string_lossy().into_owned(), path: terminal::login_path() });
    }
    terminal::find_program("agy", AGY_FALLBACK_DIRS).ok_or_else(|| {
        format!(
            "couldn't find the `agy` executable.\r\nLooked on your login-shell PATH, your interactive shell PATH, and in {}.\r\n\
             Set its path under Settings → Sessions → Antigravity (agy), or add its directory to PATH in ~/.zprofile.",
            AGY_FALLBACK_DIRS.join(", ")
        )
    })
}

/// The flags after `agy`. Pure.
pub fn agy_args(s: &AgySettings, conversation: Option<&str>, log_file: Option<&Path>) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(id) = conversation {
        v.extend(["--conversation".to_string(), id.to_string()]);
    }
    if s.auto_approve {
        v.push("--dangerously-skip-permissions".into());
    }
    if MODES.contains(&s.execution_mode.as_str()) {
        v.extend(["--mode".to_string(), s.execution_mode.clone()]);
    }
    if s.sandbox {
        v.push("--sandbox".into());
    }
    if let Some(log) = log_file {
        v.extend(["--log-file".to_string(), log.to_string_lossy().into_owned()]);
    }
    v
}

/// The home `agy` runs under. It reads its store from `$HOME` alone, so a copy with sandboxed sessions may start
/// it only under an explicit home of its own, or it would write into the user's real store. Pure.
pub fn home_for(agy_home: Option<&str>, agy_root: Option<&str>, sandboxed_copy: bool, real_home: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let same = |h: &Path| real_home.is_some_and(|r| canonicalize_with_ancestor(h) == canonicalize_with_ancestor(r));
    let home = agy_home.filter(|h| !h.is_empty()).map(PathBuf::from).filter(|h| !same(h));
    if home.is_some() {
        return Ok(home);
    }
    if sandboxed_copy || agy_root.is_some_and(|r| !r.is_empty()) {
        return Err("This copy of the app keeps its sessions apart from your own, and agy always writes to \
                    ~/.gemini/antigravity-cli. Set CCM_AGY_HOME to a separate home to run agy here."
            .into());
    }
    Ok(None)
}

pub fn spawn_home() -> Result<Option<PathBuf>, String> {
    let var = |k: &str| std::env::var(k).ok();
    let copy = crate::agent_bridge::mode() != crate::agent_bridge::Mode::Off;
    home_for(var("CCM_AGY_HOME").as_deref(), var("CCM_AGY_ROOT").as_deref(), copy, crate::agent_bridge::real_home().as_deref())
}

/// The store the `agy` this app starts writes into.
pub fn write_root(home: Option<&Path>) -> Option<PathBuf> {
    match home {
        Some(h) => Some(h.join(".gemini").join("antigravity-cli")),
        None => paths::default_agy_root(),
    }
}

/// `agy` for a session: `conversation` resumes one, `None` starts one, logging to `log_file`.
pub fn launch(conversation: Option<&str>, log_file: Option<PathBuf>, home: Option<&Path>) -> Result<Launch, String> {
    let cfg = crate::config::load();
    let entry = find_agy(&cfg.sessions.agy.binary_path)?;
    let mut argv = vec![entry.program];
    argv.extend(agy_args(&cfg.sessions.agy, conversation, log_file.as_deref()));
    let env = home.map(|h| vec![("HOME".to_string(), h.to_string_lossy().into_owned())]).unwrap_or_default();
    Ok(Launch {
        argv,
        path: entry.path,
        env,
        env_remove: vec!["CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS".into()],
        log_file,
    })
}

#[derive(Serialize)]
pub struct AgyBinary {
    /// The `agy` that would run.
    pub path: Option<String>,
    pub error: Option<String>,
    /// Whether `path` is the Settings override rather than the one found.
    pub overridden: bool,
}

/// Which `agy` a terminal would start, for Settings and the `+ New` menu.
#[tauri::command]
pub async fn check_agy_binary(override_path: Option<String>) -> AgyBinary {
    let o = override_path.unwrap_or_default();
    let overridden = !o.trim().is_empty();
    let found = tauri::async_runtime::spawn_blocking(move || find_agy(&o)).await.map_err(|e| e.to_string());
    match found.and_then(|r| r) {
        Ok(e) => AgyBinary { path: Some(resolved(&e)), error: None, overridden },
        Err(e) => AgyBinary { path: None, error: Some(e.replace("\r\n", " ")), overridden },
    }
}

fn resolved(e: &Entrypoint) -> String {
    if e.program.contains('/') {
        return e.program.clone();
    }
    e.path
        .as_deref()
        .and_then(|p| p.split(':').map(|d| Path::new(d).join(&e.program)).find(|c| terminal::is_executable(c)))
        .map_or_else(|| e.program.clone(), |p| p.to_string_lossy().into_owned())
}

/// Private to this user: `<tmp>/ccm-agy-logs-<uid>`, made `0700` and refused if anyone else owns it.
fn log_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let uid = unsafe { libc::getuid() };
    let dir = std::env::temp_dir().join(format!("ccm-agy-logs-{uid}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let md = std::fs::symlink_metadata(&dir)?;
    if !md.is_dir() || md.uid() != uid || md.permissions().mode() & 0o077 != 0 {
        return Err(std::io::Error::other(format!("{} is not a private directory", dir.display())));
    }
    Ok(dir)
}

/// A new, empty `0600` log for a fresh `agy`, named after this app's pid so a later launch can sweep it.
pub fn new_log_file(pty_key: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = log_dir()?.join(format!("agy-{}-{pty_key}.log", std::process::id()));
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    Ok(path)
}

/// The pid a log was made under, from `agy-<pid>-<key>.log`.
fn log_pid(name: &str) -> Option<i32> {
    name.strip_prefix("agy-")?.split('-').next()?.parse().ok()
}

/// Remove logs a crashed app left behind: those whose app process no longer exists.
pub fn sweep_logs() {
    let Ok(dir) = log_dir() else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(log_pid) else { continue };
        // EPERM is a live process of someone else's; only ESRCH means gone.
        let dead = unsafe { libc::kill(pid, 0) } == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if dead {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The conversation `agy` logged it is streaming, from `Streaming conversation <uuid>`.
pub fn conversation_in(log: &str) -> Option<Uuid> {
    const MARK: &str = "Streaming conversation ";
    log.match_indices(MARK).find_map(|(i, _)| {
        let rest = &log[i + MARK.len()..];
        Uuid::parse_str(rest.get(..36)?).ok()
    })
}

fn scan_log(path: &Path) -> Option<Uuid> {
    conversation_in(&String::from_utf8_lossy(&std::fs::read(path).ok()?))
}

/// Conversations made in `cwd` since `since` that a live `agy` holds and no terminal of ours runs: the
/// candidates for a pending tab whose log never named one.
fn new_held_sessions(root: &Path, cwd: &str, since: i64, hosted: &HashSet<String>) -> Vec<Uuid> {
    let Ok(entries) = std::fs::read_dir(paths::agy_conversations_dir(root)) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|e| SessionFiles::from_db(&e.path()))
        .filter(|f| !hosted.contains(&f.id.to_string()))
        .filter(|f| {
            let born = std::fs::metadata(&f.db).and_then(|m| m.created().or_else(|_| m.modified())).ok();
            born.is_some_and(|t| t >= std::time::UNIX_EPOCH + Duration::from_secs(since.max(1) as u64 - 1))
        })
        .filter(|f| presence::is_locked(&f.presence_lock()))
        .filter(|f| agy::read_cwd(&f.db).as_deref() == Some(cwd))
        .map(|f| f.id)
        .collect()
}

/// Point PTY `pty_key` at conversation `id` and tell every window, or tell its own about the clash.
pub fn bind(app: &AppHandle, pty_key: &str, id: Uuid, root: Option<&Path>) {
    let Some(state) = app.try_state::<Mutex<TerminalState>>() else { return };
    let new_id = id.to_string();
    let Ok(outcome) = state.lock().map(|mut g| g.rekey(pty_key, &new_id)) else { return };
    match outcome {
        Rekey::Bound { old, owner } => {
            let file_path = root.map(|r| paths::agy_conversations_dir(r).join(format!("{id}.db")));
            let _ = app.emit(
                "terminal-session-bound",
                json!({ "ptyKey": pty_key, "oldId": old, "newId": new_id, "filePath": file_path, "owner": owner }),
            );
            terminal::wake_poller(app);
        }
        Rekey::Conflict { old, owner, existing_owner } => {
            let _ = app.emit_to(
                owner.as_str(),
                "terminal-bind-conflict",
                json!({ "ptyKey": pty_key, "oldId": old, "conflictId": new_id, "existingOwner": existing_owner }),
            );
        }
        Rekey::Unchanged => {}
    }
}

/// Bind the pending tabs started in `cwd` whose log already names their conversation, before deciding that a
/// conversation some `agy` holds there is someone else's.
pub fn bind_pending_in(app: &AppHandle, cwd: &str, root: Option<&Path>) {
    let pending = app
        .try_state::<Mutex<TerminalState>>()
        .and_then(|s| s.lock().ok().map(|g| g.pending_agy_in(cwd)))
        .unwrap_or_default();
    for (key, log, _) in pending {
        if let Some(id) = log.as_deref().and_then(scan_log) {
            bind(app, &key, id, root);
        }
    }
}

/// How long after the first Enter the log may stay silent before the fallback looks for the conversation.
const FALLBACK_AFTER_SECS: i64 = 2;

pub struct BindWatch {
    pub app: AppHandle,
    pub pty_key: String,
    pub log_file: Option<PathBuf>,
    pub root: Option<PathBuf>,
    pub cwd: String,
    pub started_at: i64,
    pub first_enter: Arc<AtomicI64>,
    pub stop: Arc<AtomicBool>,
}

impl BindWatch {
    /// Watch a pending tab until it binds or closes: its log says which conversation `agy` streams; failing
    /// that, the one new conversation in its directory a live `agy` holds.
    pub fn spawn(self) {
        std::thread::spawn(move || {
            let mut tick = 0u32;
            while !self.stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(150));
                tick += 1;
                if let Some(id) = self.log_file.as_deref().and_then(scan_log) {
                    return bind(&self.app, &self.pty_key, id, self.root.as_deref());
                }
                let entered = self.first_enter.load(Ordering::Relaxed);
                if entered == 0 || terminal::now_secs() - entered < FALLBACK_AFTER_SECS || !tick.is_multiple_of(7) {
                    continue;
                }
                let Some(root) = self.root.as_deref() else { continue };
                let hosted: HashSet<String> = self
                    .app
                    .try_state::<Mutex<TerminalState>>()
                    .and_then(|s| s.lock().ok().map(|g| g.hosted().into_iter().map(|h| h.session_id).collect()))
                    .unwrap_or_default();
                if let [id] = new_held_sessions(root, &self.cwd, self.started_at, &hosted)[..] {
                    return bind(&self.app, &self.pty_key, id, Some(root));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(mode: &str, auto: bool, sandbox: bool) -> AgySettings {
        AgySettings { execution_mode: mode.into(), auto_approve: auto, sandbox, binary_path: String::new() }
    }

    #[test]
    fn resuming_passes_the_conversation_and_the_chosen_flags() {
        let args = agy_args(&settings("plan", true, true), Some("abc"), None);
        assert_eq!(args, ["--conversation", "abc", "--dangerously-skip-permissions", "--mode", "plan", "--sandbox"]);
    }

    #[test]
    fn a_fresh_start_logs_to_its_own_file() {
        let args = agy_args(&settings("default", false, false), None, Some(Path::new("/t/agy.log")));
        assert_eq!(args, ["--log-file", "/t/agy.log"]);
    }

    #[test]
    fn an_unknown_mode_leaves_agy_its_own() {
        for mode in ["default", "", "bogus", "PLAN"] {
            assert!(!agy_args(&settings(mode, false, false), None, None).contains(&"--mode".to_string()), "{mode}");
        }
        assert!(agy_args(&settings("accept-edits", false, false), None, None).contains(&"accept-edits".to_string()));
    }

    #[test]
    fn a_sandboxed_copy_runs_agy_only_under_a_home_of_its_own() {
        let real = Path::new("/Users/me");
        assert_eq!(home_for(None, None, false, Some(real)), Ok(None), "the user's own app uses their home");
        assert!(home_for(None, None, true, Some(real)).is_err(), "agent or guided copy");
        assert!(home_for(None, Some("/tmp/agy"), false, Some(real)).is_err(), "a sandboxed store");
        assert!(home_for(Some("/Users/me"), Some("/tmp/agy"), true, Some(real)).is_err(), "the real home is no sandbox");
        assert_eq!(home_for(Some("/tmp/h"), Some("/tmp/agy"), true, Some(real)), Ok(Some(PathBuf::from("/tmp/h"))));
        assert_eq!(home_for(Some(""), Some(""), false, Some(real)), Ok(None), "empty means unset");
        #[cfg(unix)]
        {
            let tmp = std::env::temp_dir().join(format!("ccm-home-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(tmp.join("me")).unwrap();
            std::os::unix::fs::symlink(tmp.join("me"), tmp.join("link")).unwrap();
            let link = tmp.join("link");
            assert!(home_for(link.to_str(), Some("/tmp/agy"), true, Some(&tmp.join("me"))).is_err(), "a link to the real home");
            std::fs::remove_dir_all(&tmp).ok();
        }
    }

    #[test]
    fn the_log_line_names_the_conversation() {
        let id = "50289ff9-f439-4ec4-a587-3d33464a03a5";
        let log = format!(
            "I1125 04:22:16.793502      41 server.go:2782] Language server version: 1.5.16\n\
             I1125 04:22:24.369742       1 conversation_manager.go:1282] Streaming conversation {id}\n"
        );
        assert_eq!(conversation_in(&log), Some(Uuid::parse_str(id).unwrap()));
        assert_eq!(conversation_in("Streaming conversation 50289ff9-f439"), None, "a line still being written");
        assert_eq!(conversation_in("nothing yet"), None);
    }

    #[test]
    fn swept_logs_are_named_by_the_app_pid() {
        assert_eq!(log_pid("agy-4242-6f1c2d3e-aaaa-4bbb-8ccc-123456789abc.log"), Some(4242));
        assert_eq!(log_pid("cli-20261125_042216.log"), None);
    }

    #[test]
    fn a_new_log_is_private_to_this_user() {
        use std::os::unix::fs::PermissionsExt;
        let p = new_log_file(&Uuid::new_v4().to_string()).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(p.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_missing_override_says_where_to_fix_it() {
        let err = find_agy("~/definitely/not/agy").unwrap_err();
        assert!(err.contains("not an executable") && err.contains("Settings"), "{err}");
    }
}
