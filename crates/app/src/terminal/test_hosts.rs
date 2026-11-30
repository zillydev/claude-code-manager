//! Hosts the pool and teardown tests run: real processes under `sh`, pooled as the app would pool them.

use std::sync::atomic::{AtomicBool, AtomicI64};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

use super::launch::Launch;
use super::pool::{is_pending, Host};
use super::pty::PtyHandle;
use crate::chat::host::ChatHandle;
use claude_code_manager_core::store::Provider;

/// A pooled PTY running `script` under `sh`, as `spawn_terminal` would host it.
pub(super) fn hosted_sh(key: &str, session_id: &str, provider: Provider, script: &str) -> PtyHandle {
    let pair = native_pty_system().openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
    let mut cmd = CommandBuilder::new("sh");
    cmd.args(["-c", script]);
    let child = pair.slave.spawn_command(cmd).unwrap();
    drop(pair.slave);
    let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
    PtyHandle {
        pty_key: key.into(),
        session_id: session_id.into(),
        shared_session_id: Arc::new(Mutex::new(session_id.into())),
        pending_id: is_pending(session_id).then(|| session_id.to_string()),
        provider,
        log_file: None,
        bind_stop: Arc::new(AtomicBool::new(false)),
        master: pair.master,
        writer,
        child,
        owner: "main".into(),
        last_busy: Arc::new(AtomicI64::new(0)),
        last_input: Arc::new(AtomicI64::new(0)),
        last_interrupt: Arc::new(AtomicI64::new(0)),
        first_enter: Arc::new(AtomicI64::new(0)),
        program: Arc::new(Mutex::new(None)),
        cwd: "/work".into(),
        started_at: 0,
    }
}

pub(super) const IDLE: &str = "sleep 300";

/// A chat host running `script`, as `ChatHandle::spawn` would pool it, owned by `owner`.
#[cfg(unix)]
pub(super) fn chat_sh(session_id: &str, owner: &str, script: &str) -> ChatHandle {
    use crate::chat::host::{Flags, Process};
    let launch = Launch { argv: vec!["sh".into(), "-c".into(), script.into()], path: None, env: Vec::new(), env_remove: Vec::new(), log_file: None };
    let flags = Flags::default();
    let reporting = flags.clone();
    let process = Process::spawn(&launch, "/", |_| Vec::new(), || {}, move |_, _| {
        crate::chat::host::report_exit(&reporting, || {});
    })
    .unwrap();
    let key = format!("chat-{session_id}");
    ChatHandle::new(process, Default::default(), key, session_id.into(), owner.into(), "/w".into(), flags)
}

/// A chat host on `sleep 300` whose exit report waits `report_after`, or never comes.
#[cfg(unix)]
pub(super) fn slow_chat(report_after: Option<Duration>) -> (Host, crate::chat::host::Flags) {
    use crate::chat::host::{report_exit, Flags, Process};
    let launch = Launch { argv: vec!["sh".into(), "-c".into(), IDLE.into()], path: None, env: Vec::new(), env_remove: Vec::new(), log_file: None };
    let flags = Flags::default();
    let reporting = flags.clone();
    let process = Process::spawn(&launch, "/", |_| Vec::new(), || {}, move |_, _| {
        if let Some(after) = report_after {
            std::thread::sleep(after);
            report_exit(&reporting, || {});
        }
    })
    .unwrap();
    let chat = ChatHandle::new(process, Default::default(), "k".into(), "s".into(), "main".into(), "/".into(), flags.clone());
    (Host::Chat(chat), flags)
}
