//! What the backend sends on its own: the poller's list (a new file, a host's state laid over its row, a session an
//! outside CLI runs), a follower's deltas for its view only, and the status file, written only while Settings ask for it
//! and it changed, and removed at the quit; a session is read there only while a window with focus shows it.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use ccm_core::persist::ConfigStore;
use ccm_core::process::wait_group_gone;
use ccm_core::real::agy_store;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent};
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};
use ccm_domain::{Command, Event, Provider, SessionId, SessionState};
use claude_code_manager_core::store::agy::testkit::{Fixture, SummaryFixture, write_summaries};
use serde_json::Value;

use super::{Rig, claude, turn_lines};
use crate::store::{RICH, RICH_ID, append, line, text_reply, user, write_session};
use crate::{MAIN, NEVER, ended, sid};

/// A second window beside `MAIN`.
const OTHER: &str = "window#2";

const LIVE: &str = "bbbbbbbb-2222-4222-8222-000000000002";

/// One user line and its reply, uuids `n` and `n + 1`, after line `parent`.
fn exchange(n: u8, parent: Option<u8>, text: &str) -> String {
    line(user(text), LIVE, n, parent, u32::from(n))
        + &line(text_reply(&format!("msg_{n}"), &format!("re: {text}")), LIVE, n + 1, Some(n), u32::from(n) + 1)
}

#[test]
fn the_poller_lists_a_new_session_file_unasked() {
    let mut rig = Rig::new();
    rig.sessions_until("the first pass", <[_]>::is_empty);
    write_session(&rig.dirs().claude, "-work-app", RICH_ID, RICH);
    rig.sessions_until("the new file", |rows| rows.iter().any(|r| r.id.as_str() == RICH_ID));
}

#[test]
fn the_poller_lays_a_hosts_state_over_its_row() {
    // A listed session, so each host change's wake lays its state at once rather than at the next unasked pass.
    let mut rig = Rig::with(|dirs, config| {
        let work = dirs.work.display().to_string();
        drop(write_session(&dirs.claude, "-work-app", RICH_ID, &RICH.replace("/work/app", &work)));
        config.claude_binary = Some(claude(dirs, "turn-interrupt-text", &[]));
    });
    rig.window(MAIN);
    let s = sid(RICH_ID);
    rig.sessions_until("the listed session", |rows| rows.iter().any(|r| r.id == s && r.state == SessionState::Idle));
    rig.prompt(&s, "rivers");
    rig.sessions_until("the running row", |rows| rows.iter().any(|r| r.id == s && r.state == SessionState::Running));
    rig.chat(&s, ChatCommand::Stop);
    rig.sessions_until("the idle row", |rows| rows.iter().any(|r| r.id == s && r.state == SessionState::Idle));
}

#[test]
fn a_follower_sends_its_views_deltas_until_the_view_closes() {
    let mut rig = Rig::with(|dirs, _| drop(write_session(&dirs.claude, "-work-app", LIVE, &exchange(1, None, "first"))));
    let file = rig.dirs().claude.join(format!("projects/-work-app/{LIVE}.jsonl"));
    rig.send(Command::OpenTranscript { view: 7, session: sid(LIVE), branch: None });
    let Event::Transcript { transcript, .. } = rig.until("the render", |e| matches!(e, Event::Transcript { view: 7, .. })) else {
        panic!()
    };
    let shown = transcript.turns.len();
    append(&file, &exchange(3, Some(2), "second"));
    let Event::TranscriptDelta { delta, .. } = rig.until("the delta", |e| matches!(e, Event::TranscriptDelta { view: 7, .. })) else {
        panic!()
    };
    assert_eq!(delta.from as usize, shown, "the new turns follow the shown ones");
    assert!(delta.turns.len() >= 2, "{delta:#?}");

    rig.send(Command::CloseTranscript { view: 7 });
    append(&file, &exchange(5, Some(4), "third"));
    rig.send(Command::OpenTranscript { view: 8, session: sid(LIVE), branch: None });
    rig.until("the second render", |e| matches!(e, Event::Transcript { view: 8, .. }));
    let closed_at = rig.seen.len();
    append(&file, &exchange(7, Some(6), "fourth"));
    rig.until("the second view's delta", |e| matches!(e, Event::TranscriptDelta { view: 8, .. }));
    let stale = rig.seen[closed_at..].iter().any(|e| matches!(e, Event::TranscriptDelta { view: 7, .. }));
    assert!(!stale, "a closed view hears nothing more");
}

