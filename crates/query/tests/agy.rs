//! Antigravity CLI sessions in the store: the same rows as Claude Code's for the same conversation, copies
//! across forks, what is a session, and a sync that keeps up with how `agy` writes.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod kit;

use std::path::Path;

use rusqlite::Connection;
use serde_json::json;
use uuid::Uuid;

use claude_code_manager_core::session::reader::Doc;
use claude_code_manager_core::store::agy::testkit::{write_summaries, Fixture, SummaryFixture};
use claude_code_manager_core::store::agy::{agy_step_uuid, fork, transcript, SessionFiles};
use claude_code_manager_query::store::{self, Store};
use claude_code_manager_query::{report, sql, Scope, Sessions};
use kit::*;

const AGY: &str = "aaaaaaaa-1111-0000-0000-000000000009";

fn agy_id() -> Uuid {
    Uuid::parse_str(AGY).unwrap()
}

/// A fixture under the root's Antigravity root, started when the Claude kit's sessions are.
fn fixture(root: &Root, id: Uuid, cwd: &str) -> Fixture {
    let mut f = Fixture::new(&root.agy(), id, cwd);
    f.start = "2026-03-01T10:00:00Z".parse().unwrap();
    f
}

fn rows(s: &Sessions, query: &str) -> Vec<Vec<String>> {
    let t = sql::query(s.conn(), query, sql::TIME_LIMIT).unwrap();
    t.rows.iter().map(|r| r.iter().map(|v| format!("{v:?}")).collect()).collect()
}

/// One conversation as Claude Code writes it: a fix with a read, a failing command and an edit; a slash command;
/// an Esc before anything came back; a command and two questions; a compaction; one more prompt.
fn claude_twin() -> Lines {
    let mut l = Lines::new("/work/app");
    l.user("a1", "fix the failing test")
        .assistant("b1", "m1", "Looking first.", &[("t1", "Read", json!({ "file_path": "/work/app/src/lib.rs" }))])
        .result("c1", "t1", "fn add(a: i32, b: i32) -> i32 { a - b }", false)
        .assistant("b2", "m2", "", &[("t2", "Bash", json!({ "command": "cd /work/app && cargo test" }))])
        .result("c2", "t2", "Exit code 101\nassertion failed: add(2, 2) == 4", true)
        .assistant("b3", "m3", "", &[("t3", "Edit", json!({ "file_path": "/work/app/src/lib.rs", "old_string": "a - b", "new_string": "a + b" }))])
        .result("c3", "t3", "The file has been updated.", false)
        .assistant("b4", "m4", "Fixed.", &[])
        .harness("a2", "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args></command-args>")
        .user("a3", "now run the whole suite")
        .harness("91", "[Request interrupted by user]")
        .user("a4", "run it again, then ask me")
        .assistant("b5", "m5", "", &[("t4", "Bash", json!({ "command": "cargo test --workspace" }))])
        .result("c4", "t4", "ok", false)
        .assistant(
            "b6",
            "m6",
            "Two things.",
            &[("t5", "AskUserQuestion", json!({ "questions": [
                { "header": "Commit", "question": "Commit now?", "options": [{ "label": "Yes" }, { "label": "No" }], "multiSelect": false },
                { "header": "Scope", "question": "Which files?", "options": [{ "label": "All" }, { "label": "Only lib.rs" }], "multiSelect": false },
            ] }))],
        )
        .result_with("c5", "t5", "Your questions have been answered.", false, json!({ "answers": { "Commit now?": "Yes", "Which files?": "Only lib.rs" } }))
        .assistant("b7", "m7", "Committed.", &[])
        .compact("d1", "This session is being continued from a previous conversation.")
        .user("a5", "anything left?")
        .assistant("b8", "m8", "Nothing left.", &[]);
    l
}

