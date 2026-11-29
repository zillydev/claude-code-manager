use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use crate::chat::HostKind;
use crate::terminal::{self, TerminalState};

use claude_code_manager_core::session::clone::{clone_prefix, CloneOpts, CommitResult};
use claude_code_manager_core::session::parse::parse_tail;
use claude_code_manager_core::session::raw::{first_cwd, read_raw};
use claude_code_manager_core::session::render::{
    extend_stats, render_appended, render_session, tool_result_updates, tail_seam, TailSeam,
    Heading, RenderedImage, RenderedSession, RenderedTurn, SessionStats, ToolResultUpdate,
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
/// Every live-tail event is stamped with `open_seq`, the window's own number for this open, so a window listening
/// before the opening render arrives can tell this open's updates from those of one it already left.
pub async fn open_session(
    file_path: String,
    project_label: String,
    branch_uuid: Option<String>,
    open_seq: u64,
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
    let (rendered, follow) =
        tauri::async_runtime::spawn_blocking(move || -> Result<(RenderedSession, Follow), String> {
            if is_agy(&fp_parse) {
                let rendered = store::agy::transcript::open(std::path::Path::new(&fp_parse), project_label)
                    .map_err(|e| e.to_string())?;
                let tail = store::agy::tail::Tail::new(std::path::Path::new(&fp_parse), rendered.clone());
                return Ok((rendered, Follow::Agy(Box::new(tail))));
            }
            let (rendered, from) = open_claude(fp_parse.into(), project_label, branch)?;
            Ok((rendered, Follow::Claude(from)))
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

    // Watcher failure is non-fatal; live tail just won't work.
    let (tx, rx) = tail_channel();
    let path = std::path::Path::new(&file_path);
    let app_clone = app.clone();
    match follow {
        Follow::Claude(from) => {
            if let Ok(w) = watcher::watch_file(path, tx) {
                guard.watchers.insert(label.clone(), w);
                let seen = LiveStats { stats: rendered.stats.clone(), event_count: rendered.event_count };
                let fp = file_path.clone();
                std::thread::spawn(move || tail_loop(rx, &fp, from, seen, |u| send_tail(&app_clone, &label, seq, open_seq, u)));
            }
        }
        Follow::Agy(tail) => {
            if let Ok((w, logs)) = watcher::watch_agy_session(path, tx) {
                guard.watchers.insert(label.clone(), w);
                std::thread::spawn(move || agy_tail_loop(rx, *tail, logs, |u| send_tail(&app_clone, &label, seq, open_seq, u)));
            }
        }
    }

    Ok(rendered)
}

/// Renders a Claude session, and where its live tail carries on from: the exact bytes the render covered.
fn open_claude(file_path: PathBuf, project_label: String, branch: Option<String>) -> Result<(RenderedSession, TailFrom), String> {
    let mut session = store::open_session(file_path, project_label).map_err(|e| e.to_string())?;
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
        naming: summary::Naming::of(&session.events),
        seam: tail_seam(&session, &rendered),
    };
    Ok((rendered, from))
}

/// How an opened session is followed once shown.
enum Follow {
    Claude(TailFrom),
    Agy(Box<store::agy::tail::Tail>),
}

/// Debounce: a turn arrives as a burst of writes, and one read after it settles sees them all.
const TAIL_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(80);

/// The wake channel a live tail follows, already holding one wake: a write that landed while the file parsed
/// raised no watch event, so the tail reads it at once instead of waiting for the next write.
fn tail_channel() -> (Sender<()>, Receiver<()>) {
    let (tx, rx) = channel();
    let _ = tx.send(());
    (tx, rx)
}

/// Wait for the next change, swallowing the burst it starts; false once the watcher is gone.
fn next_change(rx: &Receiver<()>) -> bool {
    if rx.recv().is_err() {
        return false;
    }
    std::thread::sleep(TAIL_DEBOUNCE);
    while rx.try_recv().is_ok() {}
    true
}

/// One live-tail update to the open transcript, sent as its bare payload.
#[derive(Serialize)]
#[serde(untagged)]
enum TailUpdate {
    Stats(LiveStats),
    Heading(Heading),
    ToolResults(Vec<ToolResultUpdate>),
    Turns(Vec<RenderedTurn>),
}

impl TailUpdate {
    fn event(&self) -> &'static str {
        match self {
            TailUpdate::Stats(_) => "session-stats",
            TailUpdate::Heading(_) => "session-heading",
            TailUpdate::ToolResults(_) => "session-tool-results",
            TailUpdate::Turns(_) => "session-updated",
        }
    }
}

/// A live-tail event's payload: `update`, stamped with the window's number for the open it follows.
#[derive(Clone, Copy, Serialize)]
struct TailEvent<'a> {
    open_seq: u64,
    update: &'a TailUpdate,
}

