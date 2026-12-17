//! The Claude Code Manager desktop app: the fail-closed headless guard, the chosen backend, the update watcher and
//! notification clicks around `ccm_ui::app_with_update`. Rune's headless flags (`--snap`, `--tree`, `--script`,
//! `--trace`) render it offscreen instead, with no window, watcher or notification.

#![deny(clippy::unwrap_used, clippy::expect_used)]

use ccm_app::update;

mod backend;
mod live;
mod local;
mod platform;
mod sandbox;

/// Flags only a test or snapshot run passes, matched on the raw command line (also in `--flag=value` form),
/// so a build whose Rune parses no tooling flags still knows it was asked for a headless run.
const TEST_RUN_FLAGS: [&str; 6] = ["--snap", "--tree", "--script", "--trace", "--realtime", backend::LIVE_FLAG];

/// Set (to `1`) by `client/scripts/app-tests.sh` for every run a test spawns: the run is a test whatever its flags say, so
/// a flag Rune does not parse (a misspelt `--snap`) cannot turn it into a desktop launch.
const REQUIRE_HEADLESS_ENV: &str = "CCM_REQUIRE_HEADLESS";

/// Whether `args` (without the program name) ask for a test or snapshot run.
fn asks_for_test_run(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().any(|arg| {
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        TEST_RUN_FLAGS.contains(&name)
    })
}

/// Why this run must not start: it asks for a test run, by its flags or by the harness's marker (`required`), that Rune
/// does not see as headless.
fn refusal(args: impl IntoIterator<Item = String>, required: bool, headless: bool) -> Option<&'static str> {
    if headless {
        None
    } else if asks_for_test_run(args) {
        Some(
            "ccm-app: refusing to open a window for a test run: Rune parsed no headless flag (its tooling is compiled out; \
             keep debug assertions on `rune` or enable its `tooling` feature)",
        )
    } else if required {
        Some(
            "ccm-app: refusing to open a window for a test run: CCM_REQUIRE_HEADLESS=1 is set and Rune parsed no headless \
             flag (--snap, --tree, --script); check the run's arguments",
        )
    } else {
        None
    }
}

/// Fail closed: Rune ignores `--snap`/`--tree`/`--script`/`--trace` when its tooling is compiled out (rune
/// tooling/args.rs:108-110), and a test's malformed flag reaches no headless path either; either run would then open a
/// real window and Dock icon, so it exits 2 first.
fn refuse_unless_headless(args: impl IntoIterator<Item = String>, required: bool, headless: bool) {
    if let Some(reason) = refusal(args, required, headless) {
        eprintln!("{reason}");
        std::process::exit(2);
    }
}

fn main() {
    refuse_unless_headless(std::env::args().skip(1), std::env::var_os(REQUIRE_HEADLESS_ENV).is_some_and(|v| v == "1"), rune::is_headless());
    update::handle_cli_if_asked();
    update::signal_main_entered();
    // Rune ends the process without `Drop` by default (rune quit.rs:120-131); an orderly exit drops
    // the backend after the windows' `on_quit` has stopped it.
    rune::orderly_exit();
    if !rune::is_headless() {
        rune::prewarm_gpu();
    }
    let backend = match backend::choose(rune::extra_args()) {
        Ok(backend) => backend,
        Err(err) => {
            eprintln!("ccm-app: {err}");
            if !rune::is_headless() {
                rune::MessageDialog::error("Claude Code Manager couldn’t connect").detail(err).show();
            }
            std::process::exit(1);
        }
    };
    let host: std::sync::Arc<dyn ccm_ui::UpdateHost> = if rune::is_headless() {
        std::sync::Arc::new(ccm_ui::NoopUpdateHost)
    } else {
        update::MacUpdateHost::host(backend.paths().config_dir.clone())
    };
    let windows = ccm_ui::relaunch_windows(rune::extra_args());
    // Signalling is a no-op without a handoff's readiness pipe, so every launch can report its first frame.
    let app = ccm_ui::app_with_update(backend, host, windows).on_frame_presented(|frame| {
        if frame.presented_at().is_some() {
            update::signal_first_frame_ready();
        }
    });
    // Installing the click handler installs rune-notify's delegate, which a headless run must not.
    if !rune::is_headless() {
        rune_notify::on_click(platform::on_notification_click(app.handle()));
    }
    app.run();
}

