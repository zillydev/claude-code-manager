//! Rune delivering the close and quit requests and deep links to the hooks the app registers, through script events:
//! the close guard's dialog and its buttons, links routed by the backend's router, and the guards that keep a headless
//! or live run off the user's own folders.

use std::path::Path;

use ccm_core::real::live_log::SHUT_DOWN;

use crate::support::{Job, PASSED, REQUIRE_HEADLESS_ENV, Replay, Seed, Who, bare_of, claim, render_all, script, spawn};

/// `inbox/login`'s host held mid-turn once the busy scripts send it a prompt; in the idle seed nothing plays for it, so
/// its host never starts.
const BUSY: Seed<'static> = IDLE.plays(&[(Who::Fixture("inbox/login"), held)]);
const IDLE: Seed<'static> = Seed::FIXTURES;

fn held(_: &Path) -> Replay {
    Replay::new("claude-wire/turn-reply").hold("end", "\"type\":\"result\"")
}

#[test]
fn window_close_never_asks_and_quit_only_asks_while_busy() {
    let runs = render_all(&[
        Job::walk_tall("close-busy", BUSY, "close-request-busy.json"),
        Job::walk_tall("close-idle", IDLE, "close-request.json"),
        Job::walk_tall("quit-busy", BUSY, "quit-request-busy.json"),
        Job::walk_tall("quit-idle", IDLE, "quit-request.json"),
    ]);
    let [close_busy, close_idle, quit_busy, quit_idle] = <[_; 4]>::try_from(runs).unwrap_or_else(|_| panic!("four jobs, four runs"));
    assert!(!close_busy.tree.has("guard"));
    let blocked = format!("blocked:{}", quit_busy.ids["inbox/login"]);
    let name = quit_busy.tree.text_in(&blocked, "name").unwrap_or_default();
    assert!(name.starts_with("The login test fails"), "the blocked session by its name: {name:?}");
    assert!(!close_idle.tree.has("guard"), "an idle window closes without asking");
    // Rune runs on_close only on an allowed close, and on_close takes the window's key out of the open set (⌘4 shows it).
    assert_eq!(close_idle.tree.label("open-head"), Some("0 open, no window"));
    assert_eq!(close_busy.tree.label("open-head"), Some("1 open, no window"), "a closed window leaves the running host");
    assert_eq!(quit_busy.tree.text("guard-title"), Some("Quit Claude Code Manager?"));
    // The backend stops once either way: at on_quit for an allowed quit, else when the run ends.
    let shutdowns = |run: &crate::support::Run| run.stderr.lines().filter(|l| l.starts_with(SHUT_DOWN)).count();
    assert_eq!((shutdowns(&quit_busy), shutdowns(&quit_idle)), (1, 1), "{}\n{}", quit_busy.stderr, quit_idle.stderr);
}