/// Sends `update` to window `label` while open `seq` is still its newest. A batch already queued when the window
/// switched sessions would otherwise land in the next session's transcript and header; false tells the tail to stop.
fn send_tail(app: &AppHandle, label: &str, seq: u64, open_seq: u64, update: TailUpdate) -> bool {
    let state = app.state::<Mutex<WatcherState>>();
    while_current(&state, label, seq, || {
        let _ = app.emit_to(label, update.event(), TailEvent { open_seq, update: &update });
    })
}

/// Runs `send` only while open `seq` is `label`'s newest, under the lock that numbers opens and stops, so a switch
/// cannot land between the check and the send.
fn while_current(state: &Mutex<WatcherState>, label: &str, seq: u64, send: impl FnOnce()) -> bool {
    let Ok(guard) = state.lock() else { return false };
    if !guard.is_latest(label, seq) {
        return false;
    }
    send();
    true
}

fn agy_tail_loop(
    rx: Receiver<()>,
    mut tail: store::agy::tail::Tail,
    mut logs: watcher::AgyLogs,
    mut send: impl FnMut(TailUpdate) -> bool,
) {
    while next_change(&rx) {
        // The first step makes `logs/`: from then on its export's own writes wake the tail too.
        logs.watch();
        let Ok(d) = tail.step() else { continue };
        let updates = [
            d.stats.map(|(stats, event_count)| TailUpdate::Stats(LiveStats { stats, event_count })),
            d.heading.map(TailUpdate::Heading),
            (!d.results.is_empty()).then_some(TailUpdate::ToolResults(d.results)),
            (!d.turns.is_empty()).then_some(TailUpdate::Turns(d.turns)),
        ];
        if !updates.into_iter().flatten().all(&mut send) {
            return;
        }
    }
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
#[derive(Clone, Serialize)]
struct LiveStats {
    stats: SessionStats,
    event_count: usize,
}

/// What the opening render already covered, for the live tail to carry on from.
struct TailFrom {
    offset: u64,
    naming: summary::Naming,
    seam: TailSeam,
}

fn tail_loop(
    rx: Receiver<()>,
    file_path: &str,
    from: TailFrom,
    mut live: LiveStats,
    mut send: impl FnMut(TailUpdate) -> bool,
) {
    let TailFrom { mut offset, mut naming, mut seam } = from;
    let path = std::path::PathBuf::from(file_path);

    while next_change(&rx) {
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
        if !send(TailUpdate::Stats(live.clone())) {
            return;
        }

        // The open transcript's heading follows new prompts, titles and renames, as the sidebar's does.
        let before = naming.heading();
        naming.extend(&outcome.events);
        let after = naming.heading();
        if after != before && !send(TailUpdate::Heading(after)) {
            return;
        }

        let new_turns = render_appended(&outcome.events, &mut seam);

        // Back-fill results for tool calls rendered in an EARLIER batch: a slow
        // tool's result arrives minutes after its call, in its own tail read, so
        // the mini-render above can't pair it (its tool_use isn't in this batch)
        // — the transcript's already-appended call would stay "(no result)"
        // forever. Same-batch pairs are already embedded in the turns; the
        // frontend only patches calls still missing a result. Emitted even when
        // no turns rendered — a pure tool-result message is suppressed
        // machinery, producing exactly the turnless batch that needs this.
        let updates = tool_result_updates(&outcome.events);
        if !updates.is_empty() && !send(TailUpdate::ToolResults(updates)) {
            return;
        }
        if !new_turns.is_empty() && !send(TailUpdate::Turns(new_turns)) {
            return;
        }
        offset = outcome.bytes_read;
    }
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
    })
    .await
    .map_err(|e| e.to_string())??;
    let home = match provider {
        Provider::Agy => crate::agy_terminal::spawn_home()?,
        Provider::Claude => None,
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

/// Focus a window by label — used by the "switch to it" button when a session
/// is already open in another window. On macOS this jumps to that window's Space.
#[tauri::command]
pub fn focus_window(label: String, app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(&label) {
        w.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The branch checked out in the repository holding `cwd`, or a 7-char sha for a detached HEAD.
/// Reads `.git/HEAD` rather than spawning git; a worktree's `.git` file points at its own git dir.
fn branch_of(cwd: &std::path::Path) -> Option<String> {
    let dot_git = cwd.ancestors().map(|d| d.join(".git")).find(|p| p.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = std::path::Path::new(text.trim().strip_prefix("gitdir:")?.trim());
        dot_git.parent()?.join(target)
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: refs/heads/") {
        Some(name) => Some(name.to_string()),
        None if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) => Some(head[..7].to_string()),
        None => None,
    }
}

#[tauri::command]
pub fn folder_branch(cwd: String) -> Option<String> {
    branch_of(std::path::Path::new(&cwd))
}

#[cfg(test)]
mod tests {
    use super::{
        branch_of, launch_plan, open_claude, session_file_exists, tail_channel, tail_loop, valid_id, while_current, LiveStats, TailEvent, TailFrom,
        TailUpdate, WatcherState,
    };
    use claude_code_manager_core::session::render::{compute_stats, RenderedTurn, TailSeam};
    use std::path::{Path, PathBuf};
    use std::sync::{mpsc::channel, Mutex};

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

    fn scratch(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("cm-branch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn folder_branch_reads_a_plain_repos_branch_from_a_subfolder() {
        let root = scratch("plain");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        assert_eq!(branch_of(&root), Some("feature/x".into()));
        assert_eq!(branch_of(&root.join("a/b")), Some("feature/x".into()));
    }

    #[test]
    fn folder_branch_follows_a_worktrees_gitdir_file() {
        let root = scratch("worktree");
        let gitdir = root.join("main/.git/worktrees/w");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
        std::fs::create_dir_all(root.join("w")).unwrap();
        std::fs::write(root.join("w/.git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        assert_eq!(branch_of(&root.join("w")), Some("wt".into()));
        // A relative gitdir resolves against the file's directory.
        std::fs::write(root.join("w/.git"), "gitdir: ../main/.git/worktrees/w\n").unwrap();
        assert_eq!(branch_of(&root.join("w")), Some("wt".into()));
    }

    #[test]
    fn folder_branch_gives_a_short_sha_for_a_detached_head() {
        let root = scratch("detached");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert_eq!(branch_of(&root), Some("0123456".into()));
    }

    #[test]
    fn folder_branch_is_none_outside_a_repo() {
        let root = scratch("none");
        assert_eq!(branch_of(&root), None);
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

    /// What window "main" hears from a tail whose session gained a prompt while that change was still queued,
    /// after `switched` stops (as `stop_watching` does when another session is opened) or not.
    fn tail_after_change(name: &str, switched: bool) -> Vec<&'static str> {
        let path = std::env::temp_dir().join(format!("cm-tail-{}-{name}.jsonl", std::process::id()));
        std::fs::write(&path, r#"{"type":"user","uuid":"00000000-0000-0000-0000-000000000001","message":{"role":"user","content":"one"}}"#.to_owned() + "\n").unwrap();
        let state = Mutex::new(WatcherState::default());
        let seq = state.lock().unwrap().begin("main");
        let (tx, rx) = channel();
        tx.send(()).unwrap();
        drop(tx);
        if switched {
            state.lock().unwrap().begin("main");
        }
        let mut heard = Vec::new();
        let from = TailFrom { offset: 0, naming: Default::default(), seam: TailSeam::default() };
        let live = LiveStats { stats: compute_stats(&[]), event_count: 0 };
        tail_loop(rx, path.to_str().unwrap(), from, live, |u| {
            while_current(&state, "main", seq, || {
                heard.push(match u {
                    TailUpdate::Stats(_) => "stats",
                    TailUpdate::Heading(_) => "heading",
                    TailUpdate::ToolResults(_) => "results",
                    TailUpdate::Turns(_) => "turns",
                })
            })
        });
        heard
    }

    #[test]
    fn the_open_session_hears_its_new_lines() {
        assert_eq!(tail_after_change("live", false), ["stats", "heading", "turns"]);
    }

    #[test]
    fn a_batch_queued_before_a_switch_never_reaches_the_next_session() {
        assert!(tail_after_change("switched", true).is_empty(), "the old session's lines were sent to the window showing another");
    }

    fn prompt_line(n: u8, text: &str) -> String {
        let parent = if n == 1 { "null".to_owned() } else { format!("\"00000000-0000-0000-0000-00000000000{}\"", n - 1) };
        format!(
            r#"{{"type":"user","uuid":"00000000-0000-0000-0000-00000000000{n}","parentUuid":{parent},"message":{{"role":"user","content":"{text}"}}}}"#
        ) + "\n"
    }

    #[test]
    fn the_tail_carries_on_exactly_where_the_opening_render_ended() {
        let path = std::env::temp_dir().join(format!("cm-tail-{}-seam/{ID}.jsonl", std::process::id()));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (one, two, three) = (prompt_line(1, "one"), prompt_line(2, "two"), prompt_line(3, "three"));
        // The opening parse meets "two" half-written: it shows "one" and leaves "two" whole for the tail.
        let (cut, rest) = two.split_at(two.len() / 2);
        std::fs::write(&path, one.clone() + cut).unwrap();
        let (rendered, from) = open_claude(path.clone(), String::new(), None).unwrap();
        let shown: Vec<_> = rendered.turns.iter().filter_map(|t| match t { RenderedTurn::User { text, .. } => Some(text.clone()), _ => None }).collect();
        assert_eq!(shown, ["one"]);

        // Written after the parse and before any watcher: only the channel's opening wake makes the tail read it.
        std::fs::write(&path, one + cut + rest + &three).unwrap();
        let (tx, rx) = tail_channel();
        drop(tx);
        let mut heard = Vec::new();
        let live = LiveStats { stats: rendered.stats.clone(), event_count: rendered.event_count };
        tail_loop(rx, path.to_str().unwrap(), from, live, |u| {
            if let TailUpdate::Turns(turns) = u {
                heard.extend(turns.into_iter().filter_map(|t| match t { RenderedTurn::User { text, .. } => Some(text), _ => None }));
            }
            true
        });
        assert_eq!(heard, ["two", "three"], "a prompt the opening render showed was resent, or one it missed was skipped");
    }

    #[test]
    fn a_tail_channel_wakes_once_before_any_file_event() {
        let (_tx, rx) = tail_channel();
        assert!(rx.try_recv().is_ok(), "a write during the parse would wait for the next write");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn every_tail_event_carries_the_open_it_follows() {
        let update = TailUpdate::Turns(Vec::new());
        assert_eq!(update.event(), "session-updated");
        let payload = serde_json::to_value(TailEvent { open_seq: 7, update: &update }).unwrap();
        assert_eq!(payload, serde_json::json!({ "open_seq": 7, "update": [] }));
    }
}
