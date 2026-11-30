//! Opening a session in a window and following it live: one watcher per window, numbered opens so a superseded
//! one never installs its tail.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use claude_code_manager_core::session::parse::parse_tail;
use claude_code_manager_core::session::render::{
    extend_stats, render_appended, render_session, tool_result_updates, tail_seam, TailSeam, Heading, RenderedSession,
    RenderedTurn, SessionStats, ToolResultUpdate,
};
use claude_code_manager_core::session::summary;
use claude_code_manager_core::session::tree;
use claude_code_manager_core::store;
use claude_code_manager_core::store::watcher;
use claude_code_manager_core::store::Provider;
use serde::Serialize;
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

/// Whether a command was handed an Agy session's file: its Claude Code path must not touch one.
fn is_agy(file_path: &str) -> bool {
    Provider::try_from_path(std::path::Path::new(file_path)) == Some(Provider::Agy)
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

#[cfg(test)]
mod tests {
    use super::{open_claude, tail_channel, tail_loop, while_current, LiveStats, TailEvent, TailFrom, TailUpdate, WatcherState};
    use claude_code_manager_core::session::render::{compute_stats, RenderedTurn, TailSeam};
    use std::sync::{mpsc::channel, Mutex};

    const ID: &str = "11111111-2222-4333-8444-555555555555";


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