/// The same conversation as the Antigravity CLI writes it.
fn agy_twin(root: &Root, id: Uuid) -> SessionFiles {
    let mut f = fixture(root, id, "/work/app");
    f.user("fix the failing test")
        .planner("Looking first.", &[("read_file", json!({ "Path": "/work/app/src/lib.rs" }))])
        .result("fn add(a: i32, b: i32) -> i32 { a - b }")
        .planner("", &[("run_command", json!({ "CommandLine": "cd /work/app && cargo test", "WaitMsBeforeAsync": 5000 }))])
        .failed_result("assertion failed: add(2, 2) == 4")
        .planner("", &[("replace_file_content", json!({ "TargetFile": "/work/app/src/lib.rs", "TargetContent": "a - b", "ReplacementContent": "a + b" }))])
        .result("The file has been updated.")
        .planner("Fixed.", &[])
        .user("/model")
        .user("now run the whole suite")
        // Esc mid-reply: the database keeps the canceled step and the text it had, the export does not.
        .planner("", &[])
        .step(|s| {
            s.status = 6;
            s.line = None;
        })
        .user("run it again, then ask me")
        .planner("", &[("run_command", json!({ "CommandLine": "cargo test --workspace", "WaitMsBeforeAsync": 5000 }))])
        .result("ok")
        .planner(
            "Two things.",
            &[("ask_question", json!({ "questions": [
                { "question": "Commit now?", "options": ["Yes", "No"], "is_multi_select": false },
                { "question": "Which files?", "options": ["All", "Only lib.rs"], "is_multi_select": false },
            ] }))],
        )
        .result("A1: Yes\nA2: Only lib.rs")
        .planner("Committed.", &[])
        .checkpoint("The user asked for a fix, a suite run and a commit.")
        .user("anything left?")
        .planner("Nothing left.", &[]);
    f.write()
}

fn twins() -> Root {
    let root = Root::new();
    root.write(A, &claude_twin());
    agy_twin(&root, agy_id());
    root
}

fn one_provider(root: &Root, provider: &str) -> Sessions {
    root.open(Scope { provider: Some(provider.into()), ..Scope::default() })
}

