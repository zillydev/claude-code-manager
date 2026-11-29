//! The Tauri commands the pane calls: `chat_send`, `chat_interrupt`, `chat_answer`, `chat_dismiss`, `chat_snapshot`,
//! `chat_last_exit`, `chat_control`, `chat_info` and `chat_take_returned`.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use super::control::{self, await_outcome, ControlError, ErrorKind, Outcome};
use super::errors::{self, LastExit, NotStarted};
use super::host::{capture_plan, chat_launch, AskDefaults, ChatHandle, ChatSnapshot};
use super::info::{self, ChatInfo};
use super::protocol::InterruptOptions;
use super::HostKind;
use crate::commands::{busy_with, plan_claude, valid_id, Plan};
use crate::terminal::{self, Launch, OpenDecision, PoolReleased, TerminalState};

#[derive(Serialize, Debug)]
pub struct ChatSendResult {
    /// "sent" | "busy" | "closing" | "not_started".
    pub status: &'static str,
    /// The window hosting the session when `busy`.
    pub owner: Option<String>,
    /// The kind of that host when `busy` or `closing`.
    pub host: Option<HostKind>,
    /// Why no host started, when `not_started`: `reason` and `detail`.
    #[serde(flatten)]
    pub not_started: Option<NotStarted>,
}

/// The session's pick, put on the command line of a host the send spawns (`--model`, `--effort`).
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Start {
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Start {
    /// The parts fit for a command line, as a save checks them; the rest dropped.
    pub fn checked(self) -> Start {
        Start {
            model: self.model.filter(|m| super::settings::safe_model(m)),
            effort: self.effort.filter(|e| super::settings::safe_effort(e)),
        }
    }
}

impl ChatSendResult {
    fn of(status: &'static str, owner: Option<String>, host: Option<HostKind>) -> Self {
        ChatSendResult { status, owner, host, not_started: None }
    }

    fn sent() -> Self {
        Self::of("sent", None, None)
    }

    fn not_started(why: NotStarted) -> Self {
        ChatSendResult { not_started: Some(why), ..Self::of("not_started", None, None) }
    }
}

/// Why a send wrote nothing: a reason the page words itself, or an error it shows as given.
#[derive(Debug)]
enum Unsent {
    NotStarted(NotStarted),
    Error(String),
}

impl From<String> for Unsent {
    fn from(e: String) -> Self {
        Unsent::Error(e)
    }
}

impl From<NotStarted> for Unsent {
    fn from(why: NotStarted) -> Self {
        Unsent::NotStarted(why)
    }
}

/// A request written and not yet answered: its id, where the answer comes, how long to wait, and its host's key.
struct Asked {
    id: String,
    rx: Receiver<Outcome>,
    deadline: Duration,
    key: String,
}

fn pool(app: &AppHandle) -> Result<MutexGuard<'_, TerminalState>, String> {
    app.state::<Mutex<TerminalState>>().inner().lock().map_err(|e| e.to_string())
}

/// This window's chat host for the session; `elsewhere` when another host or window has it.
fn locate<'a>(pool: &'a mut TerminalState, session_id: &str, label: &str) -> Result<&'a mut ChatHandle, ControlError> {
    let elsewhere = |m: &str| ControlError::new(ErrorKind::Elsewhere, m);
    match pool.occupant(session_id) {
        None => return Err(ControlError::no_host()),
        Some((_, HostKind::Terminal)) => return Err(elsewhere(control::IN_TERMINAL)),
        Some((owner, HostKind::Chat)) if owner != label => return Err(elsewhere(control::IN_OTHER_WINDOW)),
        Some(_) => {}
    }
    pool.chat_mut(session_id).ok_or_else(ControlError::no_host)
}

fn own_chat<'a>(pool: &'a mut TerminalState, session_id: &str, label: &str) -> Result<&'a mut ChatHandle, String> {
    locate(pool, session_id, label).map_err(|e| e.message)
}