/// What `view` shows: its last render with every later delta folded in.
fn shown(seen: &[Event], view: u64) -> Option<Transcript> {
    let at = seen.iter().rposition(|e| matches!(e, Event::Transcript { view: v, .. } if *v == view))?;
    let Event::Transcript { transcript, .. } = &seen[at] else { return None };
    let mut shown = transcript.clone();
    for event in &seen[at + 1..] {
        if let Event::TranscriptDelta { view: v, delta } = event
            && *v == view
        {
            shown.apply(delta.clone());
        }
    }
    Some(shown)
}

fn says(transcript: &Transcript, prompt: &str, reply: &str) -> bool {
    let user = transcript.turns.iter().any(|t| matches!(&t.kind, TurnKind::User { text, .. } if text == prompt));
    let replied = transcript.turns.iter().any(|t| {
        matches!(&t.kind, TurnKind::Assistant { blocks, .. } if blocks.iter().any(|b| matches!(b, Block::Text { text } if text.contains(reply))))
    });
    user && replied
}

#[test]
fn a_new_claude_session_opens_empty_and_follows_its_file_once_listed() {
    let mut rig = Rig::with(|dirs, config| {
        let turn = dirs.bin.join("turn.jsonl");
        std::fs::write(&turn, turn_lines("hello there", "General Kenobi")).unwrap_or_else(|e| panic!("{e}"));
        let flags = ["--append".into(), crate::cli::path(&turn), "--before".into(), "\"type\":\"result\"".into()];
        config.claude_binary = Some(claude(dirs, "turn-reply", &flags));
    });
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.send(Command::OpenTranscript { view: 3, session: s.clone(), branch: None });
    let Event::Transcript { transcript, .. } = rig.until("the empty render", |e| matches!(e, Event::Transcript { view: 3, .. })) else {
        panic!()
    };
    assert_eq!((&transcript.session, transcript.provider, transcript.turns.len()), (&s, Some(Provider::Claude), 0));
    rig.prompt(&s, "hello there");
    rig.chat_until(&s, "the turn's end", ended);
    rig.backend.poll_now();
    while !shown(&rig.seen, 3).is_some_and(|t| says(&t, "hello there", "General Kenobi")) {
        rig.until("view 3's delta", |e| matches!(e, Event::TranscriptDelta { view: 3, .. }));
    }
    rig.send(Command::OpenTranscript { view: 4, session: s.clone(), branch: None });
    let Event::Transcript { transcript, .. } = rig.until("the listed render", |e| matches!(e, Event::Transcript { view: 4, .. })) else {
        panic!()
    };
    assert!(says(&transcript, "hello there", "General Kenobi"), "{transcript:#?}");
    assert!(!rig.seen.iter().any(|e| matches!(e, Event::TranscriptFailed { .. })), "{:#?}", rig.seen);
}

#[test]
fn a_new_agy_session_opens_under_its_minted_id_and_again_after_the_rekey() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Agy);
    rig.send(Command::OpenTranscript { view: 4, session: s.clone(), branch: None });
    let Event::Transcript { transcript, .. } = rig.until("the empty render", |e| matches!(e, Event::Transcript { view: 4, .. })) else {
        panic!()
    };
    assert_eq!((&transcript.session, transcript.provider, transcript.turns.len()), (&s, Some(Provider::Agy), 0));
    rig.prompt(&s, "hello agy");
    let Event::SessionRekeyed { to, .. } = rig.until("the rekey", |e| matches!(e, Event::SessionRekeyed { from, .. } if *from == s)) else {
        panic!()
    };
    rig.send(Command::CloseTranscript { view: 4 });
    rig.send(Command::OpenTranscript { view: 5, session: to.clone(), branch: None });
    let Event::Transcript { transcript, .. } = rig.until("agy's render", |e| matches!(e, Event::Transcript { view: 5, .. })) else {
        panic!()
    };
    assert_eq!((&transcript.session, transcript.provider), (&to, Some(Provider::Agy)));
    if !rig.chats(&to).iter().any(ended) {
        rig.chat_until(&to, "the turn's end", ended);
    }
    rig.backend.poll_now();
    rig.drain();
    assert!(!rig.seen.iter().any(|e| matches!(e, Event::TranscriptFailed { .. })), "{:#?}", rig.seen);
}

