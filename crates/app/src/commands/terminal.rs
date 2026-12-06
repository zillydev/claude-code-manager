//! The terminal commands: open a session's PTY in a window (one per session app-wide), type into it, resize and
//! close it.

use std::sync::Mutex;

use crate::chat::HostKind;
use crate::terminal::{self, TerminalState};

use claude_code_manager_core::session::raw::{first_cwd, read_raw};
use claude_code_manager_core::store;
use claude_code_manager_core::store::paths;
use claude_code_manager_core::store::Provider;
use serde::Serialize;
use tauri::{AppHandle, Manager};

#[derive(Serialize)]
pub struct TerminalOpenResult {
    /// "started" | "reused" | "busy" | "external_lock" | "closing".
    pub status: String,
    /// The PTY the window now talks to, when "started" or "reused".
    pub pty_key: Option<String>,
    /// Owner window label when `busy`, so the frontend can offer "switch to it".
    pub owner: Option<String>,
    /// The busy host's kind, telling "live in chat here" from "open in another window".
    pub host: Option<HostKind>,
}

impl TerminalOpenResult {
    fn of(status: &str, pty_key: Option<&str>, owner: Option<&str>, host: Option<HostKind>) -> Self {
        TerminalOpenResult { status: status.into(), pty_key: pty_key.map(str::to_string), owner: owner.map(str::to_string), host }
    }
}

/// Where and how a host starts, worked out before taking the pool's lock.
pub(crate) struct Plan {
    pub cwd: String,
    pub fresh: bool,
}

/// Rejects an id that is not a UUID: session ids reach the CLI's argv, where one starting with `-` reads as a flag.
pub(crate) fn valid_id(what: &str, id: &str) -> Result<(), String> {
    uuid::Uuid::parse_str(id).map(|_| ()).map_err(|_| format!("invalid {what}: {id:?}"))
}

/// The owner and kind of the session's host, for a `busy` answer.
pub(crate) fn busy_with(pool: &TerminalState, session_id: &str) -> (Option<String>, Option<HostKind>) {
    pool.occupant(session_id).map_or((None, None), |(o, k)| (Some(o.to_string()), Some(k)))
}

pub(crate) fn plan_claude(session_id: &str, file_path: &str, new_cwd: Option<String>) -> Result<Plan, String> {
    // `new_cwd` Some → a session created here, spawned in that dir. None → resume
    // an existing session, cwd from its first cwd event.
    let file_exists = new_cwd.is_some() && session_file_exists(std::path::Path::new(file_path), session_id);
    match launch_plan(new_cwd, file_exists) {
        (Some(cwd), fresh) => Ok(Plan { cwd, fresh }),
        (None, _) => {
            let lines = read_raw(std::path::Path::new(file_path)).map_err(|e| e.to_string())?;
            let cwd = first_cwd(&lines).ok_or("could not determine the session's working directory")?;
            Ok(Plan { cwd, fresh: false })
        }
    }
}

/// A pending tab starts a conversation in the directory it was made for; any other resumes one.
fn plan_agy(session_id: &str, file_path: &str, new_cwd: Option<String>) -> Result<Plan, String> {
    if terminal::is_pending(session_id) {
        let cwd = new_cwd.ok_or("a new agy session needs a directory")?;
        return Ok(Plan { cwd, fresh: true });
    }
    let db = std::path::Path::new(file_path);
    if !db.is_file() {
        return Err(format!("no agy session at {file_path}"));
    }
    let cwd = store::agy::read_cwd(db)
        .or(new_cwd)
        .ok_or("could not determine the session's working directory")?;
    Ok(Plan { cwd, fresh: false })
}

/// How a window may take a session's terminal right now; `None` when it may spawn one.
fn taken(guard: &TerminalState, session_id: &str, label: &str) -> Option<TerminalOpenResult> {
    if let Some(kind) = guard.closing(session_id) {
        return Some(TerminalOpenResult::of("closing", None, None, Some(kind)));
    }
    match terminal::open_decision(guard.occupant(session_id), label, HostKind::Terminal) {
        terminal::OpenDecision::Reuse => Some(TerminalOpenResult::of("reused", guard.key_of(session_id), None, None)),
        terminal::OpenDecision::Busy => {
            let (owner, host) = busy_with(guard, session_id);
            Some(TerminalOpenResult::of("busy", None, owner.as_deref(), host))
        }
        terminal::OpenDecision::Spawn => None,
    }
}

