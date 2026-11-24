use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::sync::Mutex;

use crate::terminal::{self, TerminalState};

use claude_code_manager_core::session::clone::{clone_prefix, CloneOpts};
use claude_code_manager_core::session::edit::CommitResult;
use claude_code_manager_core::session::parse::parse_tail;
use claude_code_manager_core::session::raw::{first_cwd, read_raw};
use claude_code_manager_core::session::render::{
    extend_stats, render_appended, render_session, tool_result_updates, tree_messages,
    RenderedImage, RenderedSession, SessionStats,
};
use claude_code_manager_core::session::status::{FileTurn, SessionState, Verdict};
use claude_code_manager_core::session::summary::{self, SessionSummary};
use claude_code_manager_core::session::tree;
use claude_code_manager_core::store;
use claude_code_manager_core::store::paths::{self, Roots};
use claude_code_manager_core::store::watcher;
use claude_code_manager_core::store::Provider;

use crate::shared::Shared;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager};

/// Mutable state shared between tauri commands — one live-tail watcher per
/// window, keyed by the window's label, so multiple windows tail different
/// sessions without clobbering each other.
#[derive(Default)]
pub struct WatcherState {
    pub watchers: HashMap<String, watcher::FileWatcher>,
    /// Per window, the number of its newest open or stop.
    opens: HashMap<String, u64>,
}

impl WatcherState {
    /// Starts an open (or a stop) in `label`, superseding any still in flight; returns its number.
    pub fn begin(&mut self, label: &str) -> u64 {
        let n = self.opens.entry(label.to_string()).or_insert(0);
        *n += 1;
        *n
    }

    /// Whether open `seq` is still the window's newest: a superseded one must not install its watcher.
    pub fn is_latest(&self, label: &str, seq: u64) -> bool {
        self.opens.get(label) == Some(&seq)
    }

    /// Drops a closed window's watcher and makes any open still in flight stale.
    pub fn forget_window(&mut self, label: &str) {
        self.watchers.remove(label);
        self.opens.remove(label);
    }
}

/// Both providers' session roots; an error only when neither can be located.
pub fn session_roots() -> Result<Roots, String> {
    let roots = Roots::from_env();
    if roots.is_empty() {
        return Err("could not locate ~/.claude or ~/.gemini/antigravity-cli".into());
    }
    Ok(roots)
}

/// Whether a command was handed an Agy session's file: its Claude Code path must not touch one.
fn is_agy(file_path: &str) -> bool {
    Provider::try_from_path(std::path::Path::new(file_path)) == Some(Provider::Agy)
}

/// What the app does not do to an Agy session, said the same way by every command that won't.
fn agy_unsupported(doing: &str) -> String {
    format!("{doing} an Antigravity CLI session is not supported.")
}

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

#[derive(serde::Deserialize)]
pub struct SearchFileDto {
    pub file_path: String,
    pub session_id: String,
    pub only_uuids: Option<Vec<String>>,
}

#[derive(Serialize)]
pub struct MessageHitDto {
    pub session_id: String,
    pub uuid: Option<String>,
    pub role: String,
    pub ts: Option<i64>,
    pub snippet: String,
    pub match_count: usize,
    pub tool: Option<store::ToolPreview>,
}

