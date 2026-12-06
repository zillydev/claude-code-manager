//! The sessions list and its live status, and commands acting on one session's file: create, delete, fork,
//! and previews of its messages.

use crate::chat::HostKind;
use crate::shared::Shared;

use claude_code_manager_core::session::clone::{clone_prefix, CloneOpts, CommitResult};
use claude_code_manager_core::session::raw::{first_cwd, read_raw};
use claude_code_manager_core::session::status::{FileTurn, SessionState, Verdict};
use claude_code_manager_core::session::summary::SessionSummary;
use claude_code_manager_core::store;
use claude_code_manager_core::store::paths;
use claude_code_manager_core::store::Provider;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager};

use super::session_roots;

/// The sessions list, served from the app-global `Shared` cache (computed once,
/// single-flight, refreshed by the background poller). discover() fully parses
/// every session file, so it runs at most once across all windows;
/// the blocking pool keeps it off the Tauri main thread on a cold cache.
#[tauri::command]
pub async fn list_sessions(app: AppHandle) -> Result<Vec<SessionSummary>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<SessionSummary>, String> {
        app.state::<Shared>().sessions(&session_roots()?)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Every tool called in the discovered sessions, most used first — `tool:` autocomplete.
#[tauri::command]
pub async fn tool_names(app: AppHandle) -> Result<Vec<store::ToolCount>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<store::ToolCount>, String> {
        app.state::<Shared>().tool_counts(&session_roots()?)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Force a re-discovery (manual ↻) and broadcast so every window re-pulls.
#[tauri::command]
pub async fn refresh_sessions(app: AppHandle) -> Result<Vec<SessionSummary>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<SessionSummary>, String> {
        let sessions = app.state::<Shared>().refresh_sessions(&session_roots()?)?;
        let _ = app.emit("sessions-changed", ());
        Ok(sessions)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Delete a session: a Claude session moves to the app trash (recoverable); an Agy session, which has no trash, is
/// removed for good.
#[tauri::command]
pub async fn delete_session(file_path: String) -> Result<(), String> {
    let path = PathBuf::from(&file_path);
    let provider = Provider::try_from_path(&path).ok_or("no session file to delete")?;
    crate::agent_bridge::refuse_in_agent_for(provider, &path, "delete a session")?;
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        match provider {
            Provider::Claude => {
                let root = paths::default_claude_root().ok_or("could not locate ~/.claude")?;
                store::trash_session(&root, &path).map_err(|e| e.to_string())?;
            }
            Provider::Agy => {
                for warning in store::agy::delete::delete(&path).map_err(|e| format!("{e:#}"))? {
                    eprintln!("[delete_session] {} deleted, but an Antigravity CLI index kept it: {warning}", path.display());
                }
            }
            Provider::Codex => return Err("the app does not delete Codex sessions".to_string()),
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Fork a session after the message `fork_uuid`, by uuid rather than a live-tail index, which can be batch-local.
/// See [`clone_prefix`] and [`store::agy::fork::fork`].
#[tauri::command]
pub async fn fork_session(
    file_path: String,
    fork_uuid: String,
) -> Result<CommitResult, String> {
    let path = PathBuf::from(&file_path);
    let provider = Provider::try_from_path(&path).ok_or("no session file to fork")?;
    crate::agent_bridge::refuse_in_agent_for(provider, &path, "fork a session")?;
    let cut = uuid::Uuid::parse_str(&fork_uuid).map_err(|e| format!("invalid fork uuid: {e}"))?;
    // Both copy and rewrite a potentially large session: off the main thread.
    tauri::async_runtime::spawn_blocking(move || -> Result<CommitResult, String> {
        match provider {
            Provider::Claude => {
                let root = paths::default_claude_root().ok_or("could not locate ~/.claude")?;
                let lines = read_raw(&path).map_err(|e| e.to_string())?;
                // Launch cwd (first cwd in file order) so the copy lands in the same
                // project dir as the source and stays resumable.
                let cwd = first_cwd(&lines).unwrap_or_else(|| ".".to_string());
                let opts = CloneOpts { target_cwd: cwd };
                clone_prefix(&root, &lines, cut, &opts).map_err(|e| e.to_string())
            }
            Provider::Agy => store::agy::fork::fork(&path, cut).map_err(|e| format!("{e:#}")),
            Provider::Codex => Err("the app does not fork Codex sessions".to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct MessagePreview {
    pub uuid: String,
    pub snippet: String,
    /// Epoch seconds of the message, when known.
    pub timestamp: Option<i64>,
    /// Set when the message is previewed by a tool call rather than text.
    pub tool: Option<store::ToolPreview>,
}

/// One-line previews (+ time) for specific message uuids in one session file —
/// the bookmark browser labels bookmarks of sessions that aren't open. Uuids
/// that don't resolve to a text turn are simply omitted; the frontend renders
/// its own fallback for those.
#[tauri::command]
pub async fn message_previews(
    file_path: String,
    uuids: Vec<String>,
) -> Result<Vec<MessagePreview>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<MessagePreview>, String> {
        let wanted: std::collections::HashSet<uuid::Uuid> =
            uuids.iter().filter_map(|u| uuid::Uuid::parse_str(u).ok()).collect();
        let found = store::message_previews(std::path::Path::new(&file_path), &wanted);
        Ok(found
            .into_iter()
            .map(|(u, p)| MessagePreview {
                uuid: u.to_string(),
                snippet: p.snippet,
                timestamp: p.ts.map(|t| t.timestamp()),
                tool: p.tool,
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The effort each of a session's subagents ran at, keyed by the Agent call that launched it.
#[tauri::command]
pub async fn agent_efforts(file_path: String) -> Result<std::collections::HashMap<String, String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        claude_code_manager_core::session::subagents::agent_efforts(std::path::Path::new(&file_path))
    })
    .await
    .map_err(|e| e.to_string())
}

/// One session's live status: the status machine's state and its verdict.
#[derive(Serialize, Clone, Debug)]
pub struct SessionActivity {
    pub id: String,
    /// The newest turn's time, epoch seconds; the spawn for a hosted session with none yet.
    pub last_event_at: i64,
    /// ccm is running this session's `claude` process (a terminal tab or a chat).
    pub hosted: bool,
    /// Which kind of host runs it (`None` unless `hosted`).
    pub host: Option<HostKind>,
    /// Label of the window whose terminal or chat runs this session (`None` unless `hosted`).
    pub owner: Option<String>,
    /// Set while the session runs in a terminal but has no conversation yet.
    pub pending: Option<crate::activity::PendingSession>,
    #[serde(skip)]
    pub state: SessionState,
    pub status: Verdict,
}

impl SessionActivity {
    /// A row from the session file's region alone.
    pub fn from_file(id: String, file: FileTurn) -> Self {
        SessionActivity {
            id,
            last_event_at: file.last_at().unwrap_or(0),
            hosted: false,
            host: None,
            owner: None,
            pending: None,
            state: SessionState { file, ..Default::default() },
            status: Verdict::default(),
        }
    }
}

/// The sidebar "running"/"unread" signal, served from the `Shared` cache that
/// the background poller refreshes. A cheap clone — the actual scan happens once
/// app-wide in the poller, not per window. Windows get live updates via the
/// "activity-updated" broadcast; this is just the initial pull on mount.
#[tauri::command]
pub fn session_activity(app: AppHandle) -> Result<Vec<SessionActivity>, String> {
    Ok(app.state::<Shared>().activity())
}

#[derive(Serialize)]
pub struct NewSessionResult {
    pub session_id: String,
    /// Empty for `agy`, which names its file only once the first prompt makes the conversation.
    pub file_path: String,
    pub provider: Provider,
}

/// Allocate a new session id + its file path under a chosen working directory.
/// Does NOT spawn — the terminal owns the spawn (`terminal_open` with `new_cwd`),
/// so no output is lost to a reconnect. `claude --session-id` creates the file;
/// `agy` takes no id, so its tab runs under `pending:<nonce>` until it binds.
#[tauri::command]
pub fn new_session(cwd: String, provider: Option<Provider>) -> Result<NewSessionResult, String> {
    if !std::path::Path::new(&cwd).is_dir() {
        return Err(format!("not a directory: {cwd}"));
    }
    let id = uuid::Uuid::new_v4();
    match provider.unwrap_or_default() {
        Provider::Agy => {
            Ok(NewSessionResult { session_id: format!("pending:{id}"), file_path: String::new(), provider: Provider::Agy })
        }
        Provider::Claude => {
            let root = paths::default_claude_root().ok_or("could not locate ~/.claude")?;
            let file_path = paths::session_file_path(&root, &cwd, id).to_string_lossy().to_string();
            Ok(NewSessionResult { session_id: id.to_string(), file_path, provider: Provider::Claude })
        }
        Provider::Codex => Err("the app does not start Codex sessions".to_string()),
    }
}

#[derive(serde::Deserialize)]
pub struct BranchRef {
    pub file_path: String,
    pub message_uuid: String,
}

#[derive(Serialize)]
pub struct BranchSnippet {
    pub message_uuid: String,
    pub snippet: String,
    /// Whether this message is actually rendered in the parent's transcript.
    /// A branch point on an edited-away branch resolves a snippet (we scan the
    /// whole file) but isn't shown, so the UI can't scroll to it.
    pub on_path: bool,
}

/// Resolve short previews for fork/copy branch-point messages. Each branch
/// message lives in a parent session's file; groups by file so each parent is
/// parsed once. Unresolvable uuids are simply omitted. Off the UI thread.
#[tauri::command]
pub async fn resolve_branch_messages(refs: Vec<BranchRef>) -> Result<Vec<BranchSnippet>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<BranchSnippet>, String> {
        use std::collections::{HashMap, HashSet};
        let mut by_file: HashMap<String, HashSet<uuid::Uuid>> = HashMap::new();
        for r in &refs {
            if let Ok(id) = uuid::Uuid::parse_str(&r.message_uuid) {
                by_file.entry(r.file_path.clone()).or_default().insert(id);
            }
        }
        // A branch point is reachable only if its parent's transcript renders it; one on an
        // edited-away branch still gets its label.
        let mut found: HashMap<uuid::Uuid, store::BranchSnippet> = HashMap::new();
        for (file, wanted) in &by_file {
            found.extend(store::branch_snippets(std::path::Path::new(file), wanted));
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for r in &refs {
            if let Ok(id) = uuid::Uuid::parse_str(&r.message_uuid) {
                if seen.insert(id) {
                    if let Some(s) = found.get(&id) {
                        out.push(BranchSnippet {
                            message_uuid: r.message_uuid.clone(),
                            snippet: s.snippet.clone(),
                            on_path: s.on_path,
                        });
                    }
                }
            }
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}