fn status(path: &Path) -> Option<(u64, Value)> {
    let text = std::fs::read_to_string(path).ok()?;
    let inode = std::fs::metadata(path).ok()?.ino();
    Some((inode, serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))))
}

// Settings comes straight from the worker, after it applies every preceding window command.
fn wait_for_window_commands(rig: &mut Rig, what: &str) {
    rig.send(Command::LoadSettings);
    rig.until(what, |e| matches!(e, Event::Settings(_)));
}

/// The window keyed `key` saying whether it is at the bottom of `session`, read up to `seen_ms`.
fn reading(key: &str, session: &SessionId, at_bottom: bool, seen_ms: i64) -> Command {
    Command::WindowReading { key: key.into(), session: session.clone(), at_bottom, seen_ms }
}

fn state_of(doc: &Value, session: &SessionId) -> Option<String> {
    doc["sessions"][session.as_str()]["state"].as_str().map(str::to_owned)
}

#[test]
fn the_status_file_is_written_only_when_on_and_changed_and_removed_at_the_quit() {
    let mut rig = Rig::replaying("turn-interrupt-text");
    let path = rig.dirs().config.join("session-status.json");
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "rivers");
    rig.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    rig.host_state(&s, SessionState::Running);
    rig.backend.poll_now();
    assert!(!path.exists(), "Settings leave publishing off");

    let mut config = ConfigStore::new(rig.dirs().config.join("config.json")).load();
    config.integrations.publish_status = true;
    rig.send(Command::SaveSettings(config));
    rig.until("publishing on", |e| matches!(e, Event::Settings(c) if c.integrations.publish_status));
    rig.backend.poll_now();
    let (inode, doc) = status(&path).unwrap_or_else(|| panic!("no status file"));
    assert_eq!(state_of(&doc, &s).as_deref(), Some("running"), "{doc:#}");
    assert_eq!((doc["sessions"][s.as_str()]["hosted"].as_bool(), doc["sessions"][s.as_str()]["window"].as_i64()), (Some(true), Some(42)));
    rig.backend.poll_now();
    assert_eq!(status(&path).map(|(i, _)| i), Some(inode), "nothing changed, so nothing was written");

    rig.chat(&s, ChatCommand::Stop);
    rig.host_state(&s, SessionState::Idle);
    rig.backend.poll_now();
    let (rewritten, doc) = status(&path).unwrap_or_else(|| panic!("no status file"));
    assert_ne!(rewritten, inode);
    assert_eq!(state_of(&doc, &s).as_deref(), Some("idle"), "{doc:#}");

    rig.backend.shutdown();
    assert!(!path.exists(), "the quit removes the file");
}

