//! `LoadSessions` over a fixture Claude root copied into the temp folder: the rows, an absent root, and the waker.

use std::path::Path;
use std::sync::Arc;

use ccm_domain::{Command, Event, SessionState};

use super::Rig;
use crate::NEVER;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/claude");

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    let entries = std::fs::read_dir(from).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("{}: {e}", from.display()));
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if src.is_dir() {
            copy_tree(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
        }
    }
}

#[test]
fn the_fixture_root_lists_its_sessions_as_idle_rows() {
    let mut rig = Rig::with(|dirs, _| copy_tree(Path::new(FIXTURE), &dirs.claude));
    rig.send(Command::LoadSessions);
    let mut rows = rig.sessions_until("the fixture's sessions", |rows| rows.len() == 2);
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let got: Vec<(&str, &str, &str, SessionState)> =
        rows.iter().map(|r| (r.id.as_str(), r.title.as_str(), r.project.as_str(), r.state)).collect();
    assert_eq!(
        got,
        vec![
            ("11111111-1111-4111-8111-111111111111", "Fix the flaky login test", "demo", SessionState::Idle),
            ("22222222-2222-4222-8222-222222222222", "Add dark mode to settings", "demo", SessionState::Idle),
        ]
    );
    rig.until("the answer's warnings", |e| matches!(e, Event::Warnings(w) if w.is_empty()));
}

#[test]
fn a_root_with_no_projects_lists_nothing() {
    let mut rig = Rig::with(|dirs, config| config.claude_root = dirs.claude.join("absent"));
    rig.send(Command::LoadSessions);
    assert!(rig.sessions_until("the answer", |_| true).is_empty());
}

#[test]
fn loading_wakes_the_ui_from_the_worker() {
    let rig = Rig::new();
    let (tx, rx) = std::sync::mpsc::channel();
    rig.backend.add_waker(Arc::new(move || {
        tx.send(()).ok();
    }));
    rig.send(Command::LoadSessions);
    let mut sessions = 0;
    while sessions == 0 {
        rx.recv_timeout(NEVER).unwrap_or_else(|e| panic!("no wake: {e}"));
        sessions += rig.backend.drain().iter().filter(|e| matches!(e, Event::Sessions(_))).count();
    }
}

/// The test knobs: a pinned clock stamps what the backend writes, and with no poll interval a session written after the
/// start is listed by `poll_now`, the one pass nothing else asked for.
#[test]
fn a_pinned_clock_stamps_writes_and_poll_now_lists_a_session_no_timer_would() {
    const PINNED: i64 = 1_800_000_000_000;
    let mut rig = Rig::with(|_, config| {
        config.clock = Arc::new(|| PINNED);
        config.poll_interval = None;
    });
    assert_eq!(rig.backend.now_ms(), PINNED);
    rig.send(Command::Composer(ccm_domain::backend::composer::ComposerCommand::SetDraft {
        key: "s1".into(),
        text: "x".into(),
        attachments: Vec::new(),
    }));
    let stamped = rig.until("the draft", |e| matches!(e, Event::Composer { .. }));
    assert!(matches!(&stamped, Event::Composer { doc, .. } if doc.drafts.get("s1").map(|d| d.at_ms) == Some(PINNED)), "{stamped:?}");
    rig.send(Command::LoadSessions);
    assert!(rig.sessions_until("the empty root", |_| true).is_empty());
    copy_tree(Path::new(FIXTURE), &rig.dirs().claude);
    rig.backend.poll_now();
    rig.sessions_until("the sessions written after the start", |rows| rows.len() == 2);
}
