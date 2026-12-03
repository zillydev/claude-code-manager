//! `LoadSessions` over a fixture Claude root copied into the temp folder: the rows, an absent root, and the waker.

use std::path::Path;
use std::sync::Arc;

use ccm_core::Backend;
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
