//! L2: `RealBackend` reads a fixture Claude root through claude-code-manager-core, copied into a
//! temporary folder so nothing reads or writes the user's `~/.claude`.

#![deny(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use ccm_core::{Backend, Command, Event, RealBackend};
use ccm_domain::{SessionRow, SessionState};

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

fn load(root: &Path) -> Vec<Event> {
    let backend = RealBackend::new(root);
    backend.send(Command::LoadSessions);
    backend.drain()
}

fn sorted_rows(events: Vec<Event>) -> Vec<SessionRow> {
    let [Event::Sessions(mut rows)] = <[Event; 1]>::try_from(events).unwrap_or_else(|e| panic!("expected one event, got {e:?}")) else {
        panic!("expected a Sessions event")
    };
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows
}

#[test]
fn the_fixture_root_lists_its_sessions_as_idle_rows() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    copy_tree(Path::new(FIXTURE), tmp.path());
    let rows = sorted_rows(load(tmp.path()));
    let got: Vec<(&str, &str, &str, SessionState)> =
        rows.iter().map(|r| (r.id.as_str(), r.title.as_str(), r.project.as_str(), r.state)).collect();
    assert_eq!(
        got,
        vec![
            ("11111111-1111-4111-8111-111111111111", "Fix the flaky login test", "demo", SessionState::Idle),
            ("22222222-2222-4222-8222-222222222222", "Add dark mode to settings", "demo", SessionState::Idle),
        ]
    );
}

#[test]
fn a_root_with_no_projects_lists_nothing() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    assert!(sorted_rows(load(&tmp.path().join("absent"))).is_empty());
}

#[test]
fn loading_wakes_the_ui() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let backend = RealBackend::new(tmp.path());
    let (tx, rx) = std::sync::mpsc::channel();
    backend.add_waker(std::sync::Arc::new(move || {
        tx.send(()).ok();
    }));
    backend.send(Command::LoadSessions);
    assert!(rx.try_recv().is_ok(), "send queues its events and wakes before it returns");
    assert_eq!(backend.drain().len(), 1);
}