/// Withdraws a request that ran out of time from the host it was written to; false when that host had already
/// settled it, or is gone and will fail it as it exits.
fn withdraw(app: &AppHandle, key: &str, id: &str) -> bool {
    let Ok(pool) = pool(app) else { return true };
    pool.chat_by_key(key).is_none_or(|h| h.withdraw(id))
}

/// Waits for every request at once, each to its own deadline.
async fn settle_all(app: &AppHandle, asked: Vec<Asked>) -> Vec<Outcome> {
    let waits: Vec<_> = asked
        .into_iter()
        .map(|Asked { id, rx, deadline, key }| {
            let app = app.clone();
            await_outcome(rx, deadline, move || withdraw(&app, &key, &id))
        })
        .collect();
    let mut out = Vec::with_capacity(waits.len());
    for w in waits {
        out.push(w.await);
    }
    out
}

/// Sends a prompt, starting a chat host for the session when it has none, on `start`'s flags. A session whose
/// previous host is still exiting (just after "Chat here instead") is waited for, up to [`terminal::CLOSE_GRACE`].
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn chat_send(
    session_id: String,
    file_path: String,
    new_cwd: Option<String>,
    uuid: String,
    text: String,
    start: Option<Start>,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<ChatSendResult, String> {
    valid_id("session id", &session_id)?;
    valid_id("prompt uuid", &uuid)?;
    let start = start.unwrap_or_default().checked();
    let label = window.label().to_string();
    let sent = tauri::async_runtime::spawn_blocking(move || send(&app, &label, &session_id, &file_path, new_cwd, &uuid, &text, &start))
        .await
        .map_err(|e| e.to_string())?;
    match sent {
        Ok(r) => Ok(r),
        Err(Unsent::NotStarted(why)) => Ok(ChatSendResult::not_started(why)),
        Err(Unsent::Error(e)) => Err(e),
    }
}

type Prepared = (String, Launch, Option<super::host::Plan>, AskDefaults);

/// Where and what a new chat host for the session runs, and its capture: reads the session file, resolves claude and
/// prunes the captures folder, so it is done outside the pool lock.
fn prepare(session_id: &str, file_path: &str, new_cwd: Option<String>, start: &Start) -> Result<Prepared, Unsent> {
    let Plan { cwd, fresh } = plan_claude(session_id, file_path, new_cwd)?;
    errors::check_cwd(&cwd)?;
    let launch = chat_launch(session_id, fresh, start)?;
    let cfg = crate::config::load();
    let capture = capture_plan(&cfg, &crate::config::config_dir(), session_id, &launch, &crate::config::CAPTURE_CHATS);
    let summaries = info::claude_root().is_some_and(|root| info::thinking_summaries(&root, &cwd));
    let ask = AskDefaults { flagged: *start != Start::default(), summaries };
    Ok((cwd, launch, capture, ask))
}

/// The pool, once the session's previous host has finished exiting or `deadline` has passed.
pub(crate) fn admit<'a>(
    pool: &'a Mutex<TerminalState>,
    released: &PoolReleased,
    session_id: &str,
    deadline: Instant,
) -> Result<MutexGuard<'a, TerminalState>, String> {
    let guard = pool.lock().map_err(|e| e.to_string())?;
    Ok(released.wait(guard, session_id, deadline))
}

