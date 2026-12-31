//! Codex CLI sessions in the store, from the six sanitized fixtures under `crates/core/testdata/codex/` read as one
//! Codex root: what each view holds for them, what stays empty, and that no usage is counted twice.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use rusqlite::types::Value as Sql;
use serde_json::Value;

use claude_code_manager_core::store::codex::index;
use claude_code_manager_core::store::codex::testkit::Root;
use claude_code_manager_core::store::opencode::testkit as opencode;
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_query::store::{self, Store};
use claude_code_manager_query::{report, sql, Scope, Sessions};

const FIXTURES: &[&str] = &["commands", "mixed", "resume", "fork", "spawn", "interrupt"];

/// The six fixtures as one Codex root, read with a cache dir inside it.
fn all() -> Root {
    Root::of(FIXTURES)
}

fn roots(root: &Root) -> Roots {
    Roots { codex: Some(root.dir.clone()), ..Roots::default() }
}

fn open(root: &Root, scope: Scope) -> Sessions {
    Sessions::open(&roots(root), &root.dir.join("cache"), scope).unwrap()
}

fn rows(s: &Sessions, q: &str) -> Vec<Vec<Sql>> {
    let mut stmt = s.conn().prepare(q).unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| (0..n).map(|i| r.get::<_, Sql>(i)).collect()).unwrap().map(Result::unwrap).collect()
}

fn one(s: &Sessions, q: &str) -> Sql {
    rows(s, q).remove(0).remove(0)
}

fn text(v: &str) -> Sql {
    Sql::Text(v.to_string())
}

#[test]
fn sessions_are_the_rollouts_no_thread_spawned_and_their_agents_are_children() {
    let root = all();
    let s = open(&root, Scope::default());
    let ids: Vec<Sql> = rows(&s, "select id from sessions order by id").into_iter().map(|mut r| r.remove(0)).collect();
    assert_eq!(ids, [
        "01a24b03-9630-7562-9a54-1889928564ad",
        "01a24c05-d534-7320-9a90-502c272b95e4",
        "01a24d62-881b-7c73-9b4a-04823550e761",
        "01a24d62-e411-7652-b8d5-f70025787fed",
        "01a24d63-5351-7683-ad12-4da816810fc5",
        "01a24d64-d5be-70a2-b87d-8118dba6ac9f",
    ].map(text));
    assert!(s.header.text(false).starts_with("6 sessions ·"), "{}", s.header.text(false));
    let child = rows(&s, "select addr, child_kind as kind, call_at, name, role, model, state, turns, calls, failed, workflow from children");
    assert_eq!(child, [vec![
        text("01a24d63/child"), text("subagent"), text("#2.1"), text("child"), Sql::Null, text("gpt-6.2-sol"), text("done"),
        Sql::Integer(2), Sql::Integer(1), Sql::Integer(0), text(""),
    ]]);
    let spawner = rows(&s, "select subagents, child_calls, child_failed, child_in_tok > 0 from sessions where sid = '01a24d63'");
    assert_eq!(spawner, [vec![Sql::Integer(1), Sql::Integer(1), Sql::Integer(0), Sql::Integer(1)]]);
    let call = rows(&s, "select tool, op, summary, result_head from calls where sid = '01a24d63' and k = 1");
    assert_eq!(call, [vec![text("spawn_agent"), text("agent"), text("child"), text("child")]]);
}

/// Codex's own running total for the thread: the last `thread_token_usage` in the rollout, as (input, output).
fn thread_total(path: &Path) -> (i64, i64) {
    let text = std::fs::read_to_string(path).unwrap();
    let last = text.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["type"] == "token_usage_record").unwrap();
    let t = &last["payload"]["thread_token_usage"];
    (t["input_tokens"].as_i64().unwrap(), t["output_tokens"].as_i64().unwrap())
}

#[test]
fn a_session_s_tokens_sum_each_response_once_so_they_meet_codex_s_thread_total_except_across_a_fork() {
    let root = all();
    let s = open(&root, Scope::default());
    for path in index(&root.dir).rollouts.into_iter().map(|r| r.path) {
        let id = path.file_stem().unwrap().to_str().unwrap();
        let id = &id[id.len() - 36..];
        let Some(row) = rows(&s, &format!("select in_tok + cache_read, out_tok, cache_write from sessions where id = '{id}'")).pop() else { continue };
        let (input, output) = thread_total(&path);
        if id.starts_with("01a24d62-e411") {
            assert!(matches!(row[0], Sql::Integer(n) if n < input), "a fork's thread total starts from its parent's");
            continue;
        }
        assert_eq!(row, [Sql::Integer(input), Sql::Integer(output), Sql::Integer(0)], "{id}");
    }
    // The contract's figures for the real 01a24c05 hold in its cut: input less cache, and cache, add up to the thread's.
    let turn_tokens = one(&s, "select sum(in_tok) + sum(cache_read) = (select in_tok + cache_read from sessions where sid = '01a24c05') from turns where sid = '01a24c05'");
    assert_eq!(turn_tokens, Sql::Integer(1));
}

