//! Agent investigations through the installed command shape, against isolated session fixtures.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::{Command, Output};

use claude_code_manager_core::store::codex::testkit::Root;
use serde_json::Value;

fn invoke(root: &Root, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ccm"))
        .current_dir(&root.dir)
        .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", root.dir.join("config"))
        .args(["--root", "claude", "--agy-root", "agy", "--codex-root", ".", "--cache-dir", "cache", "sessions"])
        .args(args)
        .output()
        .unwrap()
}

fn run(root: &Root, args: &[&str]) -> String {
    let out = invoke(root, args);
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn records(s: &str) -> Vec<Value> {
    s.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn a_selection_keeps_the_same_ids_through_discovery_analysis_and_packing() {
    let root = Root::of(&["commands", "resume", "mixed"]);
    let page = run(&root, &["list", "--budget", "40", "--limit", "1"]);
    let cursor = page.split("--after ").nth(1).unwrap().split_whitespace().next().unwrap();
    assert!(page.contains("--limit 1 --budget 40 --after"), "{page}");
    let full = records(&run(&root, &["list", "--jsonl"]));
    let first = run(&root, &["list", "--ids", "--limit", "1"]);
    let second = run(&root, &["list", "--ids", "--after", first.trim(), "--limit", "1"]);
    assert_eq!(second.trim(), full[1]["id"], "the last emitted ID must be a valid cursor");
    let next: Value = serde_json::from_str(&run(&root, &["list", "--after", cursor, "--json"])).unwrap();
    assert_eq!(next[0], full[1], "a JSON continuation must skip the text page");
    let pattern = "Review git diff main in worktrees/slice";
    let search = records(&run(&root, &["find", pattern, "--conversation", "--role", "user", "--jsonl", "--context", "1"]));
    assert_eq!(search.len(), 1, "{search:?}");
    assert!(search[0]["hits"][0]["text"].as_str().unwrap().starts_with("user "));
    let ids = run(&root, &["find", pattern, "--conversation", "--role", "user", "--ids", "--sort", "recent"]);
    assert_eq!(ids.trim(), search[0]["id"]);
    std::fs::write(root.dir.join("selected"), &ids).unwrap();
    for cmd in ["prompts", "compare", "list"] {
        let rows = records(&run(&root, &[cmd, "--session-file", "selected", "--jsonl"]));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["sid"], "01a24c05");
    }
    let plan: Value = serde_json::from_str(&run(&root, &["pack", "--session-file", "selected", "--dir", "pack", "--json"])).unwrap();
    assert_eq!(plan["scope"]["sessions"][0], ids.trim());
    assert!(run(&root, &["list", "--session-file", "selected", "--exclude-session", "01a24c05", "--ids"]).is_empty());
    std::fs::write(root.dir.join("selected"), "\n").unwrap();
    assert!(!invoke(&root, &["list", "--session-file", "selected"]).status.success(), "empty selections must never expand to every session");
}

#[test]
fn analytics_explain_columns_and_keep_durations_and_evidence_machine_readable() {
    let root = Root::of(&["commands", "interrupt", "spawn"]);
    let error = |args: &[&str]| {
        let out = invoke(&root, args);
        assert!(!out.status.success());
        String::from_utf8(out.stderr).unwrap()
    };
    assert!(error(&["sql", "select command from calls"]).contains("commands.command"));
    let bounded = run(&root, &["sql", "--limit", "2", "--jsonl", "select 1 as i union all select 2 union all select json('bad')"]);
    assert_eq!(records(&bounded).len(), 2, "stop stepping the query at the requested row count");
    assert!(error(&["sql", "--json", "select 1 n,2 n"]).contains("Use AS"));
    assert!(run(&root, &["schema", "commands", "replies"]).contains("exit_code"));
    let pct = records(&run(&root, &["sql", "--jsonl", "with x(a) as (values (1),(3),(null)) select percentile(a,50) med, percentile(a,95) p95 from x"]));
    assert_eq!(pct[0]["med"], 2.0);
    assert_eq!(pct[0]["p95"], 2.9);
    assert!(error(&["sql", "select percentile(1,101)"]).contains("percentile"));
    let commands = records(&run(&root, &["report", "commands", "--by", "provider", "--jsonl"]));
    assert_eq!(commands[0]["provider"], "codex");
    assert!(commands[0]["timed"].as_i64().unwrap() > 0);
    assert!(run(&root, &["report", "commands", "--program", "nonexistent", "--jsonl"]).is_empty());
    let retro = records(&run(&root, &["retro", "--jsonl", "--limit", "1"]));
    assert!(retro.iter().all(|r| r["rows"].as_array().unwrap().len() <= 1));
    assert!(retro.iter().any(|r| r["section"] == "delegation" && r["total"] != 0));
    assert!(run(&root, &["retro", "--budget", "1500"]).contains("report failures"));
}

#[test]
fn batch_citations_include_only_verified_addresses() {
    let root = Root::of(&["commands"]);
    let dir = root.dir.join("readers");
    std::fs::create_dir(&dir).unwrap();
    let prompt = records(&run(&root, &["prompts", "--jsonl"])).remove(0);
    let at = prompt["at"].as_str().unwrap();
    let valid = serde_json::json!({"addr":at,"quote":prompt["text"]});
    std::fs::write(dir.join("a.jsonl"), format!("{valid}\n\ninvalid\n")).unwrap();
    std::fs::write(dir.join("b.jsonl"), r#"{"addr":"01a24c05 #1","quote":"nonexistent evidence"}"#).unwrap();
    let summary: Value = serde_json::from_str(&run(&root, &["check", "--dir", "readers", "--json", "--verified", "verified.jsonl"])).unwrap();
    assert_eq!(summary["verified"], 1);
    assert_eq!(summary["quotes"], 3);
    assert_eq!(summary["files"][1]["missing"], 1);
    assert_eq!(records(&std::fs::read_to_string(root.dir.join("verified.jsonl")).unwrap()), [valid]);
    let show = records(&run(&root, &["show", at, "01a24c05 2.1", "--jsonl"]));
    assert_eq!(show.len(), 2);
    assert!(show[0]["text"].as_str().unwrap().contains("Review git diff main"));
}

#[test]
fn spawned_workers_are_read_from_the_config_dir_and_fold_into_their_owner() {
    let root = Root::of(&["commands", "resume", "mixed"]);
    let ids: Vec<String> = run(&root, &["list", "--ids"]).lines().map(str::to_string).collect();
    let [owner, worker, orphan] = ids.as_slice() else { panic!("{ids:?}") };
    std::fs::create_dir_all(root.dir.join("config")).unwrap();
    let record = |parents: Value| {
        let doc = serde_json::json!({"version": 1, "parents": parents});
        std::fs::write(root.dir.join("config/spawn-parents.json"), doc.to_string()).unwrap();
    };
    record(serde_json::json!({(worker.as_str()): owner, (orphan.as_str()): "ffffffff-0000-0000-0000-000000000000"}));

    let listed = records(&run(&root, &["list", "--jsonl"]));
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((&listed[0]["id"], &listed[0]["workers"], &listed[0]["spawned_by"]), (&Value::from(owner.as_str()), &Value::from(1), &Value::Null));
    let all = records(&run(&root, &["list", "--workers", "--jsonl"]));
    assert_eq!(all.len(), 3);
    let row = |id: &str| all.iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(row(worker)["spawned_by"], listed[0]["sid"]);
    assert_eq!(row(orphan)["spawn_root"], "ffffffff", "a parent no longer on disk is still named");

    std::fs::write(root.dir.join("selected"), worker).unwrap();
    for cmd in [vec!["list", "--session-file", "selected", "--ids"], vec!["list", "--session", worker, "--ids"]] {
        assert_eq!(run(&root, &cmd).trim(), worker, "a worker named outright needs no --workers");
    }
    let rows = |cmd: &str, extra: &[&str]| {
        records(&run(&root, &[&[cmd, "--jsonl"], extra].concat())).iter().map(|r| r["sid"].clone()).collect::<std::collections::HashSet<_>>().len()
    };
    for cmd in ["prompts", "compare"] {
        assert_eq!((rows(cmd, &[]), rows(cmd, &["--workers"])), (1, 3), "{cmd}");
    }
    let pack = |extra: &[&str]| -> Value {
        serde_json::from_str(&run(&root, &[&["pack", "--view", "prompts", "--dir", "pack", "--json"], extra].concat())).unwrap()
    };
    let plan = pack(&[]);
    assert_eq!((&plan["totals"]["sessions"], &plan["totals"]["not_read"]["spawned_workers"]), (&Value::from(1), &Value::from(2)));
    assert_eq!((&pack(&["--workers"])["totals"]["sessions"], &pack(&["--workers"])["scope"]["workers"]), (&Value::from(3), &Value::from(true)));
    let retro = records(&run(&root, &["retro", "--jsonl"]));
    let delegated = retro.iter().find(|r| r["section"] == "delegation").unwrap();
    assert_eq!(delegated["rows"][0]["child_kind"], "spawned_worker");
    assert!(run(&root, &["retro", "--workers"]).contains(" --cache-dir cache sessions report failures --workers"));

    let hits = |extra: &[&str]| records(&run(&root, &[&["find", ".", "--tree", "--jsonl"], extra].concat()));
    let documents = hits(&[]);
    assert_eq!(documents.len(), 2, "the owner and its worker: {documents:?}");
    assert!(documents.iter().all(|d| d["id"] == owner.as_str()), "a selection from a tree search names owners");
    assert_eq!(run(&root, &["find", ".", "--tree", "--ids"]).trim(), owner);
    assert_eq!(hits(&["--workers"]).len(), 3, "a worker in scope is not searched again under its owner");

    let coverage = |args: &[&str]| -> Vec<String> {
        run(&root, args).lines().filter(|l| ["not searched", "top-level", "Time filters"].iter().any(|s| l.starts_with(s))).map(str::to_string).collect()
    };
    let failures = coverage(&["report", "failures", "--tree"]);
    assert_eq!(failures, coverage(&["find", ".", "--tree"]), "both trees read the same documents");
    assert!(failures.contains(&"not searched: 1 spawned worker whose owner is outside the scope · include them: --workers".to_string()), "{failures:?}");
    assert_eq!(coverage(&["report", "failures"]), ["top-level views skip 2 spawned workers · include them: --workers"]);

    record(serde_json::json!({(owner.as_str()): "ffffffff", (worker.as_str()): "ffffffff", (orphan.as_str()): "ffffffff"}));
    let text = run(&root, &["list", "--provider", "codex"]);
    assert!(text.starts_with("0 sessions ·") && text.contains("top-level views skip 3 spawned workers · include them: --workers\n"), "{text}");
    std::fs::write(root.dir.join("config/spawn-parents.json"), "{").unwrap();
    assert_eq!(run(&root, &["list", "--ids"]).lines().count(), 3, "an unreadable record leaves every session listed");
}

/// `line` run by a shell in the fixture's folder, as someone who copied it would.
fn sh(root: &Root, line: &str) -> String {
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_ccm")).parent().unwrap();
    let path = std::env::join_paths([bin.into(), "/usr/bin".into(), std::path::PathBuf::from("/bin")]).unwrap();
    let out = Command::new("/bin/sh")
        .args(["-c", line])
        .current_dir(&root.dir)
        .env_clear()
        .env("HOME", &root.dir)
        .env("PATH", &path)
        .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", root.dir.join("config"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{line}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// The command a cut page says continues it.
fn continuation(page: &str) -> &str {
    page.split_once("continue: ").unwrap().1.split_once(" · or ").unwrap().0
}

#[test]
fn a_printed_command_reads_the_store_the_page_came_from() {
    let root = Root::of(&["commands", "resume", "mixed"]);
    std::os::unix::fs::symlink(&root.dir, root.dir.join("my codex")).unwrap();
    let flags = ["--codex-root", "my codex", "--cache-dir", "it's a cache"];
    let sh = |line: &str| sh(&root, line);
    let ccm = |args: &str| sh(&format!("ccm {} '{}' {} \"{}\" sessions {args}", flags[0], flags[1], flags[2], flags[3]));
    let typed = r"ccm --codex-root 'my codex' --cache-dir 'it'\''s a cache' sessions ";
    for args in ["list --limit 1", "find . --tree --limit 1", "prompts --limit 1"] {
        let page = ccm(args);
        let next = continuation(&page);
        assert!(next.starts_with(typed), "{args}: {next}");
        let rest = sh(next);
        assert!(!rest.is_empty() && rest != page, "{args}: {rest}");
    }
    let found = ccm("find . --max 1");
    let more = found.split_once("more in that session: ").unwrap().1.lines().next().unwrap();
    assert!(more.starts_with("ccm --codex-root 'my codex' session find "), "a session's commands take no store: {more}");
    assert!(!sh(more).is_empty());
    let menu = ccm("report");
    assert!(menu.contains(&format!("run one: {typed}report <name>")), "{menu}");
    let retro = ccm("retro --jsonl");
    let section = records(&retro).remove(0);
    let more = section["more"].as_str().unwrap();
    assert!(more.starts_with(typed), "{more}");
    assert!(!sh(more).is_empty());
    let shown = ccm("show '01a24c05 2.4' --budget 10");
    assert!(shown.contains("ccm --codex-root 'my codex' session show 01a24c05"), "{shown}");
    ccm("pack --view read --dir packed");
    let packed = std::fs::read_to_string(root.dir.join("packed/chunk-01.txt")).unwrap();
    assert!(!packed.contains("ccm session "), "{packed}");
}

#[test]
fn a_printed_command_keeps_values_that_hold_spaces_or_open_with_a_hyphen() {
    let root = Root::of(&["commands", "resume", "mixed"]);
    let ccm = "ccm --codex-root . --cache-dir=-cache sessions";
    for args in [
        "list --limit 1",
        "prompts --grep=-?. --limit 1",
        "find . --in 'prose, calls' --max 1 --limit 1",
        "find --max 1 --limit 1 -- '-|.'",
        "find --tree --max 1 --limit 1 --budget 2k -- '-|e'",
    ] {
        let page = sh(&root, &format!("{ccm} {args}"));
        let next = continuation(&page);
        let rest = sh(&root, next);
        assert!(!rest.is_empty() && rest != page, "{next}: {rest}");
        for more in page.lines().filter_map(|l| l.split_once("more in that session: ")) {
            assert!(!sh(&root, more.1).is_empty(), "{}", more.1);
        }
    }
}

#[test]
fn a_tree_selection_resumes_after_an_owner_whose_first_match_is_its_worker_s() {
    let root = Root::of(&["commands", "resume", "mixed"]);
    let id = |prefix: &str| {
        let rollout = root.rollout(prefix);
        rollout.file_stem().unwrap().to_str().unwrap()["rollout-2026-12-06T21-13-00-".len()..].to_string()
    };
    let (owner, worker, other) = (id("01a24c05"), id("01a24d62"), id("01a24b03"));
    std::fs::create_dir_all(root.dir.join("config")).unwrap();
    let doc = serde_json::json!({"version": 1, "parents": {(worker.as_str()): owner}});
    std::fs::write(root.dir.join("config/spawn-parents.json"), doc.to_string()).unwrap();

    let find = |extra: &[&str]| run(&root, &[&["find", "echo alpha|bypasses", "--tree", "--sort", "recent", "--ids"], extra].concat());
    assert_eq!(find(&[]), format!("{owner}\n{other}\n"), "only the worker of the first matches");
    for cursor in [&owner[..8], &owner] {
        assert_eq!(find(&["--after", cursor]), format!("{other}\n"), "--after {cursor}");
    }
}