/// Before calling a held conversation someone else's: it may be our own pending tab's, not bound yet.
fn bind_own_pending(app: &AppHandle, session_id: &str, cwd: &str, root: Option<&std::path::Path>) {
    crate::agy_terminal::bind_pending_in(app, cwd, root);
    let Ok(id) = uuid::Uuid::parse_str(session_id) else { return };
    let state = app.state::<Mutex<TerminalState>>();
    let Ok(pending) = state.lock().map(|g| if g.key_of(session_id).is_some() { Vec::new() } else { g.pending_agy_in(cwd) }) else {
        return;
    };
    // The one tab started in its directory before the conversation existed is the one that made it.
    let born = std::fs::metadata(paths::agy_conversations_dir(root.unwrap_or(std::path::Path::new(""))).join(format!("{id}.db")))
        .and_then(|m| m.created().or_else(|_| m.modified()))
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    if let ([(key, _, started)], Some(born)) = (pending.as_slice(), born) {
        if *started <= born {
            crate::agy_terminal::bind(app, key, id, root);
        }
    }
}

/// Open a session's terminal in this window, one PTY per session app-wide: reuse, refuse ("busy", or for `agy`
/// held outside the app "external_lock" unless `force`), or spawn under the `pty_key` the window already listens on.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn terminal_open(
    session_id: String,
    file_path: String,
    rows: u16,
    cols: u16,
    new_cwd: Option<String>,
    provider: Option<Provider>,
    pty_key: Option<String>,
    force: Option<bool>,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<TerminalOpenResult, String> {
    let label = window.label().to_string();
    let provider = provider.or_else(|| Provider::try_from_path(std::path::Path::new(&file_path))).unwrap_or_default();
    if !terminal::is_pending(&session_id) {
        valid_id("session id", &session_id)?;
    }
    let pty_key = pty_key.filter(|k| !k.is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let sid = session_id.clone();
    let fp = file_path.clone();
    let plan = tauri::async_runtime::spawn_blocking(move || match provider {
        Provider::Claude => plan_claude(&sid, &fp, new_cwd),
        Provider::Agy => plan_agy(&sid, &fp, new_cwd),
        Provider::Codex => Err("the app does not open Codex sessions".to_string()),
    })
    .await
    .map_err(|e| e.to_string())??;
    let home = match provider {
        Provider::Agy => crate::agy_terminal::spawn_home()?,
        Provider::Claude | Provider::Codex => None,
    };
    let agy_root = crate::agy_terminal::write_root(home.as_deref());

    let state = app.state::<Mutex<TerminalState>>();
    let early = taken(&*state.lock().map_err(|e| e.to_string())?, &session_id, &label);
    if let Some(r) = early {
        return Ok(r);
    }
    if provider == Provider::Agy && !plan.fresh && !force.unwrap_or(false) {
        let held = store::agy::SessionFiles::from_db(std::path::Path::new(&file_path))
            .is_some_and(|f| store::agy::presence::is_locked(&f.presence_lock()));
        if held {
            bind_own_pending(&app, &session_id, &plan.cwd, agy_root.as_deref());
            let guard = state.lock().map_err(|e| e.to_string())?;
            return Ok(taken(&guard, &session_id, &label).unwrap_or_else(|| TerminalOpenResult::of("external_lock", None, None, None)));
        }
    }

    let log_file = match provider {
        Provider::Agy if plan.fresh => Some(crate::agy_terminal::new_log_file(&pty_key).map_err(|e| format!("failed to start terminal: {e}"))?),
        _ => None,
    };
    let launch = match provider {
        Provider::Claude => crate::agent_bridge::refuse_lane_cwd(&plan.cwd).and_then(|()| terminal::terminal_launch(&session_id, plan.fresh)),
        Provider::Agy => {
            let conversation = (!plan.fresh).then_some(session_id.as_str());
            crate::agy_terminal::launch(conversation, log_file.clone(), home.as_deref())
        }
        Provider::Codex => Err("the app does not open Codex sessions".to_string()),
    };
    let launch = launch.inspect_err(|_| {
        if let Some(l) = &log_file {
            let _ = std::fs::remove_file(l);
        }
    })?;
    let cwd = plan.cwd.clone();

    let mut guard = state.lock().map_err(|e| e.to_string())?;
    // Re-checked under the lock: two windows racing one session must not both spawn.
    if let Some(r) = taken(&guard, &session_id, &label) {
        return Ok(r);
    }
    let spec = terminal::Spawn { label, pty_key: pty_key.clone(), session_id, provider, cwd: plan.cwd, rows, cols, launch };
    let handle = terminal::spawn_terminal(app.clone(), spec).map_err(|e| format!("failed to start terminal: {e}"))?;
    if provider == Provider::Agy && plan.fresh {
        let (log_file, first_enter, stop) = handle.bind_inputs();
        crate::agy_terminal::BindWatch {
            app: app.clone(),
            pty_key: pty_key.clone(),
            log_file,
            root: agy_root,
            cwd,
            started_at: handle.started_at(),
            first_enter,
            stop,
        }
        .spawn();
    }
    guard.insert(terminal::Host::Pty(handle));
    drop(guard);
    terminal::wake_poller(&app);
    Ok(TerminalOpenResult::of("started", Some(&pty_key), None, None))
}

/// `(known cwd, fresh)` for a terminal spawn. Fresh (`--session-id`) only while
/// claude has no file for the id: it refuses `--session-id` once one exists.
fn launch_plan(new_cwd: Option<String>, file_exists: bool) -> (Option<String>, bool) {
    let fresh = new_cwd.is_some() && !file_exists;
    (new_cwd, fresh)
}

/// Whether claude has a `.jsonl` for this id in any project dir: claude names the
/// dir from the realpath'd cwd and truncates long ones, so ours can differ.
fn session_file_exists(file_path: &std::path::Path, session_id: &str) -> bool {
    if file_path.is_file() {
        return true;
    }
    let Some(projects) = file_path.parent().and_then(|d| d.parent()) else { return false };
    let name = format!("{session_id}.jsonl");
    std::fs::read_dir(projects)
        .map(|dirs| dirs.flatten().any(|d| d.path().join(&name).is_file()))
        .unwrap_or(false)
}

#[tauri::command]
pub fn terminal_input(pty_key: String, data: String, app: AppHandle) -> Result<(), String> {
    app.state::<Mutex<TerminalState>>()
        .lock()
        .map_err(|e| e.to_string())?
        .write(&pty_key, data.as_bytes())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn terminal_resize(pty_key: String, rows: u16, cols: u16, app: AppHandle) -> Result<(), String> {
    app.state::<Mutex<TerminalState>>()
        .lock()
        .map_err(|e| e.to_string())?
        .resize(&pty_key, rows, cols);
    Ok(())
}

/// Stop a terminal, by its key or by the session it runs, and return once its process is reaped: a caller
/// about to delete the session must not race a CLI still writing it.
#[tauri::command]
pub async fn terminal_close(pty_key: Option<String>, session_id: Option<String>, app: AppHandle) -> Result<(), String> {
    let handle = {
        let state = app.state::<Mutex<TerminalState>>();
        let mut guard = state.lock().map_err(|e| e.to_string())?;
        let Some(key) = guard.resolve(pty_key.as_deref(), session_id.as_deref()) else { return Ok(()) };
        guard.take(&key)
    };
    let Some(handle) = handle else { return Ok(()) };
    let barrier = app.state::<terminal::TeardownBarrier>().inner().clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _in_flight = barrier.enter();
        terminal::teardown(vec![handle], Some(&app2), std::time::Instant::now() + terminal::CLOSE_GRACE);
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{launch_plan, session_file_exists, valid_id};
    use std::path::{Path, PathBuf};

    const ID: &str = "11111111-2222-4333-8444-555555555555";

    fn projects(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("cm-launch-{}-{name}", std::process::id())).join("projects");
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("-ours")).unwrap();
        p
    }

    fn ours(projects: &Path) -> PathBuf {
        projects.join("-ours").join(format!("{ID}.jsonl"))
    }

    #[test]
    fn a_new_session_spawns_fresh_until_its_file_exists() {
        assert_eq!(launch_plan(Some("/x".into()), false), (Some("/x".into()), true));
    }

    #[test]
    fn a_restarted_new_session_resumes_once_its_file_exists() {
        assert_eq!(launch_plan(Some("/x".into()), true), (Some("/x".into()), false));
    }

    #[test]
    fn an_existing_session_always_resumes() {
        assert_eq!(launch_plan(None, true), (None, false));
        assert_eq!(launch_plan(None, false), (None, false));
    }

    #[test]
    fn only_a_uuid_is_a_valid_id() {
        assert!(valid_id("session id", ID).is_ok());
        for bad in ["", "--dangerously-skip-permissions", "-p", "abc", "11111111-2222-4333-8444-55555555555"] {
            assert!(valid_id("session id", bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn no_file_means_no_session_yet() {
        let p = projects("none");
        assert!(!session_file_exists(&ours(&p), ID));
    }

    #[test]
    fn a_file_with_no_conversation_still_counts() {
        // claude's `--session-id` check is a bare stat, so an empty file blocks it too.
        let p = projects("empty");
        std::fs::write(ours(&p), "").unwrap();
        assert!(session_file_exists(&ours(&p), ID));
    }

    #[test]
    fn a_file_claude_wrote_under_another_project_dir_counts() {
        let p = projects("elsewhere");
        std::fs::create_dir_all(p.join("-private-tmp-x")).unwrap();
        std::fs::write(p.join("-private-tmp-x").join(format!("{ID}.jsonl")), "{}\n").unwrap();
        assert!(session_file_exists(&ours(&p), ID));
    }
}