#[test]
fn a_window_number_learned_after_the_window_opened_reaches_the_status_file() {
    let mut rig = Rig::with(|dirs, real| {
        let store = ConfigStore::new(dirs.config.join("config.json"));
        let mut config = store.load();
        config.integrations.publish_status = true;
        store.save(config).unwrap_or_else(|e| panic!("settings: {e}"));
        real.claude_binary = Some(claude(dirs, "turn-interrupt-text", &[]));
    });
    let path = rig.dirs().config.join("session-status.json");
    // A window announces itself on mount with no number, and again once the OS gave it one.
    rig.send(Command::WindowOpened { key: MAIN.into(), window_number: None });
    rig.send(Command::WindowListening { key: MAIN.into() });
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "rivers");
    rig.host_state(&s, SessionState::Running);
    rig.backend.poll_now();
    let window = |path: &Path| {
        let (_, doc) = status(path).unwrap_or_else(|| panic!("no status file"));
        (doc["sessions"][s.as_str()]["hosted"].as_bool(), doc["sessions"][s.as_str()]["window"].as_i64())
    };
    assert_eq!(window(&path), (Some(true), None), "hosted, with no number yet");
    rig.send(Command::WindowOpened { key: MAIN.into(), window_number: Some(77) });
    wait_for_window_commands(&mut rig, "the window number");
    rig.backend.poll_now();
    assert_eq!(window(&path), (Some(true), Some(77)));
    rig.chat(&s, ChatCommand::Stop);
    rig.host_state(&s, SessionState::Idle);
    rig.backend.shutdown();
}

#[test]
fn a_hosted_session_keeps_its_cli_and_badges_the_remaining_window_once_its_home_window_closes() {
    let mut rig = Rig::with(|dirs, real| {
        let store = ConfigStore::new(dirs.config.join("config.json"));
        let mut config = store.load();
        config.integrations.publish_status = true;
        store.save(config).unwrap_or_else(|e| panic!("settings: {e}"));
        real.claude_binary = Some(claude(dirs, "turn-interrupt-text", &[]));
    });
    let path = rig.dirs().config.join("session-status.json");
    for (key, number) in [(OTHER, 22), (MAIN, 11)] {
        rig.send(Command::WindowOpened { key: key.into(), window_number: Some(number) });
        rig.send(Command::WindowListening { key: key.into() });
    }
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "rivers");
    rig.host_state(&s, SessionState::Running);
    let window = |rig: &mut Rig| {
        wait_for_window_commands(rig, "the window commands");
        rig.backend.poll_now();
        let (_, doc) = status(&path).unwrap_or_else(|| panic!("no status file"));
        (doc["sessions"][s.as_str()]["hosted"].as_bool(), doc["sessions"][s.as_str()]["window"].as_i64())
    };
    assert_eq!(window(&mut rig), (Some(true), Some(11)), "the window that sent is home");
    rig.send(Command::WindowShows { key: OTHER.into(), session: Some(s.clone()) });
    assert_eq!(window(&mut rig), (Some(true), Some(11)), "showing it elsewhere leaves the badge on its Space");
    let pgid = rig.backend.pgid(&s).unwrap_or_else(|| panic!("the CLI runs"));
    rig.send(Command::WindowClosed { key: MAIN.into() });
    assert_eq!(window(&mut rig), (Some(true), Some(22)), "the window that stays takes it");
    rig.send(Command::WindowClosed { key: OTHER.into() });
    assert_eq!(window(&mut rig), (Some(true), None), "with no windows open, the host stays live without a window");
    rig.send(Command::WindowOpened { key: "main#3".into(), window_number: None });
    rig.send(Command::ClaimHosts { key: "main#3".into(), sessions: vec![s.clone()] });
    assert_eq!(window(&mut rig), (Some(true), None), "claimed host stays windowless until the restored window gets its number");
    rig.send(Command::WindowOpened { key: "main#3".into(), window_number: Some(99) });
    assert_eq!(window(&mut rig), (Some(true), Some(99)), "status file publishes the restored window number on its new Space");
    assert_eq!(rig.backend.pgid(&s), Some(pgid), "the CLI outlives its home window");
    rig.backend.shutdown();
    assert!(wait_group_gone(pgid, NEVER));
}

/// 2026-11-30T11:00:00Z, which `store::line`'s timestamps count seconds from.
const LINES_FROM_MS: i64 = 1_796_036_400_000;

