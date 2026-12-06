//! Work that outlives its turn, on the installed Claude: a backgrounded `sleep` keeps the session `Running` (the
//! sidebar's `Event::Activity` and `session-status.rune.json`) after Claude reports itself idle, and both clear once the
//! sleep exits; a quit while one sleeps reaps it with the rest of the CLI's process group.

use ccm_core::timing;
use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::backend::status::Indicator;
use ccm_domain::{Event, Provider, SessionState};

use crate::rig::{Rig, naming};

fn background(command: &str) -> String {
    format!(
        "Use the Bash tool with run_in_background set to true to run exactly this command: {command}. Do not wait for it or \
         check on it. Then reply with exactly: started"
    )
}

/// The session's state in the last `Event::Activity` among `rig.seen[..to]` that lists it.
fn state_at(rig: &Rig, to: usize) -> Option<SessionState> {
    let session = rig.session();
    rig.seen[..to].iter().rev().find_map(|e| match e {
        Event::Activity(list) => list.iter().find(|a| a.session == session).map(|a| a.state),
        _ => None,
    })
}

/// Waits until `session-status.rune.json` shows the session in a state `want` accepts.
fn published(rig: &Rig, what: &str, want: impl Fn(Option<Indicator>) -> bool) {
    let mut last = None;
    let shown = timing::poll_until(timing::REAL_CLI_EVENT, || {
        last = rig.published_state();
        want(last)
    });
    assert!(shown, "session-status.rune.json never showed the session {what}: last {last:?}");
}

pub fn keeps_running_past_idle() {
    let mut rig = Rig::new("background", Provider::Claude);
    rig.publish_status();
    let from = rig.mark();
    rig.prompt(&background("sleep 8"));
    let (running, _) = rig.chat_wait_at(from, "Claude running", |e| *e == ChatEvent::Run { run: RunState::Running });
    let end = rig.turn_end(from);
    assert!(end.ok, "the turn failed: {:#?}", rig.chats(from));
    let (idle, _) = rig.chat_wait_at(running, "Claude idle after the turn", |e| *e == ChatEvent::Run { run: RunState::Idle });
    rig.chat_wait(from, "the background task counted", |e| matches!(e, ChatEvent::Activity { activity } if activity.background > 0));
    rig.note_group();
    assert_eq!(state_at(&rig, idle + 1), Some(SessionState::Running), "the session runs on once Claude is idle: {:#?}", rig.chats(from));
    published(&rig, "running", |s| s == Some(Indicator::Running));

    let done = rig
        .chat_wait_at(idle, "the background task's end", |e| matches!(e, ChatEvent::Activity { activity } if activity.background == 0))
        .0;
    let session = rig.session();
    let went_idle =
        |e: &Event| matches!(e, Event::Activity(list) if list.iter().any(|a| a.session == session && a.state == SessionState::Idle));
    let early: Vec<&Event> = rig.seen[idle..done].iter().filter(|e| went_idle(e)).collect();
    assert!(early.is_empty(), "the session went idle while the sleep still ran: {early:#?}");
    rig.wait(done, "the session idle", went_idle);
    published(&rig, "no longer running", |s| s.is_some_and(|s| s != Indicator::Running));
    rig.finish();
}

pub fn quit_reaps_a_sleeping_grandchild() {
    let mut rig = Rig::new("quit mid-sleep", Provider::Claude);
    // A duration no other process on this Mac sleeps for, so `pgrep -f` finds only this test's.
    let seconds = format!("{}.{}", 300 + std::process::id() % 100, std::process::id());
    let sleep = format!("sleep {seconds}");
    let from = rig.mark();
    rig.prompt(&background(&sleep));
    let end = rig.turn_end(from);
    assert!(end.ok, "the turn failed: {:#?}", rig.chats(from));
    rig.note_group();
    let started = timing::poll_until(timing::REAL_CLI_EVENT, || !naming(&sleep).is_empty());
    assert!(started, "no `{sleep}` runs: {:#?}", rig.chats(from));
    rig.finish();
    let mut left = Vec::new();
    let gone = timing::poll_until(timing::HOST_END, || {
        left = naming(&sleep);
        left.is_empty()
    });
    assert!(gone, "the backgrounded `{sleep}` outlived the quit: {left:#?}");
}
