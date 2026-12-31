//! OpenCode sessions through the `ccm` binary: one session by any of its names, and all of them beside the other CLIs'.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

use claude_code_manager_core::store::opencode::testkit::{sql, Store};
use serde_json::Value;

const PARENT: &str = "ses_d43dce4bbffedzAu3d91CrMvpX";

/// `ccm` with nothing of the user's to read: its home and environment are the store's.
fn invoke(store: &Store, vars: &[(&str, &Path)], args: &[&str]) -> Output {
    let home = store.home.state.join("home");
    Command::new(env!("CARGO_BIN_EXE_ccm"))
        .env_clear()
        .env("HOME", &home)
        .env("CLAUDE_CODE_MANAGER_CACHE_DIR", home.join("cache"))
        .envs(vars.iter().copied())
        .args(args)
        .output()
        .unwrap()
}

fn ccm(store: &Store, args: &[&str]) -> String {
    let out = invoke(store, &[("OPENCODE_DB", &store.home.db)], args);
    assert!(out.status.success(), "ccm {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_session_opens_by_its_id_a_prefix_in_any_case_and_the_path_info_prints() {
    let store = Store::of(&["subagents"]);
    let info = |session: &str| serde_json::from_str::<Value>(&ccm(&store, &["session", "info", session, "--json"])).unwrap();
    let whole = info(PARENT);
    assert_eq!((&whole["session"], &whole["provider"], &whole["turns"]), (&PARENT.into(), &"opencode".into(), &8.into()));
    let path = whole["path"].as_str().unwrap();
    assert_eq!(Path::new(path), store.home.db.join(PARENT));
    for name in ["ses_d43dce4b", "SES_D43DCE4BBFFEDZAU", path] {
        assert_eq!(info(name), whole, "{name}");
        assert!(ccm(&store, &["session", "read", name]).contains("── #7 user d2e2ed90 "), "{name}");
        let found = ccm(&store, &["session", "find", name, "finished", "--tree"]);
        assert!(found.contains("Outer finished.") && found.contains("Inner finished."), "{name}: {found}");
    }
    let child = info("ses_d43dce4b/ses_d43dce38");
    assert_eq!((&child["session"], &child["kind"]), (&"ses_d43dce38bffeL2aWYYvmDHe0FW".into(), &"subagent".into()));
}

#[test]
fn a_tree_goes_to_a_file_whole_and_to_the_terminal_within_a_budget() {
    let store = Store::of(&["subagents"]);
    let file = store.home.state.join("tree.out");
    let path = file.to_str().unwrap();
    for format in [&[][..], &["--json"]] {
        let tree = [&["session", "tree", "ses_d43dce4b"], format].concat();
        let shown = ccm(&store, &tree);
        let said = ccm(&store, &[&tree[..], &["-o", path]].concat());
        assert!(said.starts_with(&format!("wrote {path} · ")) && said.lines().count() == 1, "{said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), shown);
        assert!(shown.contains("ses_d43dce38"), "{shown}");
    }
    let json: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(json.is_object());
    let cut = ccm(&store, &["session", "tree", "ses_d43dce4b", "--budget", "1"]);
    assert!(cut.ends_with(" or add -o <file> to write all of `tree`\n"), "{cut}");
    let both = invoke(&store, &[("OPENCODE_DB", &store.home.db)], &["session", "tree", "ses_d43dce4b", "--json", "--budget", "1"]);
    let said = String::from_utf8(both.stderr).unwrap();
    assert!(!both.status.success() && both.stdout.is_empty(), "{said}");
    assert!(said.contains("--budget") && said.contains("--json"), "{said}");
}

#[test]
fn the_database_is_read_by_flag_by_variable_and_from_opencodes_own_folder() {
    let store = Store::of(&["subagents"]);
    let list = |vars: &[(&str, &Path)], flag: Option<&Path>| {
        let flag = flag.map(|path| ["--opencode-root", path.to_str().unwrap()]);
        let args: Vec<&str> = flag.iter().flatten().copied().chain(["sessions", "list", "--ids", "--provider", "opencode"]).collect();
        let out = invoke(&store, vars, &args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let (db, folder) = (store.home.db.as_path(), store.home.data.as_path());
    assert_eq!(list(&[("OPENCODE_DB", db)], None), PARENT);
    assert_eq!(list(&[], Some(db)), PARENT);
    assert_eq!(list(&[], Some(folder)), PARENT);
    assert_eq!(list(&[("XDG_DATA_HOME", folder.parent().unwrap())], None), PARENT);
    assert_eq!(list(&[], None), "", "an OpenCode that never ran has no database");
    let elsewhere = store.home.config.join("claude");
    let beside = |vars: &[(&str, &Path)]| {
        let out = invoke(&store, vars, &["--root", elsewhere.to_str().unwrap(), "sessions", "list", "--ids"]);
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    assert_eq!(beside(&[("XDG_DATA_HOME", folder.parent().unwrap())]), "", "a named root leaves the user's own sessions out");
    assert_eq!(beside(&[("OPENCODE_DB", db)]), PARENT);
}

#[test]
fn every_command_over_all_sessions_reads_opencodes_too() {
    let store = Store::of(&["subagents"]);
    let run = |args: &[&str]| ccm(&store, &[&["sessions"], args].concat());
    assert!(run(&["list"]).contains("\nses_d43dce4b  opencode  "), "{}", run(&["list"]));
    assert!(run(&["prompts", "--session", "SES_d43dce4b"]).contains("  > Delegate\n"));
    assert!(run(&["find", "Inner finished", "--tree"]).contains("\nses_d43dce4b/ses_d43dce38  opencode  "));
    assert!(run(&["show", "ses_d43dce4b 5b56b808.1"]).contains("prompt: Outer work please"));
    assert!(run(&["report", "delegation"]).contains("subagent"));
    let cache = run(&["cache"]);
    assert!(cache.contains(&format!("\nopencode  {}\n", store.home.db.display())), "{cache}");
    assert!(cache.contains("\nsessions  1 (1 opencode) · 0 failed to load\n"), "{cache}");
    let plan: Value = serde_json::from_str(&run(&["pack", "--dir", store.home.config.join("pack").to_str().unwrap(), "--json"])).unwrap();
    assert_eq!(plan["totals"]["sessions"], 1);

    store.writer.execute_batch("alter table session_v2 rename column time_busy to busy_since").unwrap();
    assert!(run(&["list"]).contains("failed to load: 1 session · list them: ccm sessions cache --errors"));
    let errors = run(&["cache", "--errors"]);
    assert_eq!(errors, format!("{0}\n  {0} is from an OpenCode this ccm can't read (no such column: s.time_busy)\n", store.home.db.display()));
    store.writer.execute_batch(&format!("alter table session_v2 rename column busy_since to time_busy; {}", sql("whole"))).unwrap();
    assert_eq!(run(&["cache", "--errors"]), "every session loaded\n");
    assert_eq!(run(&["list", "--ids"]).lines().count(), 2);
}