#[test]
fn a_session_a_window_without_focus_shows_stays_unread_in_the_status_file_until_that_window_has_focus() {
    let clock = Arc::new(AtomicI64::new(LINES_FROM_MS + 60_000));
    let at = |second: i64| LINES_FROM_MS + second * 1_000;
    let ticks = Arc::clone(&clock);
    let mut rig = Rig::with(|dirs, config| {
        write_session(&dirs.claude, "-work-app", LIVE, &exchange(1, None, "first"));
        let store = ConfigStore::new(dirs.config.join("config.json"));
        let mut settings = store.load();
        settings.integrations.publish_status = true;
        store.save(settings).unwrap_or_else(|e| panic!("settings: {e}"));
        config.clock = Arc::new(move || ticks.load(Ordering::Relaxed));
    });
    let path = rig.dirs().config.join("session-status.json");
    let file = rig.dirs().claude.join("projects/-work-app").join(format!("{LIVE}.jsonl"));
    let s = sid(LIVE);
    let state = |rig: &mut Rig, what: &str| {
        wait_for_window_commands(rig, what);
        rig.backend.poll_now();
        status(&path).and_then(|(_, doc)| state_of(&doc, &s).map(|st| (st, doc["sessions"][s.as_str()]["window"].as_i64())))
    };
    let reply = |rig: &mut Rig, n: u8, second: u32| {
        // The poller can discover the append before LoadSessions and mark it read under the old focus.
        wait_for_window_commands(rig, "focus to leave the window before the reply");
        append(&file, &line(text_reply(&format!("msg_{n}"), "more"), LIVE, n, Some(n - 1), second));
        rig.send(Command::LoadSessions);
        rig.sessions_until("the newer reply", |rows| rows.iter().any(|r| r.id == s && r.last_event_ms == Some(at(i64::from(second)))));
    };
    rig.window(MAIN);
    rig.window(OTHER);
    rig.send(Command::WindowFocused { key: MAIN.into() });
    rig.send(Command::WindowShows { key: MAIN.into(), session: Some(s.clone()) });
    rig.send(reading(MAIN, &s, true, at(0)));
    assert_eq!(state(&mut rig, "read while its bottom shows with focus"), None, "{:?}", status(&path));

    rig.send(Command::WindowFocused { key: OTHER.into() });
    reply(&mut rig, 3, 120);
    clock.store(at(180), Ordering::Relaxed);
    assert_eq!(
        state(&mut rig, "focus in the other window"),
        Some(("unread".to_owned(), Some(42))),
        "shown, but in a window nobody is looking at, still badges MAIN's Space"
    );
    rig.send(Command::WindowFocused { key: MAIN.into() });
    assert_eq!(state(&mut rig, "its window focused again"), None, "read once its window has focus");

    // Another app or Space takes focus: no window of this app has it.
    rig.send(Command::WindowBlurred { key: MAIN.into() });
    reply(&mut rig, 4, 240);
    clock.store(at(300), Ordering::Relaxed);
    assert_eq!(state(&mut rig, "the app in the background"), Some(("unread".to_owned(), Some(42))));
    rig.send(Command::WindowFocused { key: MAIN.into() });
    assert_eq!(state(&mut rig, "the app back"), None);

    // Scrolled up in the focused window: what lands below is unread, and neither a prompt nor leaving reads it.
    rig.send(reading(MAIN, &s, false, at(240)));
    reply(&mut rig, 5, 360);
    clock.store(at(420), Ordering::Relaxed);
    let unread = Some(("unread".to_owned(), Some(42)));
    assert_eq!(state(&mut rig, "scrolled up"), unread);
    rig.send(Command::WindowBlurred { key: MAIN.into() });
    rig.send(Command::WindowFocused { key: MAIN.into() });
    rig.send(Command::WindowShows { key: MAIN.into(), session: Some(s.clone()) });
    assert_eq!(state(&mut rig, "shown again, not landed yet"), unread);
    rig.send(reading(MAIN, &s, true, at(240)));
    assert_eq!(state(&mut rig, "scrolled to the bottom"), None);
    assert_eq!(ccm_core::Backend::viewed(&rig.backend).get(&s), Some(&at(360)), "read up to its newest turn, not up to now");
}