#[derive(Serialize)]
pub struct SearchResultDto {
    pub hits: Vec<MessageHitDto>,
    pub truncated: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFiltersDto {
    pub text: String,
    pub role: Option<String>,
    pub after: Option<i64>,
    pub before: Option<i64>,
    pub tool: Option<String>,
    pub has_link: bool,
    #[serde(default)]
    pub skip: usize,
}

/// The global-find engine: candidate files come prefiltered from the frontend
/// (project/tag/session/mtime narrowing happens there, where the metadata is).
#[tauri::command]
pub async fn search_messages(
    files: Vec<SearchFileDto>,
    filters: SearchFiltersDto,
) -> Result<SearchResultDto, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<SearchResultDto, String> {
        let files: Vec<store::SearchFile> = files
            .into_iter()
            .filter_map(|f| {
                Some(store::SearchFile {
                    path: PathBuf::from(f.file_path),
                    session_id: uuid::Uuid::parse_str(&f.session_id).ok()?,
                    only_uuids: f.only_uuids.map(|us| {
                        us.iter().filter_map(|u| uuid::Uuid::parse_str(u).ok()).collect()
                    }),
                })
            })
            .collect();
        let filters = store::MessageFilters {
            text: filters.text,
            role: filters.role,
            after: filters.after,
            before: filters.before,
            tool: filters.tool,
            has_link: filters.has_link,
            limit: 200,
            skip: filters.skip,
        };
        let (hits, truncated) = store::search_messages(&files, &filters);
        Ok(SearchResultDto {
            hits: hits
                .into_iter()
                .map(|h| MessageHitDto {
                    session_id: h.session_id.to_string(),
                    uuid: h.uuid.map(|u| u.to_string()),
                    role: h.role,
                    ts: h.ts,
                    snippet: h.snippet,
                    match_count: h.match_count,
                    tool: h.tool,
                })
                .collect(),
            truncated,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
/// `branch_uuid` opens the session showing the branch that message is on,
/// rather than the one the file ends with — global find can land on a prompt
/// the session rewound past, which is otherwise in the file but on no screen.
pub async fn open_session(
    file_path: String,
    project_label: String,
    branch_uuid: Option<String>,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<RenderedSession, String> {
    // Numbered before parsing, so an open that starts later supersedes this one however long the parse takes.
    let label = window.label().to_string();
    let seq = app
        .state::<Mutex<WatcherState>>()
        .lock()
        .map_err(|e| e.to_string())?
        .begin(&label);
    // Parsing+rendering the file can be large (tens of MB) — do it off the main
    // thread so opening a big session doesn't freeze the window. The watcher
    // setup below stays on the command thread (it touches Tauri state).
    let fp_parse = file_path.clone();
    let branch = branch_uuid.clone();
    let (rendered, from) =
        tauri::async_runtime::spawn_blocking(move || -> Result<(RenderedSession, Option<TailFrom>), String> {
            if is_agy(&fp_parse) {
                let rendered = store::agy::transcript::open(std::path::Path::new(&fp_parse), project_label);
                return rendered.map(|r| (r, None)).map_err(|e| e.to_string());
            }
            let mut session = store::open_session(fp_parse.into(), project_label)
                .map_err(|e| e.to_string())?;
            // An unparseable or absent uuid falls back to the live branch:
            // showing the session is better than refusing to open it.
            if let Some(b) = branch.and_then(|b| uuid::Uuid::parse_str(&b).ok()) {
                if let Some(leaf) = tree::branch_leaf(&session.events, b) {
                    session.leaf = Some(leaf);
                }
            }
            let rendered = render_session(&session);
            let from = TailFrom {
                offset: session.bytes_read,
                has_custom: summary::latest_custom_title(&session.events).is_some(),
                tree_messages: tree_messages(&session, &rendered),
            };
            Ok((rendered, Some(from)))
        })
        .await
        .map_err(|e| e.to_string())??;

    // Start file watcher for live tail, scoped to THIS window.
    let state = app.state::<Mutex<WatcherState>>();
    let mut guard = state.lock().map_err(|e| e.to_string())?;

    // A newer open (or a stop) started while this one parsed: it owns the window's watcher and open session.
    if !guard.is_latest(&label, seq) {
        return Ok(rendered);
    }
    crate::session_link::record_open(&app, &label, &rendered.id);

    // Drop any previous watcher for this window only.
    guard.watchers.remove(&label);

    // A branch view is a frozen historical path. New turns are appended to the
    // LIVE branch, so tailing them into this one would splice two histories
    // that diverged — the view stays still until you return to the current one.
    if branch_uuid.is_some() {
        return Ok(rendered);
    }
    // An Agy session is shown as it was when opened: nothing tails its files.
    let Some(from) = from else { return Ok(rendered) };

    let (tx, rx) = channel::<()>();
    let fp = file_path.clone();

    match watcher::watch_file(std::path::Path::new(&file_path), tx) {
        Ok(w) => {
            guard.watchers.insert(label.clone(), w);

            // Spawn a thread that reads from rx, debounces, tails the file,
            // renders new events, and emits them to the originating window.
            let app_clone = app.clone();
            let seen = LiveStats { stats: rendered.stats.clone(), event_count: rendered.event_count };
            std::thread::spawn(move || {
                tail_loop(rx, &fp, from, seen, app_clone, label);
            });
        }
        Err(_) => {
            // Watcher failure is non-fatal; live tail just won't work.
        }
    }

    Ok(rendered)
}

#[tauri::command]
pub fn stop_watching(window: tauri::WebviewWindow, app: AppHandle) -> Result<(), String> {
    let state = app.state::<Mutex<WatcherState>>();
    let mut guard = state.lock().map_err(|e| e.to_string())?;
    guard.begin(window.label());
    guard.watchers.remove(window.label());
    crate::session_link::clear_open(&app, window.label());
    Ok(())
}

/// The open session's header figures, as the live tail keeps them current (`session-stats`).
#[derive(Serialize)]
struct LiveStats {
    stats: SessionStats,
    event_count: usize,
}

/// What the opening render already covered, for the live tail to carry on from.
struct TailFrom {
    offset: u64,
    has_custom: bool,
    tree_messages: Option<usize>,
}

fn tail_loop(
    rx: std::sync::mpsc::Receiver<()>,
    file_path: &str,
    from: TailFrom,
    mut live: LiveStats,
    app: AppHandle,
    label: String,
) {
    let debounce = std::time::Duration::from_millis(80);
    let TailFrom { mut offset, mut has_custom, mut tree_messages } = from;
    let path = std::path::PathBuf::from(file_path);

    loop {
        // Block until a file-change notification arrives. If the channel
        // disconnects (watcher dropped), we exit the thread.
        if rx.recv().is_err() {
            break;
        }
        // Debounce: drain any queued notifications.
        std::thread::sleep(debounce);
        while rx.try_recv().is_ok() {}

        // Parse new content.
        let Ok(outcome) = parse_tail(&path, offset) else {
            continue;
        };
        if outcome.events.is_empty() {
            offset = outcome.bytes_read;
            continue;
        }

        // The header's tokens, duration and event count grow with the file, as the sidebar's do.
        extend_stats(&mut live.stats, &outcome.events);
        live.event_count += outcome.events.len();
        let _ = app.emit_to(label.as_str(), "session-stats", &live);

        // The open transcript's title follows new prompts and renames, as the sidebar's does.
        if let Some(title) = summary::title_after_append(has_custom, &outcome.events) {
            has_custom |= summary::latest_custom_title(&outcome.events).is_some();
            let _ = app.emit_to(label.as_str(), "session-title", &title);
        }

        let new_turns = render_appended(&outcome.events, &mut tree_messages);

        // Back-fill results for tool calls rendered in an EARLIER batch: a slow
        // tool's result arrives minutes after its call, in its own tail read, so
        // the mini-render above can't pair it (its tool_use isn't in this batch)
        // — the transcript's already-appended call would stay "(no result)"
        // forever. Same-batch pairs are already embedded in the turns; the
        // frontend only patches calls still missing a result. Emitted even when
        // no turns rendered — a pure tool-result message is suppressed
        // machinery, producing exactly the turnless batch that needs this.
        let updates = tool_result_updates(&outcome.events);
        if !updates.is_empty() {
            let _ = app.emit_to(label.as_str(), "session-tool-results", &updates);
        }

        if !new_turns.is_empty() {
            let _ = app.emit_to(label.as_str(), "session-updated", &new_turns);
        }
        offset = outcome.bytes_read;
    }
}

/// Move a session file to the app trash (recoverable). Returns Ok(()) on success.
#[tauri::command]
pub async fn delete_session(file_path: String) -> Result<(), String> {
    if is_agy(&file_path) {
        return Err(agy_unsupported("Deleting"));
    }
    crate::agent_bridge::refuse_in_agent("delete a session")?;
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let root = paths::default_claude_root().ok_or("could not locate ~/.claude")?;
        store::trash_session(&root, std::path::Path::new(&file_path)).map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Fork: copy the source file's lines up to `fork_uuid` in FILE order as a new
/// session, changing only what session identity requires (see
/// [`session::clone`](claude_code_manager_core::session::clone)). Nothing is
/// flattened, trimmed, or re-uuid'd, so abandoned branches, pre-compaction
/// segments, attachments and system lines all come along and the copy carries
/// exactly the history the source had at that point.
///
/// Resolving by uuid against the current file (not a positional index) is
/// required: the live-tail renders streamed turns with batch-local indices, so
/// an index can truncate the fork; the uuid is stable and found at its true
/// position here.
#[tauri::command]
pub async fn fork_session(
    file_path: String,
    fork_uuid: String,
    custom_title: Option<String>,
) -> Result<CommitResult, String> {
    if is_agy(&file_path) {
        return Err(agy_unsupported("Forking"));
    }
    crate::agent_bridge::refuse_in_agent("fork a session")?;
    // read_raw + write on a potentially-large file — off the main thread.
    tauri::async_runtime::spawn_blocking(move || -> Result<CommitResult, String> {
        let root = paths::default_claude_root().ok_or("could not locate ~/.claude")?;
        let path = PathBuf::from(&file_path);
        let lines = read_raw(&path).map_err(|e| e.to_string())?;
        let cut = uuid::Uuid::parse_str(&fork_uuid)
            .map_err(|e| format!("invalid fork uuid: {e}"))?;
        // Launch cwd (first cwd in file order) so the copy lands in the same
        // project dir as the source and stays resumable.
        let cwd = first_cwd(&lines).unwrap_or_else(|| ".".to_string());
        let opts = CloneOpts { target_cwd: cwd, custom_title };
        clone_prefix(&root, &lines, cut, &opts).map_err(|e| e.to_string())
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

#[derive(Serialize)]
pub struct TerminalOpenResult {
    /// "started" | "reused" | "busy".
    pub status: String,
    /// Owner window label when `busy`, so the frontend can offer "switch to it".
    pub owner: Option<String>,
}

/// Open the terminal for a session in this window. One `claude` PTY per session
/// app-wide: reuse if this window already owns it, refuse ("busy") if another
/// window does, else spawn. Blocking a cross-window open prevents two
/// `claude --resume` processes from corrupting the same `.jsonl`.
#[tauri::command]
pub fn terminal_open(
    session_id: String,
    file_path: String,
    rows: u16,
    cols: u16,
    new_cwd: Option<String>,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<TerminalOpenResult, String> {
    if is_agy(&file_path) {
        return Err(agy_unsupported("Opening a terminal for"));
    }
    let label = window.label().to_string();
    // Resolve cwd/fresh BEFORE locking (file read, no pool access).
    // `new_cwd` Some → a session created here, spawned in that dir. None → resume
    // an existing session, cwd from its first cwd event.
    let file_exists =
        new_cwd.is_some() && session_file_exists(std::path::Path::new(&file_path), &session_id);
    let (cwd, fresh) = match launch_plan(new_cwd, file_exists) {
        (Some(c), fresh) => (c, fresh),
        (None, _) => {
            let lines = read_raw(std::path::Path::new(&file_path)).map_err(|e| e.to_string())?;
            let cwd = first_cwd(&lines)
                .ok_or("could not determine the session's working directory")?;
            (cwd, false)
        }
    };

    let state = app.state::<Mutex<TerminalState>>();
    let mut guard = state.lock().map_err(|e| e.to_string())?;
    match terminal::open_decision(guard.owner(&session_id), &label) {
        terminal::OpenDecision::Reuse => {
            Ok(TerminalOpenResult { status: "reused".into(), owner: None })
        }
        terminal::OpenDecision::Busy => {
            let owner = guard.owner(&session_id).map(str::to_string);
            Ok(TerminalOpenResult { status: "busy".into(), owner })
        }
        terminal::OpenDecision::Spawn => {
            // Spawn under the lock so two windows racing the same fresh session
            // can't both spawn (the owner is recorded before the lock releases).
            let handle = terminal::spawn_terminal(
                app.clone(),
                label.clone(),
                session_id.clone(),
                cwd,
                rows,
                cols,
                fresh,
            )
            .map_err(|e| format!("failed to start terminal: {e}"))?;
            guard.insert(&session_id, handle);
            Ok(TerminalOpenResult { status: "started".into(), owner: None })
        }
    }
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

/// Cheap existence check — used to poll for a new session's file appearing
/// (claude writes it on the first turn).
#[tauri::command]
pub fn path_exists(path: String) -> bool {
    std::path::Path::new(&path).is_file()
}

/// A local image the transcript names, as base64 for an inline preview.
#[tauri::command]
pub async fn read_image_file(path: String) -> Result<RenderedImage, String> {
    tauri::async_runtime::spawn_blocking(move || claude_code_manager_core::image_file::read_image_file(&path))
        .await
        .map_err(|e| e.to_string())?
}

/// Load the user config (creating it with defaults on first run).
#[tauri::command]
pub fn get_config() -> crate::config::Config {
    crate::config::load()
}

/// Persist the user config and broadcast it to every window so they re-apply
/// the new theme/typography/behavior live.
#[tauri::command]
pub fn set_config(config: crate::config::Config, app: AppHandle) -> Result<(), String> {
    crate::config::save(&config).map_err(|e| e.to_string())?;
    let _ = app.emit("config-changed", &config);
    Ok(())
}

/// Load the session-organization metadata (creating the file on first run).
#[tauri::command]
pub fn get_session_meta() -> crate::session_meta::SessionMeta {
    crate::session_meta::load()
}

/// Persist session-organization metadata and broadcast it to every window.
#[tauri::command]
pub fn set_session_meta(
    meta: crate::session_meta::SessionMeta,
    app: AppHandle,
) -> Result<(), String> {
    crate::session_meta::save(&meta).map_err(|e| e.to_string())?;
    let _ = app.emit("session-meta-changed", &meta);
    Ok(())
}

/// The frontend's per-session last-viewed map (localStorage `cm:lastViewed`), merged per
/// session by maximum across windows. Every verdict is recomputed and broadcast at once.
#[tauri::command]
pub fn set_last_viewed(
    app: AppHandle,
    map: std::collections::BTreeMap<String, i64>,
    shared: tauri::State<'_, crate::shared::Shared>,
) {
    shared.merge_last_viewed(map);
    // Otherwise a session just read shows unread again until the next poll.
    if let Some(rows) = shared.rederive(terminal::now_secs()) {
        let _ = app.emit("activity-updated", &rows);
    }
}

/// One session's live status: the status machine's state and its verdict.
#[derive(Serialize, Clone, Debug)]
pub struct SessionActivity {
    pub id: String,
    /// The newest turn's time, epoch seconds; the spawn for a hosted session with none yet.
    pub last_event_at: i64,
    /// ccm is running this session's `claude` process (a live PTY in a terminal tab).
    pub hosted: bool,
    /// Label of the window whose terminal runs this session (`None` unless `hosted`).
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
    pub file_path: String,
}

/// Allocate a new session id + its file path under a chosen working directory.
/// Does NOT spawn — the terminal owns the spawn (`terminal_open` with `new_cwd`),
/// so no output is lost to a reconnect. `claude --session-id` creates the file.
#[tauri::command]
pub fn new_session(cwd: String) -> Result<NewSessionResult, String> {
    if !std::path::Path::new(&cwd).is_dir() {
        return Err(format!("not a directory: {cwd}"));
    }
    let root = paths::default_claude_root().ok_or("could not locate ~/.claude")?;
    let id = uuid::Uuid::new_v4();
    let file_path = paths::session_file_path(&root, &cwd, id).to_string_lossy().to_string();
    Ok(NewSessionResult { session_id: id.to_string(), file_path })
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

#[tauri::command]
pub fn terminal_input(session_id: String, data: String, app: AppHandle) -> Result<(), String> {
    app.state::<Mutex<TerminalState>>()
        .lock()
        .map_err(|e| e.to_string())?
        .write(&session_id, data.as_bytes())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn terminal_resize(
    session_id: String,
    rows: u16,
    cols: u16,
    app: AppHandle,
) -> Result<(), String> {
    app.state::<Mutex<TerminalState>>()
        .lock()
        .map_err(|e| e.to_string())?
        .resize(&session_id, rows, cols);
    Ok(())
}

#[tauri::command]
pub fn terminal_close(session_id: String, app: AppHandle) -> Result<(), String> {
    app.state::<Mutex<TerminalState>>()
        .lock()
        .map_err(|e| e.to_string())?
        .close(&session_id);
    Ok(())
}

/// Focus a window by label — used by the "switch to it" button when a session
/// is already open in another window. On macOS this jumps to that window's Space.
#[tauri::command]
pub fn focus_window(label: String, app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(&label) {
        w.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{launch_plan, session_file_exists, WatcherState};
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

    #[test]
    fn a_later_open_supersedes_an_earlier_one() {
        let mut s = WatcherState::default();
        let first = s.begin("main");
        let second = s.begin("main");
        assert!(!s.is_latest("main", first), "the slower, older open installs nothing");
        assert!(s.is_latest("main", second));
    }

    #[test]
    fn a_stop_supersedes_an_open_in_flight() {
        let mut s = WatcherState::default();
        let open = s.begin("main");
        s.begin("main"); // stop_watching
        assert!(!s.is_latest("main", open));
    }

    #[test]
    fn windows_sequence_their_opens_independently() {
        let mut s = WatcherState::default();
        let a = s.begin("a");
        let b = s.begin("b");
        assert!(s.is_latest("a", a));
        assert!(s.is_latest("b", b));
    }

    #[test]
    fn an_open_finishing_after_its_window_closed_is_stale() {
        let mut s = WatcherState::default();
        let open = s.begin("main");
        s.forget_window("main");
        assert!(!s.is_latest("main", open));
    }
}