#[test]
fn the_same_conversation_gives_the_same_rows_whichever_cli_recorded_it() {
    let root = twins();
    let (claude, agy) = (one_provider(&root, "claude"), one_provider(&root, "agy"));
    // tool, input, ids, cache_write, version, skill and meta are the columns allowed to differ.
    let same = [
        "select n, turn_kind as kind, interrupted from turns order by n",
        "select n, turn_kind as kind, text, after_interrupt from prompts order by n",
        "select n, trigger, turns, calls, failed from replies order by n",
        "select n, k, op, is_error, rejected, program, programs, path from calls order by n, k",
        "select n, k, q, question, options, answer, rejected from questions order by n, k, q",
        "select type, json_extract(data, '$.preTokens') is not null from events where type = 'compaction'",
        "select prompts, calls, failed, compactions, abandoned, subagents, workflows from sessions",
    ];
    for query in same {
        assert_eq!(rows(&agy, query), rows(&claude, query), "{query}");
    }
    insta::assert_snapshot!(q(&agy, "select n, turn_kind as kind, interrupted, reply_n, model, effort, calls, failed, in_tok, out_tok, cache_write, cache_read from turns order by n"), @r"
        n   kind       interrupted  reply_n  model          effort  calls  failed  in_tok  out_tok  cache_write  cache_read
        1   user       0                                            0      0
        2   assistant  0            1        gemini-4-neon  high    3      1       4016    200                   800
        3   command    0                                            0      0
        4   user       0                                            0      0
        5   interrupt  1            4                               0      0
        6   user       0                                            0      0
        7   assistant  0            6        gemini-4-neon  high    2      0       3042    150                   600
        8   recap      0            6                               0      0
        9   user       0                                            0      0
        10  assistant  0            9        gemini-4-neon  high    0      0       1019    50                    200
        ");
    insta::assert_snapshot!(q(&agy, "select sid, provider, workspace, turns, prompts, in_tok, out_tok, cache_write, cache_read, versions from sessions"), @r"
        sid         provider  workspace  turns  prompts  in_tok  out_tok  cache_write  cache_read  versions
        aaaaaaaa-1  agy       app        10     5        13077   800                   1600        []
        ");
    insta::assert_snapshot!(q(&agy, "select at, op, tool, program, duration_ms, meta from calls order by n, k"), @r"
        at                     op     tool                  program     duration_ms  meta
        aaaaaaaa-1 66a5b584.1  read   read_file                         2000
        aaaaaaaa-1 66a5b584.2  shell  run_command           cargo test  2000
        aaaaaaaa-1 66a5b584.3  edit   replace_file_content              2000
        aaaaaaaa-1 fd5e598f.1  shell  run_command           cargo test  2000
        aaaaaaaa-1 fd5e598f.2  ask    ask_question                      2000
        ");
}

#[test]
fn every_report_finds_in_the_antigravity_twin_what_it_finds_in_the_claude_one() {
    let root = twins();
    let (claude, agy) = (one_provider(&root, "claude"), one_provider(&root, "agy"));
    for r in report::REPORTS.iter().filter(|r| r.name != "hooks") {
        let count = |s: &Sessions| sql::query(s.conn(), r.sql, sql::TIME_LIMIT).unwrap().rows.len();
        if r.name == "slow" {
            assert_eq!((count(&agy), count(&claude)), (5, 0), "only Agy records reply times in these fixtures");
        } else {
            assert_eq!(count(&agy), count(&claude), "{}", r.name);
        }
    }
    let stop = |s: &Sessions| rows(s, &format!("select stop, typed_next from ({})", report::find("stops").unwrap().sql));
    assert_eq!(stop(&agy), vec![vec!["Text(\"interrupt\")".to_string(), "Text(\"run it again, then ask me\")".to_string()]]);
    assert_eq!(stop(&agy), stop(&claude));
}

#[test]
fn both_clis_answer_one_query() {
    let root = twins();
    let s = root.all();
    assert!(s.header.text(false).starts_with("2 sessions (1 claude · 1 agy) · 10 prompts"), "{}", s.header.text(false));
    insta::assert_snapshot!(q(&s, "select provider, tool, program, count(*) n, sum(is_error) failed from commands group by 1, 2, 3 order by 1, 2, 3"), @r"
        provider  tool         program     n  failed
        agy       run_command  cargo test  2  1
        claude    Bash         cargo test  2  1
        ");
    // Short ids are worked out across both CLIs, and --session finds either.
    assert_eq!(q(&s, "select sid, provider from sessions order by sid"), "sid         provider\naaaaaaaa-0  claude\naaaaaaaa-1  agy\n");
    let only = root.open(Scope { sessions: vec!["aaaaaaaa-1".into()], ..Scope::default() });
    assert_eq!(q(&only, "select provider from sessions"), "provider\nagy\n");
    let err = Sessions::open(&root.roots(), &root.cache(), Scope { provider: Some("gemini".into()), ..Scope::default() }).err().unwrap();
    assert!(err.to_string().contains("--provider must be claude, agy or codex"), "{err}");
}

/// Which turns of a session hold only steps another conversation first wrote.
fn copied_by_origin(db: &Path, id: Uuid) -> Vec<usize> {
    let (doc, loaded, steps) = Doc::from_reading(transcript::read(db).unwrap());
    let rows = &loaded.db.as_ref().unwrap().steps;
    doc.turns
        .iter()
        .zip(&steps)
        .filter(|(_, idxs)| !idxs.is_empty() && idxs.iter().all(|i| rows[i].origin.is_some_and(|(from, _)| from != id)))
        .map(|(t, _)| t.n)
        .collect()
}

#[test]
fn a_fork_holds_its_parent_turns_as_copies_and_counts_nothing_twice() {
    let root = Root::new();
    let parent = agy_id();
    let mut f = fixture(&root, parent, "/work/app");
    f.user("plan it")
        .planner(&format!("Wrote brain/{parent}/plan.md."), &[("write_file", json!({ "Path": format!("/h/brain/{parent}/plan.md"), "Content": "x" }))])
        .result("ok")
        .planner("The plan is in place.", &[])
        .user("now build it")
        .planner("", &[("run_command", json!({ "CommandLine": "make" }))])
        .result("built")
        .planner("Built.", &[]);
    let files = f.write();
    std::fs::remove_file(files.presence_lock()).unwrap();
    // Cut at the end of the first reply, and inside the second, after its command's result.
    let at_end = fork::fork(&files.db, agy_step_uuid(parent, 3)).unwrap();
    let inside = fork::fork(&files.db, agy_step_uuid(parent, 6)).unwrap();

    let s = root.open(Scope { copies: true, ..Scope::default() });
    for fork in [&at_end, &inside] {
        let id = Uuid::parse_str(&fork.new_session_id).unwrap();
        let copies: Vec<usize> = rows(&s, &format!("select t.n from turns t join sessions x on x.sid = t.sid where x.id = '{id}' and t.copy order by t.n"))
            .into_iter()
            .map(|r| r[0].trim_start_matches("Integer(").trim_end_matches(')').parse().unwrap())
            .collect();
        assert_eq!(copies, copied_by_origin(Path::new(&fork.new_path), id), "fork {id}");
        let from = rows(&s, &format!("select forked_from from sessions where id = '{id}'"));
        assert_eq!(from, vec![vec!["Text(\"aaaaaaaa\")".to_string()]]);
    }
    // The fork's prose names its own brain/ path, and its turns are copies all the same.
    assert_eq!(copied_by_origin(Path::new(&at_end.new_path), Uuid::parse_str(&at_end.new_session_id).unwrap()), vec![1, 2]);
    // Counted once: the parent's 2 prompts and 2 calls, and only what each fork added of its own.
    let s = root.all();
    assert_eq!((one(&s, "select count(*) from prompts"), one(&s, "select count(*) from calls")), (2, 2));
}

#[test]
fn the_same_notice_in_the_same_second_is_no_copy() {
    let root = Root::new();
    let notice = "[Notice] All your subagents and background tasks have been stopped because the server restarted.";
    for (i, id) in [Uuid::new_v4(), Uuid::new_v4()].into_iter().enumerate() {
        let mut f = fixture(&root, id, "/work/app");
        f.start += chrono::Duration::milliseconds(3 * i as i64);
        f.user(&format!("session {i}")).planner("hello", &[]).system(notice);
        f.write();
    }
    let s = root.all();
    assert_eq!(one(&s, "select count(*) from turns where copy"), 0);
    assert_eq!(one(&s, "select count(*) from turns where turn_kind = 'system'"), 2);
}

#[test]
fn only_cli_sessions_are_rows_and_a_subagent_counts_toward_its_spawner() {
    let root = Root::new();
    let (cli, desktop, child, empty) = (agy_id(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let spawner = fixture(&root, cli, "/work/app").user("look around").planner("Asked a subagent.", &[]).write();
    std::fs::create_dir_all(spawner.subagents_dir()).unwrap();
    std::fs::write(spawner.subagents_dir().join(format!("{child}.json")), json!({ "conversationId": child.to_string() }).to_string()).unwrap();
    fixture(&root, child, "/work/app").system("[Message] sender=parent content=go").planner("done", &[]).write();
    fixture(&root, desktop, "/work/app").user("from the desktop app").write();
    fixture(&root, empty, "/work/app").write();
    write_summaries(
        &root.agy(),
        &[
            SummaryFixture { id: cli, title: "Looking Around", ..Default::default() },
            SummaryFixture { id: desktop, app_data_dir: "antigravity", ..Default::default() },
        ],
    );
    let s = root.all();
    let stored = rows(&s, "select id from s_sessions order by id");
    let mut want = vec![vec![format!("Text(\"{cli}\")")], vec![format!("Text(\"{empty}\")")]];
    want.sort();
    assert_eq!(stored, want, "the desktop import and the subagent are not rows; the session with no steps is");
    assert_eq!(q(&s, "select title, subagents from sessions"), "title           subagents\nLooking Around  1\n", "the empty one is in no scope");
    assert!(s.header.text(false).contains("children: 1 agent, 0 workflow runs in the children and workflows views"), "{}", s.header.text(false));
    let short = &child.to_string()[..8];
    assert_eq!(
        q(&s, "select addr, child_kind as kind, parent, call_at, turns, calls, failed, out_tok from children"),
        format!("addr               kind      parent  call_at  turns  calls  failed  out_tok\naaaaaaaa/{short}  subagent                   2      0      0       50\n"),
        "the subagent's row is read from its own database"
    );
}

#[test]
fn a_session_that_cannot_be_read_keeps_an_error_row() {
    let root = Root::new();
    agy_twin(&root, agy_id());
    let broken = fixture(&root, Uuid::new_v4(), "/work/app").user("hello").write();
    std::fs::write(&broken.db, "SQLite format 3\0 cut short").unwrap();
    std::fs::remove_file(broken.transcript()).unwrap();
    let s = root.all();
    assert_eq!(s.header.sessions, 1);
    assert_eq!(s.header.unreadable, 1);
    let info = Store::open(&root.roots(), &root.cache()).unwrap().info().unwrap();
    assert_eq!(info.errors.len(), 1);
    assert!(info.errors[0].0.ends_with(".db"), "{:?}", info.errors);
}

#[test]
fn the_store_the_first_version_kept_for_the_claude_root_goes() {
    let root = twins();
    let canonical = root.dir.canonicalize().unwrap();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in canonical.to_string_lossy().bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    std::fs::create_dir_all(root.cache()).unwrap();
    let old = root.cache().join(format!("sessions-{h:016x}.db"));
    Connection::open(&old).unwrap().execute_batch("create table s_sessions(x); pragma user_version = 1;").unwrap();
    let other = root.cache().join("sessions-0000000000000001.db");
    Connection::open(&other).unwrap().execute_batch("create table t(x); pragma user_version = 1;").unwrap();
    drop(root.all());
    assert!(!old.exists(), "the first version's store for this root is removed");
    assert!(other.exists(), "another root's store is not this one's to remove");
    assert!(store::db_path(&root.roots(), &root.cache()).exists());
}

/// Sync, then check it matches a store built from nothing and that a second sync reads nothing.
fn synced_matches_a_rebuild(root: &Root, store: &mut Store, step: &str) {
    store.sync().unwrap();
    let mut fresh = Store::open(&root.roots(), &root.dir.join(format!("fresh-{step}"))).unwrap();
    fresh.sync().unwrap();
    assert_eq!(dump(&store.conn), dump(&fresh.conn), "{step}");
    assert_eq!(store.sync().unwrap(), store::Synced::default(), "{step}: a second sync reads nothing");
}

#[test]
fn a_sync_keeps_up_with_how_agy_writes() {
    let root = Root::new();
    let id = agy_id();
    let mut f = fixture(&root, id, "/work/app");
    f.user("build it").planner("", &[("run_command", json!({ "CommandLine": "make", "WaitMsBeforeAsync": 500 }))]).result("Command is running in the background.");
    f.line(|l| l["status"] = json!("RUNNING"));
    f.step(|s| s.status = 2);
    let files = f.write();
    let mut store = Store::open(&root.roots(), &root.cache()).unwrap();
    synced_matches_a_rebuild(&root, &mut store, "first");

    // agy writes through the WAL: the database file itself does not change while a session runs.
    let writer = Connection::open(&files.db).unwrap();
    writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    let db_before = std::fs::metadata(&files.db).unwrap().len();
    // The backgrounded command settles in place: its row changes, and no step or export line is added.
    writer.execute("update steps set status = 3 where idx = 2", []).unwrap();
    std::fs::create_dir_all(files.step_output(2).parent().unwrap()).unwrap();
    std::fs::write(files.step_output(2), "Created At: x\nCompleted At: y\nmake: done\n").unwrap();
    assert_eq!(std::fs::metadata(&files.db).unwrap().len(), db_before, "the change is in the WAL alone");
    synced_matches_a_rebuild(&root, &mut store, "settled");
    assert_eq!(one(&root.all(), "select count(*) from calls where result_head like 'make: done%'"), 1);
    drop(writer);

    // A new session, its fork, a title from an annotation, a title from the summaries database, a deletion.
    let other = Uuid::new_v4();
    let o = fixture(&root, other, "/work/site").user("hello").planner("hi", &[]).user("again").planner("hi again", &[]).write();
    std::fs::remove_file(o.presence_lock()).unwrap();
    synced_matches_a_rebuild(&root, &mut store, "new");
    let forked = fork::fork(&o.db, agy_step_uuid(other, 1)).unwrap();
    synced_matches_a_rebuild(&root, &mut store, "fork");
    std::fs::create_dir_all(o.annotation().parent().unwrap()).unwrap();
    std::fs::write(o.annotation(), "title: \"Greetings\"\n").unwrap();
    synced_matches_a_rebuild(&root, &mut store, "annotation");
    write_summaries(&root.agy(), &[SummaryFixture { id, title: "Build It", ..Default::default() }]);
    synced_matches_a_rebuild(&root, &mut store, "summary title");
    assert_eq!(q(&root.open(Scope { sessions: vec![AGY.into()], ..Scope::default() }), "select title from sessions"), "title\nBuild It\n");
    std::fs::remove_file(&forked.new_path).unwrap();
    synced_matches_a_rebuild(&root, &mut store, "deleted");
}

/// What the probes recorded `agy` 1.5.16 writing: a declined command, a command gone to the background, a subagent's
/// report, hooks, and a prompt sent into a reply under way.
#[test]
fn what_agy_writes_for_declines_background_work_hooks_and_injected_prompts() {
    let root = Root::new();
    let mut f = fixture(&root, agy_id(), "/work/app");
    f.hook_injection("SessionStart", "HOOK-SESSIONSTART: hello")
        .user("run the shell command: ls")
        .planner("", &[("run_command", json!({ "CommandLine": "ls", "WaitMsBeforeAsync": 500 }))])
        .declined_result("ls")
        .user("no thanks, just say hi instead")
        .planner("hi", &[])
        .user("run whoami")
        .planner("", &[("run_command", json!({ "CommandLine": "whoami" }))])
        .failed_result("tool call denied by pre-tool hook: HOOK-DENY: whoami is blocked by policy")
        .planner("The hook blocked it.", &[])
        .user("sleep, then ask a subagent the date")
        .planner("", &[("run_command", json!({ "CommandLine": "sleep 20; echo done", "WaitMsBeforeAsync": 1000 }))])
        .result("Tool is running as a background task with task id: x/task-14\nTask Description: sleep 20; echo done")
        .line(|l| l["status"] = json!("RUNNING"))
        .step(|s| s.status = 2)
        .planner("", &[("invoke_subagent", json!({ "Prompt": "tell me the date", "Role": "Date Checker", "TypeName": "self" }))])
        .result("Created the following subagent:\n{ \"conversationId\": \"b907a51f-4665-4103-8df3-f26cca27ea10\" }")
        .planner("Started both.", &[])
        .user("say banana")
        .step(|s| s.injected = true)
        .planner("banana", &[]);
    let sender = "b907a51f-4665-4103-8df3-f26cca27ea10";
    f.notice(sender, "Today's date is Wed Nov 25.").planner("It is Wed Nov 25.", &[]);
    f.write();

    let s = root.all();
    insta::assert_snapshot!(q(&s, "select at, op, is_error, rejected, meta, signature from calls order by n, k"), @r#"
        at                   op     is_error  rejected  meta                                                signature
        aaaaaaaa 3460c6fe.1  shell  1         1
        aaaaaaaa 8eba0ce2.1  shell  1         0                                                             Encountered error in step execution: tool call denied by pre-tool hook: HOOK-DE…
        aaaaaaaa f1938fe6.1  shell  0         0         {"isAsync":true}
        aaaaaaaa f1938fe6.2  agent  0         0         {"agentId":"b907a51f-4665-4103-8df3-f26cca27ea10"}
"#);
    insta::assert_snapshot!(q(&s, "select n, turn_kind as kind, interrupted from turns where turn_kind <> 'assistant' or interrupted order by n"), @r"
        n   kind       interrupted
        1   system     0
        2   user       0
        3   assistant  1
        4   user       0
        6   user       0
        8   user       0
        10  user       0
        12  task       0
");
    insta::assert_snapshot!(q(&s, "select n, source, after_interrupt, text from prompts order by n"), @r"
        n   source  after_interrupt  text
        2   typed   0                run the shell command: ls
        4   typed   1                no thanks, just say hi instead
        6   typed   0                run whoami
        8   typed   0                sleep, then ask a subagent the date
        10  queued  0                say banana
");
    insta::assert_snapshot!(q(&s, "select n, trigger, duration_ms is not null as timed from replies order by n"), @r"
        n   trigger  timed
        2   prompt   1
        4   prompt   1
        6   prompt   1
        8   prompt   1
        10  prompt   1
        12  task     1
");
    let hooks = report::find("hooks").unwrap().sql;
    insta::assert_snapshot!(q(&s, &format!("select hook, event, blocked, errors, runs from ({hooks})")), @r"
        hook  event         blocked  errors  runs
              PreToolUse    1        0       0
              SessionStart  0        0       1
");
    let stops = report::find("stops").unwrap().sql;
    insta::assert_snapshot!(q(&s, &format!("select stop, running, typed_next from ({stops})")), @r"
        stop      running         typed_next
        declined  run_command ls  no thanks, just say hi instead
");
}

#[test]
fn shell_exit_is_independent_of_tool_status_and_printed_output() {
    let root = Root::new();
    let mut f = fixture(&root, agy_id(), "/work/app");
    f.user("check the output");
    for text in [
        "Command exited with code 1.\n\nCommand output:\nError: no such column: command",
        "Duration: 36s\nCommand exited with code 2.\n\nCommand output:\nfailed",
        "Command exited with code 0.\n\nCommand output:\nCommand exited with code 1.",
        "ordinary output\nCommand exited with code 3.",
        "Tool is running as a background task with task id: x/task-10",
        "The tool's output was truncated due to being too long. You can find the full output in a file at file:///out.\n\nHere is a preview with the middle of the output truncated:\nCreated At: x\nCompleted At: y\nCommand exited with code 4.\n\nCommand output:\nerr",
    ] {
        f.planner("", &[("run_command", json!({"CommandLine":"ccm sessions sql"}))]).result(text);
    }
    f.planner("", &[("read_file", json!({"Path":"/work/app/doc"}))]).result("Command exited with code 5.").write();
    let s = root.all();
    assert_eq!(one(&s, "select count(*) from failures"), 3, "count only the Agy shell envelope and never a matching line inside output");
    assert_eq!(one(&s, "select failed from sessions"), 3);
    assert_eq!(one(&s, "select sum(failed) from replies"), 3);
    assert_eq!(one(&s, "select count(*) from commands where exit_code is null"), 2);
    assert_eq!(one(&s, "select count(*) from commands where exit_code = 0 and is_error = 0"), 1);
    assert_eq!(one(&s, "select sum(exit_code) from failures where tool_failed = 0 and rejected = 0"), 7);
}

#[test]
fn a_compaction_keeps_the_last_measured_context_through_a_zero_usage_step() {
    let root = Root::new();
    let mut f = fixture(&root, agy_id(), "/work/app");
    f.user("long task");
    // The testkit's planner reports `1000 + step index` input and 200 cache-read tokens.
    let measured = 1000 + f.next() + 200;
    f.planner("Measured.", &[]);
    f.planner("", &[]).line(|l| {
        l["input_tokens"] = json!(0);
        l["cache_read_tokens"] = json!(0);
    });
    f.checkpoint("The user asked for a long task.").planner("Resumed.", &[]).write();
    let s = root.all();
    assert_eq!(
        one(&s, "select json_extract(data, '$.preTokens') from events where type = 'compaction'"),
        measured as i64,
        "a planner step agy is still writing reads 0 usage: guard the context fold with `> 0` so it keeps the last measured size"
    );
}