#[test]
fn a_turn_ending_at_the_focused_windows_bottom_is_never_published_unread() {
    let clock = Arc::new(AtomicI64::new(LINES_FROM_MS + 60_000));
    let ticks = Arc::clone(&clock);
    let mut rig = Rig::with(|dirs, config| {
        write_session(&dirs.claude, "-work-app", LIVE, &exchange(1, None, "first"));
        let store = ConfigStore::new(dirs.config.join("config.json"));
        let mut settings = store.load();
        settings.integrations.publish_status = true;
        store.save(settings).unwrap_or_else(|e| panic!("settings: {e}"));
        config.clock = Arc::new(move || ticks.load(Ordering::Relaxed));
    });
    let path = rig.dirs().config.join("session-status.json");
    let file = rig.dirs().claude.join("projects/-work-app").join(format!("{LIVE}.jsonl"));
    let s = sid(LIVE);
    rig.window(MAIN);
    rig.send(Command::WindowFocused { key: MAIN.into() });
    rig.send(Command::WindowShows { key: MAIN.into(), session: Some(s.clone()) });
    rig.send(reading(MAIN, &s, true, LINES_FROM_MS));
    wait_for_window_commands(&mut rig, "the window at the bottom");
    for n in 3..9u8 {
        let second = u32::from(n) * 60;
        clock.store(LINES_FROM_MS + i64::from(second) * 1_000, Ordering::Relaxed);
        append(&file, &line(text_reply(&format!("msg_{n}"), "more"), LIVE, n, Some(n - 1), second));
        // One pass of the poller: what it writes first already holds the reply as read.
        rig.backend.poll_now();
        let (_, doc) = status(&path).unwrap_or_else(|| panic!("no status file"));
        assert_eq!(state_of(&doc, &s), None, "reply {n}");
        assert_eq!(ccm_core::Backend::viewed(&rig.backend).get(&s), Some(&(LINES_FROM_MS + i64::from(second) * 1_000)), "reply {n}");
    }
}

#[test]
fn an_unread_session_keeps_its_window_in_the_status_file_after_its_host_exits() {
    let clock = Arc::new(AtomicI64::new(LINES_FROM_MS + 60_000));
    let at = |second: i64| LINES_FROM_MS + second * 1_000;
    let ticks = Arc::clone(&clock);
    let mut rig = Rig::with(|dirs, real| {
        let store = ConfigStore::new(dirs.config.join("config.json"));
        let mut settings = store.load();
        settings.integrations.publish_status = true;
        store.save(settings).unwrap_or_else(|e| panic!("settings: {e}"));
        real.claude_binary = Some(claude(dirs, "turn-interrupt-text", &[]));
        real.clock = Arc::new(move || ticks.load(Ordering::Relaxed));
    });
    let path = rig.dirs().config.join("session-status.json");
    for (key, number) in [(MAIN, 11), (OTHER, 22)] {
        rig.send(Command::WindowOpened { key: key.into(), window_number: Some(number) });
        rig.send(Command::WindowListening { key: key.into() });
    }
    rig.send(Command::WindowFocused { key: MAIN.into() });
    let s = rig.new_session(Provider::Claude);
    rig.send(Command::WindowShows { key: MAIN.into(), session: Some(s.clone()) });
    rig.send(reading(MAIN, &s, true, at(60)));
    rig.prompt(&s, "rivers");
    rig.host_state(&s, SessionState::Running);

    // Leave MAIN unfocused while the turn finishes so the reply lands unread.
    rig.send(Command::WindowBlurred { key: MAIN.into() });
    wait_for_window_commands(&mut rig, "MAIN blurred");
    let file = rig.dirs().claude.join("projects/-work-app").join(format!("{s}.jsonl"));
    write_session(&rig.dirs().claude, "-work-app", s.as_str(), &exchange(1, None, "first"));
    append(&file, &line(text_reply("msg_3", "done"), s.as_str(), 3, Some(2), 120));
    rig.chat(&s, ChatCommand::Stop);
    rig.host_state(&s, SessionState::Idle);
    rig.send(Command::LoadSessions);
    rig.sessions_until("unread reply listed", |rows| rows.iter().any(|r| r.id == s && r.last_event_ms == Some(at(120))));
    clock.store(at(180), Ordering::Relaxed);

    let entry = |rig: &mut Rig| {
        wait_for_window_commands(rig, "window state");
        rig.backend.poll_now();
        status(&path).and_then(|(_, doc)| {
            let v = doc["sessions"].get(s.as_str())?;
            Some((v["state"].as_str()?.to_owned(), v["hosted"].as_bool()?, v["window"].as_i64()))
        })
    };
    assert_eq!(entry(&mut rig), Some(("unread".to_owned(), true, Some(11))));

    // Simulate idle TTL reaping the host: the session goes cold, yet stays unread on MAIN's Space.
    rig.chat(&s, ChatCommand::Close { force: true });
    rig.chat_until(&s, "host exited", |e| matches!(e, ChatEvent::Exit { .. }));
    assert_eq!(entry(&mut rig), Some(("unread".to_owned(), false, Some(11))), "reaped host keeps MAIN's window number");

    // Closing MAIN re-homes the remembered unread badge to OTHER.
    rig.send(Command::WindowClosed { key: MAIN.into() });
    assert_eq!(entry(&mut rig), Some(("unread".to_owned(), false, Some(22))));

    // Focusing OTHER at the session's bottom clears unread.
    rig.send(Command::WindowShows { key: OTHER.into(), session: Some(s.clone()) });
    rig.send(reading(OTHER, &s, true, at(60)));
    rig.send(Command::WindowFocused { key: OTHER.into() });
    assert_eq!(entry(&mut rig), None);
    rig.backend.shutdown();
}

