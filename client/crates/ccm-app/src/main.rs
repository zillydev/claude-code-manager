//! The Claude Code Manager desktop app: the fail-closed headless guard, the chosen backend and notification
//! clicks around `ccm_ui::app`. Rune's headless flags (`--snap`, `--tree`, `--script`) render it offscreen
//! instead, with no window or notification.

#![deny(clippy::unwrap_used, clippy::expect_used)]

mod backend;
mod live;
mod platform;

/// Flags only a test or snapshot run passes, matched on the raw command line (also in `--flag=value` form),
/// so a build whose Rune parses no tooling flags still knows it was asked for a headless run.
const TEST_RUN_FLAGS: [&str; 7] =
    ["--snap", "--tree", "--script", "--realtime", backend::FAKE_FLAG, backend::SCENARIO_FLAG, backend::LIVE_FLAG];

/// Whether `args` (without the program name) ask for a test or snapshot run.
fn asks_for_test_run(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().any(|arg| {
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        TEST_RUN_FLAGS.contains(&name)
    })
}

/// Why this run must not start: it asks for a test run that Rune does not see as headless.
fn refusal(args: impl IntoIterator<Item = String>, headless: bool) -> Option<&'static str> {
    (asks_for_test_run(args) && !headless).then_some(
        "ccm-app: refusing to open a window for a test run: Rune parsed no headless flag (its tooling is compiled out; \
         keep debug assertions on `rune` or enable its `tooling` feature)",
    )
}

/// Fail closed: Rune ignores `--snap`/`--tree`/`--script` when its tooling is compiled out (rune
/// tooling/args.rs:108-110), and the run would then open a real window and Dock icon, so it exits 2 first.
fn refuse_unless_headless(args: impl IntoIterator<Item = String>, headless: bool) {
    if let Some(reason) = refusal(args, headless) {
        eprintln!("{reason}");
        std::process::exit(2);
    }
}

fn main() {
    refuse_unless_headless(std::env::args().skip(1), rune::is_headless());
    // Rune ends the process without `Drop` by default (rune quit.rs:120-131); an orderly exit drops
    // the backend after the windows' `on_quit` has stopped it.
    rune::orderly_exit();
    let backend = match backend::choose(rune::extra_args()) {
        Ok(backend) => backend,
        Err(err) => {
            eprintln!("ccm-app: {err}");
            std::process::exit(1);
        }
    };
    let app = ccm_ui::app(backend);
    // Installing the click handler installs rune-notify's delegate, which a headless run must not.
    if !rune::is_headless() {
        rune_notify::on_click(platform::on_notification_click(app.handle()));
    }
    app.run();
}

#[cfg(test)]
mod tests {
    use super::{asks_for_test_run, refusal};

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
            Some("refuse_unless_headless(std::env::args().skip(1), rune::is_headless());"),
            "main must call the headless guard first, on std::env::args() and rune::is_headless()"
        );
    }

    #[test]
    fn test_run_flags_are_seen_in_both_forms() {
        for asks in [
            &["--fake-scenario=idle"][..],
            &["--fake-scenario", "idle"],
            &["--fake-backend"],
            &["--snap", "out.png"],
            &["--snap=out.png"],
            &["--tree=out.json"],
            &["--tree", "out.json"],
            &["--script", "s.json"],
            &["--script=s.json"],
            &["--realtime"],
            &["--live-lanes"],
            &["--live-lanes=1"],
        ] {
            assert!(asks_for_test_run(args(asks)), "{asks:?}");
        }
        for plain in [&[][..], &["--snapshot-dir", "x"], &["--fake"], &["ccm://session/x"], &["--trees"], &["--live"]] {
            assert!(!asks_for_test_run(args(plain)), "{plain:?}");
        }
    }

    #[test]
    fn a_test_run_that_rune_does_not_see_as_headless_is_refused() {
        assert!(refusal(args(&["--fake-scenario=idle", "--snap", "x.png"]), false).is_some());
        assert!(refusal(args(&["--script=s.json"]), false).is_some());
        assert!(refusal(args(&["--live-lanes"]), false).is_some(), "a live run Rune does not see as headless");
        assert_eq!(refusal(args(&["--fake-scenario=idle", "--snap", "x.png"]), true), None, "a headless test run goes ahead");
        assert_eq!(refusal(args(&[]), false), None, "a plain launch goes ahead");
    }
}
