//! Chat through `RealBackend` on the fake CLIs: a turn end to end on each provider and on a listed session it resumes, a
//! new or resumed untitled Claude session listed by the title Claude wrote for it, a delete refused while a turn runs,
//! and the quit ending every CLI's group while handing back the prompt it never read.

use ccm_core::Backend;
use ccm_core::persist::ReturnedStore;
use ccm_core::process::wait_group_gone;
use ccm_core::real::BUSY;
use ccm_domain::backend::chat::{ChatEvent, PromptStage};
use ccm_domain::{CloseDecision, Command, Event, Provider, SessionState};

use super::Rig;
use crate::store::{RICH, RICH_ID, write_session};
use crate::{MAIN, NEVER, ended, sid};

#[test]
fn a_claude_prompt_is_answered_and_its_turn_ends() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hello there");
    rig.chat_until(&s, "the turn's end", ended);
    assert!(rig.streamed(&s).contains("Echo: hello there"));
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER), "no member of the CLI's group outlives the quit");
}

#[test]
fn a_new_claude_session_goes_by_the_title_claude_writes_for_it() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "Fix the flaky login test in auth_test.rs");
    rig.chat_until(&s, "the turn's end", ended);
    // No LoadSessions: the poller sees the appended ai-title line move the file's signature, as the app relies on.
    rig.sessions_until("the row by Claude's title", |rows| rows.iter().any(|r| r.id == s && r.title == "Titled Fix the flaky login"));
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn an_agy_prompt_is_answered_under_the_id_agy_minted() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Agy);
    rig.prompt(&s, "hello agy");
    let Event::SessionRekeyed { to, .. } = rig.until("the rekey", |e| matches!(e, Event::SessionRekeyed { from, .. } if *from == s)) else {
        panic!()
    };
    rig.chat_until(&to, "the turn's end", ended);
    assert!(rig.streamed(&to).contains("Echo: hello agy"));
    let pgid = rig.backend.pgid(&to).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn a_running_session_is_refused_a_delete_and_holds_its_window_open() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hold");
    rig.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    rig.send(Command::Delete { sessions: vec![s.clone()] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the refusal", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert!(sessions.is_empty());
    assert_eq!(refused, [(s.clone(), BUSY.to_owned())]);
    let held = |d: CloseDecision| matches!(d, CloseDecision::Block(r) if r.running == [s.clone()]);
    assert!(held(rig.backend.guard(Some(MAIN))) && held(rig.backend.guard(None)), "its window and the app stay open");
    assert_eq!(rig.backend.guard(Some("other#2")), CloseDecision::Allow);
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("the CLI still runs"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn an_idle_host_is_closed_before_its_session_is_deleted() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hello");
    rig.chat_until(&s, "the turn's end", ended);
    rig.host_state(&s, SessionState::Idle);
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.send(Command::Delete { sessions: vec![s.clone()] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!((sessions, refused), (vec![s.clone()], Vec::new()));
    let at = |hit: &dyn Fn(&Event) -> bool| rig.seen.iter().position(hit);
    let exit = at(&|e| matches!(e, Event::Chat(env) if env.session == s && matches!(&env.event, ChatEvent::Exit { exit } if exit.closed)));
    let deleted = at(&|e| matches!(e, Event::Deleted { .. }));
    assert!(exit.is_some_and(|exit| Some(exit) < deleted), "the host ended before its file went: exit {exit:?}, deleted {deleted:?}");
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn the_quit_ends_every_cli_and_hands_back_what_none_read() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let (claude, agy) = (rig.new_session(Provider::Claude), rig.new_session(Provider::Agy));
    rig.prompt(&agy, "hello");
    let Event::SessionRekeyed { to: agy, .. } = rig.until("agy's id", |e| matches!(e, Event::SessionRekeyed { .. })) else { panic!() };
    rig.chat_until(&agy, "agy's turn", ended);
    rig.prompt(&claude, "hold");
    rig.chat_until(&claude, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = rig.prompt(&claude, "never read");
    rig.chat_until(&claude, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    let groups = [&claude, &agy].map(|s| rig.backend.pgid(s).unwrap_or_else(|| panic!("{s} runs")));

    rig.backend.shutdown();
    for pgid in groups {
        assert!(wait_group_gone(pgid, NEVER), "group {pgid} outlived the quit");
    }
    assert!(!rig.chats(&claude).iter().any(|e| matches!(e, ChatEvent::Returned { .. })), "a quitting window takes nothing");
    let kept = ReturnedStore::new(rig.dirs().config.join("returned.json")).take(&claude).unwrap_or_else(|e| panic!("returned: {e}"));
    assert_eq!(kept, ["never read"], "kept on disk before shutdown returns, for the next launch");
    rig.backend.shutdown();
    rig.send(Command::LoadSessions);
    // A driver's own exit report may still land; nothing answers a command any more.
    let after = rig.backend.drain();
    assert!(!after.iter().any(|e| matches!(e, Event::Sessions(_) | Event::Warnings(_))), "a second quit and later commands do nothing");
}

#[test]
fn a_closed_windows_unread_prompt_is_kept_on_disk() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hold");
    rig.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = rig.prompt(&s, "kept for later");
    rig.chat_until(&s, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.send(Command::WindowClosed { key: MAIN.into() });
    rig.chat_until(&s, "the closed host's end", |e| matches!(e, ChatEvent::Exit { .. }));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
    let kept = ReturnedStore::new(rig.dirs().config.join("returned.json")).take(&s).unwrap_or_else(|e| panic!("returned: {e}"));
    assert_eq!(kept, ["kept for later"]);
}

#[test]
fn a_listed_untitled_session_resumes_in_its_own_folder_and_is_titled_by_its_first_prompt() {
    let mut rig = Rig::with(|dirs, _| {
        let work = dirs.work.display().to_string();
        drop(write_session(&dirs.claude, "-work-app", RICH_ID, &RICH.replace("/work/app", &work)));
    });
    rig.window(MAIN);
    rig.send(Command::LoadSessions);
    rig.sessions_until("the listed session", |rows| rows.iter().any(|r| r.id.as_str() == RICH_ID));
    let s = sid(RICH_ID);
    rig.prompt(&s, "hello again");
    rig.chat_until(&s, "the resumed turn's end", ended);
    assert!(rig.streamed(&s).contains("Echo: hello again"));
    rig.sessions_until("the row by its first prompt's title", |rows| rows.iter().any(|r| r.id == s && r.title == "Titled Run the tests"));
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

/// The drivers stamp their events with the backend's clock: a retry's deadline is measured from the pinned time the
/// activity row's countdown reads, never from the wall clock.
#[test]
fn a_retrys_deadline_is_on_the_backends_clock() {
    const PINNED: i64 = 4_000_000_000_000;
    let mut rig = Rig::with(|dirs, config| {
        let trace = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/claude-wire/api-retry.jsonl");
        let wrapper = dirs.config.join("claude");
        let script = format!("#!/bin/sh\nexec '{}' '{trace}' \"$@\"\n", env!("CARGO_BIN_EXE_ccm-replay"));
        std::fs::write(&wrapper, script).unwrap_or_else(|e| panic!("{e}"));
        std::fs::set_permissions(&wrapper, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap_or_else(|e| panic!("{e}"));
        config.claude_binary = Some(wrapper);
        config.clock = std::sync::Arc::new(|| PINNED);
    });
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "anything");
    let at = |e: &ChatEvent| if let ChatEvent::Activity { activity } = e { activity.retry_at_ms } else { None };
    let retry = rig.chat_until(&s, "the retry", |e| at(e).is_some());
    let deadline = at(&retry.event).unwrap_or_default();
    assert!((PINNED..=PINNED + 60_000).contains(&deadline), "593 ms after the pinned clock, not the wall's: {deadline}");
}