#[test]
fn a_fork_names_its_parent_and_copies_nothing() {
    let root = all();
    let s = open(&root, Scope { copies: true, ..Scope::default() });
    let fork = rows(&s, "select forked_from, copied, turns, prompts from sessions where id like '01a24d62-e411%'");
    assert_eq!(fork, [vec![text("01a24d62-8"), Sql::Integer(0), Sql::Integer(2), Sql::Integer(1)]]);
    assert_eq!(one(&s, "select count(*) from turns where copy"), Sql::Integer(0));
}

#[test]
fn a_stopped_turn_is_interrupted_with_a_failed_command_and_no_reply_duration() {
    let root = all();
    let s = open(&root, Scope::default());
    let turns = rows(&s, "select turn_kind as kind, interrupted from turns where sid = '01a24d64' order by n");
    assert_eq!(turns, [vec![text("user"), Sql::Integer(0)], vec![text("assistant"), Sql::Integer(1)]]);
    let failure = rows(&s, "select tool, op, json_extract(meta, '$.exit_code'), rejected, command from commands where sid = '01a24d64'");
    assert_eq!(failure, [vec![text("exec_command"), text("shell"), Sql::Integer(-1), Sql::Integer(0), text("sleep 90")]]);
    assert_eq!(one(&s, "select count(*) from failures where sid = '01a24d64'"), Sql::Integer(1));
    assert_eq!(one(&s, "select duration_ms from replies where sid = '01a24d64'"), Sql::Null);
    let durations = rows(&s, "select duration_ms from replies where sid = '01a24d62-8' order by n");
    assert_eq!(durations, [vec![Sql::Integer(4243)], vec![Sql::Integer(2976)]], "from each task_complete");
}