#[test]
fn the_quit_dialog_dismisses_on_escape_cancel_and_keep_running() {
    let runs = render_all(&[
        Job::walk_tall("quit-escape", BUSY, "quit-escape-busy.json"),
        Job::walk_tall("quit-cancel", BUSY, "quit-cancel-busy.json"),
        Job::walk_tall("quit-keep", BUSY, "quit-keep-busy.json"),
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
    let runs = render_all(&[
        Job::walk("open-url", Seed::FIXTURES, "open-url.json"),
        Job::walk("open-url-refused", Seed::FIXTURES, "open-url-refused.json"),
    ]);
    let [opened, refused] = <[_; 2]>::try_from(runs).unwrap_or_else(|_| panic!("two jobs, two runs"));
    assert!(!opened.tree.has("deep-link"), "the session opening needs no notice");
    let header = opened.tree.texts_under("session-header").join(" ");
    assert!(header.contains("2,000-line store.rs"), "the linked session opens: {header:?}");
    let notice = refused.tree.text_in("deep-link", "text").unwrap_or_default();
    assert!(notice.starts_with("Link refused: https://example.com/session/x"), "{notice}");
    assert!(!refused.tree.has("session-header"), "nothing opened");
}

/// A run starts from an empty environment but the tools' `PATH`, the temp dir and the locale: an override the shell that
/// ran the tests exported (`CLAUDE_CODE_MANAGER_CONFIG_DIR`, `CCM_AGY_ROOT`; cargo's own `CARGO_*` stand in for them)
/// never reaches it.
#[test]
fn a_run_takes_nothing_from_the_tests_environment_but_its_tools() {
    assert!(std::env::vars().any(|(k, _)| k.starts_with("CARGO")), "cargo ran this test with its own variables");
    let out = bare_of(std::path::Path::new("/usr/bin/env")).output().unwrap();
    let seen = String::from_utf8_lossy(&out.stdout);
    let keys: Vec<&str> = seen.lines().filter_map(|l| l.split_once('=').map(|(k, _)| k)).collect();
    assert!(keys.iter().all(|k| PASSED.contains(k)), "only the passed variables: {keys:?}");
}

/// A headless run reads only the folders it is given: with no app config dir named, or with Claude's config dir in
/// HOME's `.claude`, it refuses before the backend starts and writes nothing.
#[test]
fn a_headless_run_refuses_folders_it_was_not_given() {
    let runs = [("refused-no-config", None, "CLAUDE_CODE_MANAGER_CONFIG_DIR"), ("refused-users-claude", Some(".claude"), "the user's own")];
    for (name, claude, why) in runs {
        let dir = claim(name);
        let config = dir.join("config");
        for folder in ["claude", "agy/.gemini/antigravity-cli"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let out = spawn(&dir, |command| {
            command.args(["--snap", "/dev/null"]).env("CCM_AGY_HOME", dir.join("agy")).env_remove("CCM_AGY_ROOT");
            if let Some(claude) = claude {
                let users = dir.join("home").join(claude);
                std::fs::create_dir_all(&users).unwrap();
                command.env("CLAUDE_CONFIG_DIR", users).env("CLAUDE_CODE_MANAGER_CONFIG_DIR", &config);
                std::fs::create_dir_all(&config).unwrap();
            }
        });
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(why), "{name}: {stderr}");
        let written: Vec<_> = std::fs::read_dir(dir.join("home")).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        let expected: Vec<_> = claude.map(|c| dir.join("home").join(c)).into_iter().collect();
        assert_eq!(written, expected, "{name}: the refused run wrote nothing in HOME");
        if claude.is_some() {
            assert!(std::fs::read_dir(&config).unwrap().next().is_none(), "{name}: nothing in the config dir");
        }
    }
}

/// `--live` holds every folder it would write to `Scratch`'s rule before the backend starts: a Rune folder that a
/// symlink takes into `~/Library`, a Claude config dir in `~/.claude`, a Codex home in `~/.codex` or OpenCode's folders in
/// `~/Library`, is refused and nothing lands there.
#[test]
fn a_live_run_refuses_folders_that_lead_into_the_users_own() {
    let runs = [
        ("live-linked-dirs", "RUNE_DIRS_ROOT", "leads out"),
        ("live-users-claude", "CLAUDE_CONFIG_DIR", "the user's own"),
        ("live-users-codex", "CODEX_HOME", "the user's own"),
        ("live-users-opencode", "CCM_OPENCODE_HOME", "the user's own"),
    ];
    for (name, refused, why) in runs {
        let dir = claim(name);
        let (home, root) = (dir.join("home"), dir.join("dirs"));
        let library = home.join("Library");
        for folder in
            [&library, &home.join(".claude"), &home.join(".codex"), &root, &dir.join("claude"), &dir.join("agy/.gemini/antigravity-cli")]
        {
            std::fs::create_dir_all(folder).unwrap();
        }
        let claude = if refused == "CLAUDE_CONFIG_DIR" { home.join(".claude") } else { dir.join("claude") };
        if refused == "RUNE_DIRS_ROOT" {
            std::os::unix::fs::symlink(&library, root.join("config")).unwrap();
        }
        let out = spawn(&dir, |command| {
            command.args(["--live", "--realtime", "--script"]).arg(script("quit-request.json")).arg("--tree").arg(dir.join("tree.json"));
            command.env("CLAUDE_CONFIG_DIR", &claude).env("CCM_AGY_HOME", dir.join("agy")).env_remove("CCM_AGY_ROOT");
            if refused == "CODEX_HOME" {
                command.env("CODEX_HOME", home.join(".codex"));
            }
            if refused == "CCM_OPENCODE_HOME" {
                command.env("CCM_OPENCODE_HOME", &library);
            }
        });
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{name}: {stderr}");
        assert!(stderr.contains(refused) && stderr.contains(why), "{name}: {stderr}");
        for folder in [&library, &home.join(".claude"), &home.join(".codex")] {
            let written: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).collect();
            assert!(written.is_empty(), "{name}: the refused run wrote {written:?}");
        }
    }
}

/// A test run whose flags Rune does not parse (`--snapshot` for `--snap`) asks for no headless run, so only app-tests.sh's
/// marker stops it: it exits 2 at main's first line, before the backend or AppKit, naming the marker.
#[test]
fn a_malformed_test_flag_is_refused_before_a_window_opens() {
    let dir = claim("malformed-flag");
    // A test that clears the run's environment keeps the marker too: spawn applies it after the test's settings.
    let out = spawn(&dir, |command| {
        command.env_clear().args(["--snapshot", "/dev/null"]);
    });
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains(&format!("{REQUIRE_HEADLESS_ENV}=1 is set")), "{stderr}");
    let written: Vec<_> = std::fs::read_dir(dir.join("home")).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    assert!(written.is_empty(), "the refused run wrote {written:?}");
}
