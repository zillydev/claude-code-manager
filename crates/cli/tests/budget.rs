//! Token budgets and targets through the installed command shape, against isolated session fixtures.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

use claude_code_manager_core::store::codex::testkit::Root;

const HUGE: [&str; 3] = ["4611686018427387904", "18446744073709551615", "1e30k"];

fn run(root: &Root, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ccm"))
        .current_dir(&root.dir)
        .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", root.dir.join("config"))
        .args(["--root", "claude", "--agy-root", "agy", "--codex-root", ".", "--cache-dir", "cache"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_budget_past_what_any_output_holds_prints_what_no_budget_prints() {
    let root = Root::of(&["commands"]);
    let commands: [&[&str]; 11] = [
        &["session", "read", "01a24c05", "--from", "1"],
        &["session", "read", "01a24c05", "--tail", "2"],
        &["session", "show", "01a24c05", "2.1"],
        &["session", "find", "01a24c05", "git"],
        &["session", "files", "01a24c05"],
        &["session", "commands", "01a24c05"],
        &["sessions", "list"],
        &["sessions", "find", "git"],
        &["sessions", "sql", "select sid from sessions"],
        &["sessions", "show", "01a24c05 2.1"],
        &["sessions", "retro"],
    ];
    for args in commands {
        let whole = run(&root, &[args, &["--budget", "none"]].concat());
        for huge in HUGE {
            assert_eq!(run(&root, &[args, &["--budget", huge]].concat()), whole, "{args:?} --budget {huge}");
        }
    }
}

#[test]
fn a_chunk_target_past_what_any_session_holds_plans_one_chunk() {
    let root = Root::of(&["commands"]);
    for huge in HUGE {
        let plan = run(&root, &["session", "chunks", "01a24c05", "--target", huge]);
        assert!(plan.starts_with("1/1 "), "--target {huge}: {plan}");
        let pack = run(&root, &["sessions", "pack", "--dir", &format!("pack-{huge}"), "--target", huge]);
        assert!(pack.contains(" · 1 chunk\n") && pack.contains("\n1/1  "), "--target {huge}: {pack}");
    }
}

#[test]
fn show_continuations_keep_trailing_context_within_the_original_range() {
    let root = Root::of(&["commands"]);
    let huge = usize::MAX.to_string();
    for (flags, expected) in [
        (&["--lines", "2-5", "--grep", "Finished", "-C", "4"][..], 2..=5),
        (&["--grep", "test", "-C", &huge][..], 1..=6),
        (&["--grep=-notfound|Finished", "-C", "4"][..], 1..=6),
    ] {
        let mut args = vec!["session", "show", "01a24c05", "2.4", "--budget", "25"];
        args.extend(flags);
        let mut page = run(&root, &args);
        let last = *expected.end();
        for number in expected {
            let mut lines = page.lines().filter(|l| l.starts_with("    "));
            assert!(lines.next().is_some_and(|l| l.starts_with(&format!("    {number}: "))), "resume output without narrowing the search range: {page}");
            assert!(lines.next().is_none(), "{page}");
            if number < last {
                let hint = page.split_once("continue: ccm ").unwrap().1.split_once(" · ").unwrap().0;
                let (prefix, quoted) = hint.split_once(" --grep='").unwrap();
                let (pattern, suffix) = quoted.rsplit_once('\'').unwrap();
                let grep = format!("--grep={}", pattern.replace("'\\''", "'"));
                let mut args: Vec<_> = prefix.split_whitespace().collect();
                args.push(&grep);
                args.extend(suffix.split_whitespace());
                args.extend(["--budget", "25"]);
                page = run(&root, &args);
            }
        }
        assert!(!page.contains("continue:"), "{page}");
    }
}