#[test]
fn calls_carry_their_op_path_and_duration_and_a_turn_its_model_and_effort() {
    let root = all();
    let s = open(&root, Scope::default());
    let mixed = rows(&s, "select tool, op, path is not null from calls where sid = '01a24b03' order by n, k");
    assert_eq!(mixed, [
        ("exec_command", "shell", 0),
        ("web__run", "", 0),
        ("exec_command", "shell", 0),
        ("view_image", "read", 1),
        ("apply_patch", "edit", 1),
    ].map(|(t, o, p)| vec![text(t), if o.is_empty() { Sql::Null } else { text(o) }, Sql::Integer(p)]));
    let web = "select summary, json_extract(input, '$.query') from calls where sid = '01a24b03' and tool = 'web__run'";
    let (summary, query): (String, String) = s.conn().query_row(web, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(summary.starts_with("Search · "), "{summary}");
    assert_eq!(query, "site:learn.chatgpt.com Codex full access bypass approvals sandbox danger-full-access approval_policy never config");
    let efforts = rows(&s, "select effort from turns where sid = '01a24b03' and turn_kind = 'assistant' order by n");
    assert_eq!(efforts, [vec![Sql::Null], vec![text("xhigh")]]);
    let commands = rows(&s, "select program, is_error, duration_ms is not null, signature is not null from commands where sid = '01a24c05' order by k");
    assert_eq!(commands.len(), 4);
    assert_eq!(commands[1], [text("rg"), Sql::Integer(1), Sql::Integer(1), Sql::Integer(1)]);
    let turn = rows(&s, "select model, version, skill, source from turns join prompts using (sid, n) where sid = '01a24c05'");
    assert_eq!(turn, [vec![Sql::Null, text("0.174.0"), Sql::Null, Sql::Null]]);
    assert_eq!(one(&s, "select title from sessions where sid = '01a24c05'"), text("Review fake-code removal"));
    assert_eq!(one(&s, "select branch from sessions where sid = '01a24b03'"), Sql::Null);
}

#[test]
fn only_turn_durations_are_events_and_the_claude_only_views_hold_nothing() {
    let root = all();
    let s = open(&root, Scope::default());
    assert_eq!(rows(&s, "select distinct type from events"), [vec![text("turn_duration")]]);
    for view in ["questions", "workflows", "swarms", "board"] {
        assert_eq!(one(&s, &format!("select count(*) from {view}")), Sql::Integer(0), "{view}");
    }
    assert_eq!(one(&s, "select sum(compactions) + sum(abandoned) + sum(workflows) + sum(swarms) + sum(copied) from sessions"), Sql::Integer(0));
    for r in report::REPORTS {
        sql::query(s.conn(), r.sql, sql::TIME_LIMIT).unwrap_or_else(|e| panic!("report {}: {e}", r.name));
    }
}

#[test]
fn the_provider_scope_keeps_codex_and_names_it_in_the_error() {
    let root = all();
    let only = open(&root, Scope { provider: Some("codex".into()), ..Scope::default() });
    assert_eq!(one(&only, "select count(*) from sessions"), Sql::Integer(6));
    let none = open(&root, Scope { provider: Some("claude".into()), ..Scope::default() });
    assert_eq!(one(&none, "select count(*) from sessions"), Sql::Integer(0));
    let bad = Sessions::open(&roots(&root), &root.dir.join("cache"), Scope { provider: Some("gpt".into()), ..Scope::default() });
    assert!(bad.err().unwrap().to_string().contains("claude, agy, codex or opencode"));
}

#[test]
fn the_store_is_keyed_by_every_root_and_replaces_the_files_of_fewer() {
    let root = all();
    let cache = root.dir.join("cache");
    let path = |roots: &Roots| store::db_path(roots, &cache);
    let codex = roots(&root);
    let both = Roots { opencode: Some(opencode::home(&root.dir)), ..codex.clone() };
    assert_ne!(path(&codex), path(&Roots::default()));
    assert_ne!(path(&both), path(&codex));
    // The names an older ccm gave the store of these roots: FNV-1a over each root it knew, closed by 0xff.
    let named = |known: &[&str]| {
        let bytes = known.iter().flat_map(|root| root.bytes().chain([0xff]));
        let h = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
        cache.join(format!("sessions-{h:016x}.db"))
    };
    let dir = root.dir.canonicalize().unwrap();
    let old = [named(&["", ""]), named(&["", "", dir.to_str().unwrap()])];
    let another = named(&["/elsewhere", "", ""]);
    std::fs::create_dir_all(&cache).unwrap();
    for file in old.iter().chain([&another]) {
        std::fs::write(file, b"").unwrap();
    }
    let st = Store::open(&both, &cache).unwrap();
    assert!(!old.iter().any(|file| file.exists()), "the files of two and of three roots go on first open");
    assert!(st.path.exists() && another.exists());
}

#[test]
fn an_agent_s_agent_has_the_call_in_its_spawner_s_transcript_as_its_call_at() {
    let root = Root::of(&["spawn"]);
    root.spawn("01a24d63-694b", "01a24d63-7777-7000-8000-000000000002", "/root/child/child");
    let s = open(&root, Scope::default());
    let children = rows(&s, "select addr, parent, call_at, name, state from children order by addr");
    assert_eq!(children, [
        vec![text("01a24d63/child"), text(""), text("#2.1"), text("child"), text("done")],
        vec![text("01a24d63/child/child"), text("child"), text("#2.2"), text("child"), text("done")],
    ]);
}

#[test]
fn a_fork_whose_parent_is_gone_names_it_without_a_prefix_the_fork_shares() {
    let root = Root::of(&["fork"]);
    root.remove("01a24d62-881b");
    let s = open(&root, Scope::default());
    let fork = rows(&s, "select id, forked_from from sessions");
    assert_eq!(fork, [vec![text("01a24d62-e411-7652-b8d5-f70025787fed"), text("01a24d62-8")]], "not 01a24d62, which names the fork itself");
}

/// A real turn whose question was answered, in a root of its own so the six fixtures' counts stay theirs.
#[test]
fn an_answered_question_is_an_ask_call_with_its_question_row() {
    const RECORDED: &str = "../../client/crates/ccm-core/tests/fixtures/codex-wire/ask-question-0.175.0.rollout.jsonl";
    let root = Root::of(&[]);
    let day = root.dir.join("sessions/2026/12/10");
    std::fs::create_dir_all(&day).unwrap();
    let rollout = day.join("rollout-2026-12-10T10-14-17-01a25f72-5376-7562-b17f-584aebacf73f.jsonl");
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORDED), rollout).unwrap();
    let s = open(&root, Scope::default());
    let question = "Which language should I use for the hello-world CLI?";
    assert_eq!(rows(&s, "select tool, op, summary from calls"), [vec![text("request_user_input"), text("ask"), text(question)]]);
    assert_eq!(rows(&s, "select header, question, answer from questions"), [vec![text("Language"), text(question), text("Rust")]]);
}