#[cfg(test)]
mod tests {
    use super::{REQUIRE_HEADLESS_ENV, asks_for_test_run, refusal};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn rune_tooling_is_compiled_in() {
        // Empty when Rune's tooling is compiled out, and then every headless test run opens a window.
        let flags: Vec<&str> = rune::tooling::flags().iter().map(|f| f.name).collect();
        for flag in ["--snap", "--tree", "--script"] {
            assert!(flags.contains(&flag), "Rune parses no {flag}: keep debug assertions on `rune` or enable `tooling`");
        }
    }

    /// The guard is only as good as its call: first in `main`, on the real arguments and Rune's own answer.
    #[test]
    fn main_runs_the_headless_guard_first() {
        let Some((_, body)) = include_str!("main.rs").split_once("\nfn main() {\n") else { panic!("main.rs has no `fn main() {{`") };
        let first = body.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("//"));
        assert_eq!(
            first,
            Some(
                "refuse_unless_headless(std::env::args().skip(1), std::env::var_os(REQUIRE_HEADLESS_ENV).is_some_and(|v| v == \"1\"), rune::is_headless());"
            ),
            "main must call the headless guard first, on std::env::args(), the harness's marker and rune::is_headless()"
        );
    }

    #[test]
    fn test_run_flags_are_seen_in_both_forms() {
        for asks in [
            &["--snap", "out.png"][..],
            &["--snap=out.png"],
            &["--tree=out.json"],
            &["--tree", "out.json"],
            &["--script", "s.json"],
            &["--script=s.json"],
            &["--trace", "t.jsonl"],
            &["--trace=t.jsonl"],
            &["--realtime"],
            &["--live"],
            &["--live=1"],
        ] {
            assert!(asks_for_test_run(args(asks)), "{asks:?}");
        }
        for plain in [
            &[][..],
            &["--snapshot-dir", "x"],
            &["--scripts"],
            &["ccm://session/x"],
            &["--trees"],
            &["--trace-all"],
            &["--lively"],
            &[ccm_ui::RELAUNCH_SESSION, "abc"],
            &[ccm_ui::RELAUNCH_WINDOWS, "[{}]"],
        ] {
            assert!(!asks_for_test_run(args(plain)), "{plain:?}");
        }
    }

    #[test]
    fn a_test_run_that_rune_does_not_see_as_headless_is_refused() {
        assert!(refusal(args(&["--tree=t.json", "--snap", "x.png"]), false, false).is_some());
        assert!(refusal(args(&["--script=s.json"]), false, false).is_some());
        assert!(refusal(args(&["--live"]), false, false).is_some(), "a live run Rune does not see as headless");
        assert_eq!(refusal(args(&["--tree=t.json", "--snap", "x.png"]), false, true), None, "a headless test run goes ahead");
        assert_eq!(refusal(args(&[]), false, false), None, "a plain launch goes ahead");
    }

    /// Under the harness's marker, a run whose flags Rune did not parse (misspelt, or a value where a flag belongs) is
    /// refused though it names no test flag, and the refusal names the marker.
    #[test]
    fn a_marked_test_run_that_rune_does_not_see_as_headless_is_refused_whatever_its_flags() {
        for malformed in [&["--snapshot", "x.png"][..], &["-snap", "x.png"], &["--Snap=x.png"], &[]] {
            let reason = refusal(args(malformed), true, false);
            assert!(reason.is_some_and(|r| r.contains(REQUIRE_HEADLESS_ENV)), "{malformed:?}: {reason:?}");
        }
        assert_eq!(refusal(args(&["--snap", "x.png"]), true, true), None, "a marked run Rune sees as headless goes ahead");
    }
}