/// A prompt line written `ago` seconds before now, so its turn is the CLI's move.
fn prompt_line(session: &str, ago: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let at = i64::try_from(now - ago).unwrap_or_else(|e| panic!("{e}"));
    let minute = ccm_domain::find::query::LocalDateTime::from_epoch_secs(at, 0).unwrap_or_else(|| panic!("a minute"));
    let stamp = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", minute.year, minute.month, minute.day, minute.hour, minute.minute, at % 60);
    line(user("keep going"), session, 1, None, 0).replace("2026-11-30T11:00:00Z", &stamp)
}

#[test]
fn a_session_mid_turn_in_an_outside_cli_lists_and_publishes_as_running() {
    let (fresh, stale) = ("eeeeeeee-5555-4555-8555-000000000005", "ffffffff-6666-4666-8666-000000000006");
    let mut rig = Rig::with(|dirs, _| {
        write_session(&dirs.claude, "-work-app", fresh, &prompt_line(fresh, 5));
        write_session(&dirs.claude, "-work-app", stale, &prompt_line(stale, 600));
    });
    let mut config = ConfigStore::new(rig.dirs().config.join("config.json")).load();
    config.integrations.publish_status = true;
    rig.send(Command::SaveSettings(config));
    rig.until("publishing on", |e| matches!(e, Event::Settings(c) if c.integrations.publish_status));
    rig.send(Command::LoadSessions);
    let rows = rig.sessions_until("both sessions", |rows| rows.len() == 2);
    let state = |id: &str| rows.iter().find(|r| r.id.as_str() == id).map(|r| r.state);
    assert_eq!((state(fresh), state(stale)), (Some(SessionState::Running), Some(SessionState::Idle)), "no host here runs either");

    rig.backend.poll_now();
    let (_, doc) = status(&rig.dirs().config.join("session-status.json")).unwrap_or_else(|| panic!("no status file"));
    assert_eq!(state_of(&doc, &sid(fresh)).as_deref(), Some("running"), "{doc:#}");
    assert_eq!(doc["sessions"][fresh]["hosted"].as_bool(), Some(false));
    assert_eq!(state_of(&doc, &sid(stale)), None, "a stale unfinished turn is not running, and never viewed is never unread");
}

