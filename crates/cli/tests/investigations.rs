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
    assert!(run(&root, &["retro", "--workers"]).contains("ccm sessions report failures --workers"));

    let hits = |extra: &[&str]| records(&run(&root, &[&["find", ".", "--tree", "--jsonl"], extra].concat()));
    let documents = hits(&[]);
    assert_eq!(documents.len(), 2, "the owner and its worker: {documents:?}");
    assert!(documents.iter().all(|d| d["id"] == owner.as_str()), "a selection from a tree search names owners");
    assert_eq!(run(&root, &["find", ".", "--tree", "--ids"]).trim(), owner);
    assert_eq!(hits(&["--workers"]).len(), 3, "a worker in scope is not searched again under its owner");

    record(serde_json::json!({(owner.as_str()): "ffffffff", (worker.as_str()): "ffffffff", (orphan.as_str()): "ffffffff"}));
    let text = run(&root, &["list", "--provider", "codex"]);
    assert!(text.starts_with("0 sessions ·") && text.contains("top-level views skip 3 spawned workers · include them: --workers\n"), "{text}");
    std::fs::write(root.dir.join("config/spawn-parents.json"), "{").unwrap();
    assert_eq!(run(&root, &["list", "--ids"]).lines().count(), 3, "an unreadable record leaves every session listed");
}
