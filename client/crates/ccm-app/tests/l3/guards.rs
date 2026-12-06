//! Rune delivering the close and quit requests and deep links to the hooks the app registers, through script events:
//! the close guard's dialog and its buttons, links routed by the backend's router, and the guard that keeps a headless
//! run off the user's sessions.

use ccm_core::fake::{SESSION_IDS, SHUTDOWN_MARK};

use crate::support::{Job, claim, render_all, script, spawn};

#[test]
fn close_and_quit_requests_ask_while_a_host_runs_and_go_ahead_when_idle() {
    let runs = render_all(&[
        Job::walk("close-busy", "busy", "close-request.json"),
        Job::walk("close-idle", "idle", "close-request.json"),
        Job::walk("quit-busy", "busy", "quit-request.json"),
        Job::walk("quit-idle", "idle", "quit-request.json"),
    ]);
    let [close_busy, close_idle, quit_busy, quit_idle] = <[_; 4]>::try_from(runs).unwrap_or_else(|_| panic!("four jobs, four runs"));
    assert_eq!(close_busy.tree.text("guard-title"), Some("Close this window?"));
    let blocked = format!("blocked:{}", SESSION_IDS[0]);
    assert_eq!(close_busy.tree.text_in(&blocked, "name"), Some("Fix the flaky login test"));
    assert!(!close_idle.tree.has("guard"), "an idle window closes without asking");
    // Rune runs on_close only on an allowed close, and on_close takes the window's key out of the open set (⌘4 shows it).
    assert_eq!(close_idle.tree.label("open-head"), Some("0 open, no window"));
    assert_eq!(close_busy.tree.label("open-head"), Some("1 open, 1 window"), "⌘4 reached the window through the dialog's preview");
    assert_eq!(close_busy.tree.label_in(&blocked, "provider"), Some("claude"), "each blocked session by its CLI's mark");
    assert_eq!(quit_busy.tree.text("guard-title"), Some("Quit Claude Code Manager?"));
    assert!(!quit_busy.stderr.contains(SHUTDOWN_MARK), "a deferred quit runs no on_quit: {}", quit_busy.stderr);
    let shutdowns = quit_idle.stderr.lines().filter(|l| *l == SHUTDOWN_MARK).count();
    assert_eq!(shutdowns, 1, "an allowed quit runs on_quit, which stops the backend once: {}", quit_idle.stderr);
}

#[test]
fn the_dialog_dismisses_on_escape_and_on_its_anyway_button() {
    let runs = render_all(&[
        Job::walk("close-escape", "busy", "close-escape.json"),
        Job::walk("close-anyway", "busy", "close-anyway.json"),
        Job::walk("quit-anyway", "busy", "quit-anyway.json"),
    ]);
    // A headless run ignores Tx::close_window and Tx::quit (rune app.rs:1263-1267), so the window stays and its tree shows
    // the dialog gone; in process the walk ends in rt.shell_request.
    for run in &runs {
        assert!(!run.tree.has("guard"), "the dialog closed");
        assert!(run.tree.has("shell"), "the window is still drawn");
    }
}

#[test]
fn a_deep_link_selects_its_session_and_a_foreign_link_is_refused() {
    let runs =
        render_all(&[Job::walk("open-url", "idle", "open-url.json"), Job::walk("open-url-refused", "idle", "open-url-refused.json")]);
    let [opened, refused] = <[_; 2]>::try_from(runs).unwrap_or_else(|_| panic!("two jobs, two runs"));
    assert!(!opened.tree.has("deep-link"), "the session opening needs no notice");
    let header = opened.tree.texts_under("session-header");
    assert!(header.contains(&"Discovery cache profile"), "the session opens under its alias: {header:?}");
    let notice = refused.tree.text_in("deep-link", "text").unwrap_or_default();
    assert!(notice.starts_with("Link refused: https://example.com/session/x"), "{notice}");
    assert!(!refused.tree.has("session-header"), "nothing opened");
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

/// `--live` holds every folder it would write to `Scratch`'s rule before the backend starts: a Rune folder that a
/// symlink takes into `~/Library`, or a Claude config dir in `~/.claude`, is refused and nothing lands there.
#[test]
fn a_live_run_refuses_folders_that_lead_into_the_users_own() {
    let runs = [("live-linked-dirs", "RUNE_DIRS_ROOT", "leads out"), ("live-users-claude", "CLAUDE_CONFIG_DIR", "the user's own")];
    for (name, refused, why) in runs {
        let dir = claim(name);
        let (home, root) = (dir.join("home"), dir.join("dirs"));
        let library = home.join("Library");
        for folder in [&library, &home.join(".claude"), &root, &dir.join("claude"), &dir.join("agy/.gemini/antigravity-cli")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let claude = if refused == "CLAUDE_CONFIG_DIR" { home.join(".claude") } else { dir.join("claude") };
        if refused == "RUNE_DIRS_ROOT" {
            std::os::unix::fs::symlink(&library, root.join("config")).unwrap();
        }
        let out = spawn(&dir, |command| {
            command.args(["--live", "--realtime", "--script"]).arg(script("quit-request.json")).arg("--tree").arg(dir.join("tree.json"));
            command.env("CLAUDE_CONFIG_DIR", &claude).env("CCM_AGY_HOME", dir.join("agy")).env_remove("CCM_AGY_ROOT");
        });
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(refused) && stderr.contains(why), "{name}: {stderr}");
        for folder in [&library, &home.join(".claude")] {
            let written: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).collect();
            assert!(written.is_empty(), "{name}: the refused run wrote {written:?}");
        }
    }
}