#[test]
fn a_turn_a_host_here_left_unfinished_is_not_running_once_the_host_is_gone() {
    // The prompt's line, written as Claude echoes it: a fresh turn its file never finishes.
    let mut rig = Rig::with(|dirs, config| {
        let recorded = crate::claude::recording("turn-interrupt-text").session();
        let prompt = dirs.bin.join("prompt.jsonl");
        std::fs::write(&prompt, prompt_line(recorded.as_str(), 0)).unwrap_or_else(|e| panic!("{e}"));
        let flags = ["--append".into(), crate::cli::path(&prompt), "--after".into(), "\"type\":\"user\"".into()];
        config.claude_binary = Some(claude(dirs, "turn-interrupt-text", &flags));
    });
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "rivers");
    rig.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    rig.chat(&s, ChatCommand::Close { force: true });
    rig.until("the host gone", |e| matches!(e, Event::Activity(list) if !list.iter().any(|a| a.session == s)));
    rig.send(Command::LoadSessions);
    let rows = rig.sessions_until("the session listed", |rows| rows.iter().any(|r| r.id == s));
    let row = rows.iter().find(|r| r.id == s).unwrap_or_else(|| panic!("{rows:#?}"));
    assert_eq!(row.state, SessionState::Idle, "its file's fresh unfinished turn predates the host's end: {row:#?}");
}

// macOS's `F_GETLK` (core's lock probe) sees a `flock` this process holds; Linux keeps the two lock kinds apart.
#[cfg(target_os = "macos")]
#[test]
fn an_agy_session_an_outside_agy_holds_runs_while_its_recorded_run_does_and_the_lock_is_held() {
    use std::os::unix::io::AsRawFd;
    let (working, parked) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let mut locks = Vec::new();
    let mut rig = Rig::with(|dirs, _| {
        let root = agy_store(&dirs.agy_home);
        for id in [working, parked] {
            let mut session = Fixture::new(&root, id, "/work/app");
            session.user("go").planner("", &[("run_command", serde_json::json!({}))]);
            let lock = std::fs::File::open(session.write().presence_lock()).unwrap_or_else(|e| panic!("{e}"));
            // SAFETY: the descriptor is open for the call.
            assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0, "the outside agy's lock");
            locks.push(lock);
        }
        let running = SummaryFixture { id: working, status: "CASCADE_RUN_STATUS_RUNNING", ..Default::default() };
        write_summaries(&root, &[running, SummaryFixture { id: parked, ..Default::default() }]);
    });
    let state = |rows: &[ccm_domain::SessionRow], id: uuid::Uuid| rows.iter().find(|r| r.id.as_str() == id.to_string()).map(|r| r.state);
    let rows = rig.sessions_until("both sessions", |rows| rows.len() == 2);
    assert_eq!((state(&rows, working), state(&rows, parked)), (Some(SessionState::Running), Some(SessionState::Idle)));

    drop(locks);
    rig.backend.poll_now();
    rig.sessions_until("the run a dead agy recorded", |rows| state(rows, working) == Some(SessionState::Idle));
}

#[test]
fn published_worker_unread_follows_stored_promotion_without_losing_the_read_mark() {
    let mut rig = Rig::with(|dirs, config| {
        write_session(&dirs.claude, "-work-app", LIVE, &exchange(1, None, "reply"));
        ccm_core::persist::ParentsStore::new(config.config_dir.spawn_parents_json()).record(LIVE, "owner").unwrap();
        std::fs::write(dirs.config.join("viewed.json"), serde_json::json!({(LIVE): LINES_FROM_MS}).to_string()).unwrap();
        let store = ConfigStore::new(config.config_dir.config_json());
        let mut settings = store.load();
        settings.integrations.publish_status = true;
        store.save(settings).unwrap();
    });
    let path = rig.dirs().config.join("session-status.json");
    rig.sessions_until("the worker", |rows| rows.iter().any(|r| r.spawned_by.is_some()));
    let published = |rig: &Rig| {
        rig.backend.poll_now();
        state_of(&status(&path).unwrap().1, &sid(LIVE))
    };
    assert_eq!(published(&rig), None);
    for promoted in [true, false] {
        rig.send(Command::Meta(ccm_domain::backend::MetaCommand::SetPromoted { session: sid(LIVE), promoted }));
        rig.until("promotion stored", |e| matches!(e, Event::Meta { .. }));
        assert_eq!(published(&rig).as_deref(), promoted.then_some("unread"));
    }
}
