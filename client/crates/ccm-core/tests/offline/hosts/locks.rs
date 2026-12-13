//! Two host managers over one lock folder, as the app and the `ccm session` daemon share one: a session live in one is
//! refused in the other as a start that failed naming the holder, its prompt handed back; once that host has exited the other starts it,
//! and a rekeyed session's lock follows it to the CLI's own id.

use ccm_core::session_lock::LockDir;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, ChatInfo};

use super::script::{Factory, exit, next};
use super::{Harness, row};
use crate::MAIN;

fn locked(dir: &std::path::Path, owner: &str) -> (Harness, std::sync::mpsc::Receiver<super::script::Scripted>) {
    let (factory, started) = Factory::new();
    let locks = LockDir { dir: dir.to_path_buf(), owner: owner.into() };
    let mut h = Harness::with(factory, move |launch, _| launch.locks = Some(locks));
    h.window(MAIN);
    (h, started)
}

#[test]
fn a_session_live_in_one_manager_is_refused_in_the_other_until_its_host_exits() {
    let shared = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut app, app_started) = locked(shared.path(), "Claude Code Manager");
    let (mut daemon, daemon_started) = locked(shared.path(), "the ccm session daemon");
    let s = app.session(Provider::Claude);
    daemon.hosts.learn(&[row(&s, Provider::Claude, &app.work())]);

    app.send(&s, MAIN, "one");
    let host = next(&app_started);
    daemon.send(&s, MAIN, "two");
    assert!(daemon_started.try_recv().is_err(), "no second CLI starts on a live session");
    let failed = daemon.chats(&s).into_iter().find_map(|e| if let ChatEvent::Exit { exit } = e { Some(exit) } else { None });
    let failed = failed.unwrap_or_else(|| panic!("the refused start reads as a start that failed"));
    assert!(failed.spawn_failed && failed.stderr_tail.iter().any(|l| l.contains("already live in Claude Code Manager")), "{failed:?}");
    assert_eq!(daemon.returned_texts(&s), ["two"], "the refused prompt goes back");

    app.chat(&s, MAIN, ChatCommand::Close { force: true });
    host.say(ChatEvent::Exit { exit: exit(true) });
    app.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    daemon.send(&s, MAIN, "three");
    let resumed = next(&daemon_started);
    assert_eq!(resumed.prompts(), [("three".to_string(), false)], "the handoff starts once the app let go");
}

#[test]
fn a_rekeyed_sessions_lock_moves_to_the_clis_own_id() {
    let shared = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let locks = LockDir { dir: shared.path().to_path_buf(), owner: "the ccm session daemon".into() };
    let (mut h, started) = locked(shared.path(), "the ccm session daemon");
    let minted = h.minted(Provider::Codex);
    h.send(&minted, MAIN, "hi");
    let host = next(&started);
    assert!(locks.holder(minted.as_str()).is_some(), "the minted id is held while the CLI starts");
    let native = crate::sid("019b0000-0000-7000-8000-000000000001");
    host.say(ChatEvent::Info { info: ChatInfo { provider: Provider::Codex, session: Some(native.clone()), ..ChatInfo::default() } });
    h.until("the rekey", |e| matches!(e, ccm_domain::Event::SessionRekeyed { .. }));
    assert!(locks.holder(minted.as_str()).is_none() && locks.holder(native.as_str()).is_some(), "the lock moved");
}