#[allow(clippy::too_many_arguments)]
fn send(
    app: &AppHandle,
    label: &str,
    session_id: &str,
    file_path: &str,
    new_cwd: Option<String>,
    uuid: &str,
    text: &str,
    start: &Start,
) -> Result<ChatSendResult, Unsent> {
    let decide = |pool: &TerminalState| terminal::open_decision(pool.occupant(session_id), label, HostKind::Chat);
    let first = decide(&*pool(app)?);
    let prepared = match first {
        OpenDecision::Spawn => Some(prepare(session_id, file_path, new_cwd.clone(), start)?),
        _ => None,
    };

    let state = app.state::<Mutex<TerminalState>>();
    let released = app.state::<PoolReleased>();
    let mut guard = admit(state.inner(), released.inner(), session_id, Instant::now() + terminal::CLOSE_GRACE)?;
    if let Some(kind) = guard.closing(session_id) {
        return Ok(ChatSendResult::of("closing", None, Some(kind)));
    }
    match decide(&guard) {
        OpenDecision::Busy => {
            let (owner, host) = busy_with(&guard, session_id);
            Ok(ChatSendResult::of("busy", owner, host))
        }
        OpenDecision::Reuse => {
            own_chat(&mut guard, session_id, label)?.send(uuid, text)?;
            Ok(ChatSendResult::sent())
        }
        OpenDecision::Spawn => {
            // Only when a host ended between the two looks; otherwise prepared off the lock above.
            let (cwd, launch, capture, ask) = match prepared {
                Some(p) => p,
                None => prepare(session_id, file_path, new_cwd, start)?,
            };
            // Spawned under the lock so two windows racing the same session can't both start one.
            let handle = ChatHandle::spawn(app.clone(), label.to_string(), session_id.to_string(), cwd, &launch, capture, ask)
                .map_err(NotStarted::Spawn)?;
            if let Err(e) = handle.send(uuid, text) {
                handle.kill();
                return Err(e.into());
            }
            guard.insert(terminal::Host::Chat(handle));
            drop(guard);
            terminal::wake_poller(app);
            Ok(ChatSendResult::sent())
        }
    }
}

#[tauri::command]
pub fn chat_interrupt(
    session_id: String,
    options: Option<InterruptOptions>,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    own_chat(&mut *pool(&app)?, &session_id, window.label())?.interrupt_with(&options.unwrap_or_default())
}

/// The prompts of `session_id` Claude never read, kept when their host was torn down with no window, once.
#[tauri::command]
pub fn chat_take_returned(session_id: String) -> Result<Vec<String>, String> {
    valid_id("session id", &session_id)?;
    Ok(super::returned::take(&session_id))
}

/// Answers a question with `answers` (question text to chosen label), or allows a permission.
#[tauri::command]
pub fn chat_answer(
    session_id: String,
    request_id: String,
    answers: BTreeMap<String, String>,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    own_chat(&mut *pool(&app)?, &session_id, window.label())?.answer(&request_id, &answers)
}

/// Declines a question, or denies a permission with what the user said to do instead.
#[tauri::command]
pub fn chat_dismiss(
    session_id: String,
    request_id: String,
    reason: Option<String>,
    window: tauri::WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    own_chat(&mut *pool(&app)?, &session_id, window.label())?.dismiss(&request_id, reason.as_deref())
}

/// The run state and pending request of this window's chat host for the session, or null.
#[tauri::command]
pub fn chat_snapshot(session_id: String, window: tauri::WebviewWindow, app: AppHandle) -> Result<Option<ChatSnapshot>, String> {
    let guard = pool(&app)?;
    Ok(guard.chat(&session_id).filter(|h| h.owner() == window.label()).and_then(ChatHandle::snapshot))
}

/// How this window's chat host for the session last ended by itself in this app run, or null.
#[tauri::command]
pub fn chat_last_exit(session_id: String, window: tauri::WebviewWindow, app: AppHandle) -> Result<Option<LastExit>, String> {
    Ok(pool(&app)?.last_exit(&session_id, window.label()))
}

