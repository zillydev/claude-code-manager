//! Rune delivering the close and quit requests and a deep link to the hooks the app registers, through
//! script events, and the guard that keeps a headless run off the user's sessions.

use ccm_core::fake::{SESSION_IDS, SHUTDOWN_MARK};

use crate::support::{Job, claim, render_all, spawn};

fn job<'a>(name: &'a str, scenario: &'a str, script: &'a str) -> Job<'a> {
    Job { name, scenario, script: Some(script), tree_only: true }
}

#[test]
fn close_and_quit_requests_wait_on_a_running_session_only() {
    let runs = render_all(&[
        job("close-busy", "busy", "close-request.json"),
        job("close-idle", "idle", "close-request.json"),
        job("quit-busy", "busy", "quit-request.json"),
        job("quit-idle", "idle", "quit-request.json"),
    ]);
    let [close_busy, close_idle, quit_busy, quit_idle] = <[_; 4]>::try_from(runs).unwrap_or_else(|_| panic!("four jobs, four runs"));
    assert_eq!(close_busy.tree.text_in("close-notice", "text"), Some("Close blocked: 1 session running"));
    assert!(!close_idle.tree.has("close-notice"), "an idle window closes without a notice");
    // Rune runs on_close only on an allowed close, and on_close takes the window's key out of the open set.
    assert_eq!(close_idle.tree.text("window-keys"), Some("Open: none"));
    assert_eq!(close_busy.tree.text("window-keys"), Some("Open: main#1"));
    assert_eq!(quit_busy.tree.text_in("close-notice", "text"), Some("Quit blocked: 1 session running"));
    assert!(!quit_busy.stderr.contains(SHUTDOWN_MARK), "a deferred quit runs no on_quit: {}", quit_busy.stderr);
    let shutdowns = quit_idle.stderr.lines().filter(|l| *l == SHUTDOWN_MARK).count();
    assert_eq!(shutdowns, 1, "an allowed quit runs on_quit, which stops the backend once: {}", quit_idle.stderr);
}

#[test]
fn a_deep_link_selects_its_session() {
    let [run] = <[_; 1]>::try_from(render_all(&[job("open-url", "idle", "open-url.json")])).unwrap_or_else(|_| panic!("one run"));
    let opened = format!("Opened session {}", SESSION_IDS[2]);
    assert_eq!(run.tree.text_in("deep-link", "text"), Some(opened.as_str()));
    let detail = run.tree.texts_under("detail-md");
    assert!(detail.iter().any(|t| t.contains("Profile the discovery cache")), "{detail:?}");
}

#[test]
fn a_headless_run_without_the_fake_backend_refuses_the_real_sessions() {
    let dir = claim("refused");
    let out = spawn(&dir, |command| {
        command.args(["--snap", "/dev/null"]);
    });
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--fake-backend"), "{stderr}");
    let written: Vec<_> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    assert_eq!(written, [std::ffi::OsString::from("home")], "the refused run wrote nothing beside the empty HOME");
    let home: Vec<_> = std::fs::read_dir(dir.join("home")).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    assert!(home.is_empty(), "the refused run wrote {home:?}");
}