/// Sends Claude one allowed control request on this window's chat host for the session, and waits for its answer.
#[tauri::command]
pub async fn chat_control(session_id: String, request: Value, window: tauri::WebviewWindow, app: AppHandle) -> Result<Value, ControlError> {
    let allowed = control::check(&request)?;
    let (tx, rx) = channel();
    let (id, key) = {
        let mut guard = pool(&app).map_err(ControlError::failed)?;
        let host = locate(&mut guard, &session_id, window.label())?;
        (host.ask(&request, move |o| drop(tx.send(o)))?, host.key().to_string())
    };
    let mut outcomes = settle_all(&app, vec![Asked { id, rx, deadline: allowed.deadline, key }]).await;
    outcomes.pop().unwrap_or_else(|| Err(ControlError::failed("no outcome")))
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct InfoReply {
    pub info: ChatInfo,
    /// From this window's running host, not the cache.
    pub live: bool,
    /// When the info last changed (live) or was written (cached), epoch seconds.
    pub at: i64,
    /// The folder a cached report's commands and agents came from, when it is not the session's.
    pub folder_from: Option<String>,
}

/// What Claude reported at `initialize` for the session: from this window's live host, else the last host's
/// report on this Claude root, with `cwd`'s commands and agents. Never starts a host.
#[tauri::command]
pub async fn chat_info(session_id: String, cwd: String, window: tauri::WebviewWindow, app: AppHandle) -> Result<Option<InfoReply>, String> {
    let live = pool(&app)?.chat(&session_id).filter(|h| h.owner() == window.label()).and_then(ChatHandle::info);
    let cached = move || {
        let root = info::claude_root();
        let mut reply = match live {
            Some((info, at)) => InfoReply { info, live: true, at, folder_from: None },
            None => {
                let c = info::cached(root.as_deref()?, &cwd)?;
                InfoReply { info: c.info, live: false, at: c.at, folder_from: c.folder_from }
            }
        };
        let defaults = reply.info.folder.defaults.take();
        let own = reply.folder_from.is_none();
        reply.info.folder.defaults = root.and_then(|r| info::fresh_defaults(defaults, own, &r, &cwd));
        Some(reply)
    };
    tauri::async_runtime::spawn_blocking(cached).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_send_that_started_nothing_says_why_beside_its_status() {
        let folder = serde_json::to_value(ChatSendResult::not_started(NotStarted::FolderGone("/w/gone".into()))).unwrap();
        assert_eq!(folder, json!({ "status": "not_started", "owner": null, "host": null, "reason": "folder_gone", "detail": "/w/gone" }));
        let spawn = serde_json::to_value(ChatSendResult::not_started(NotStarted::Spawn("No such file or directory (os error 2)".into()))).unwrap();
        assert_eq!((&spawn["reason"], &spawn["detail"]), (&json!("spawn"), &json!("No such file or directory (os error 2)")));
        let sent = serde_json::to_value(ChatSendResult::sent()).unwrap();
        assert_eq!(sent, json!({ "status": "sent", "owner": null, "host": null }), "no reason when one started");
    }

    #[test]
    fn a_start_flag_that_is_not_a_plain_id_or_level_is_dropped() {
        let given = |m: &str, e: &str| Start { model: Some(m.into()), effort: Some(e.into()) }.checked();
        assert_eq!(given("claude-sonnet-5-5[1m]", "xhigh"), Start { model: Some("claude-sonnet-5-5[1m]".into()), effort: Some("xhigh".into()) });
        assert_eq!(given("--dangerously-skip-permissions", "ultra"), Start::default());
        assert_eq!(given("opus plan", "high"), Start { model: None, effort: Some("high".into()) });
        let parsed: Start = serde_json::from_value(json!({ "model": "sonnet" })).unwrap();
        assert_eq!(parsed, Start { model: Some("sonnet".into()), effort: None }, "a part left out is none");
    }

    #[test]
    fn a_session_whose_folder_is_gone_is_not_started_before_claude_is_resolved() {
        let dir = std::env::temp_dir().join(format!("cm-prepare-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let gone = dir.join("gone").to_string_lossy().into_owned();
        let file = dir.join("s.jsonl").to_string_lossy().into_owned();
        match prepare("0f2b78d3-6eb9-4e15-8ae5-31aac3e0f4ad", &file, Some(gone.clone()), &Start::default()) {
            Err(Unsent::NotStarted(NotStarted::FolderGone(f))) => assert_eq!(f, gone),
            Err(other) => panic!("{other:?}"),
            Ok(_) => panic!("prepared a host in a folder that is gone"),
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
