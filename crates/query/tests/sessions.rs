#![allow(clippy::unwrap_used, clippy::expect_used)]

mod kit;

use std::collections::BTreeSet;
use std::time::Duration;

use proptest::prelude::*;
use rusqlite::Connection;
use serde_json::json;

use claude_code_manager_core::session::reader::find as reader_find;
use claude_code_manager_core::store::agy::testkit::Fixture;
use claude_code_manager_core::store::agy::{agy_step_uuid, fork};
use claude_code_manager_core::store::opencode::testkit::{done, Talk};
use claude_code_manager_query::out::{self, Entry, Zone};
use claude_code_manager_query::store::{self, Store};
use claude_code_manager_query::{check, find, list, pack, prompts, report, rows, sql, Scope, Sessions};
use kit::*;

fn with_copies() -> Scope {
    Scope { copies: true, ..Scope::default() }
}

fn fnv(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[test]
fn the_rows_stored_from_the_fixture_are_pinned_to_the_store_version() {
    let (mixed, family) = (mixed_corpus(), family_corpus());
    let hash = fnv(&format!("{}{}{}", store::SCHEMA, dump(mixed.all().conn()), dump(family.all().conn())));
    assert_eq!(
        hash,
        store::ROWS_HASH,
        "what the store holds for the fixture changed: raise store::VERSION, so stores written before are rebuilt, and set ROWS_HASH to {hash}"
    );
}

#[test]
fn turns_calls_and_replies_of_the_fixture() {
    let root = corpus();
    let s = root.open(with_copies());
    insta::assert_snapshot!(q(&s, "select sid, workspace, title, turns, copied, prompts, calls, failed, compactions, in_tok, out_tok, forked_from from sessions order by sid"), @r"
        sid       workspace  title                                                 turns  copied  prompts  calls  failed  compactions  in_tok  out_tok  forked_from
        aaaaaaaa  app        run the whole suite first, then ask me how to commit  7      0       3        6      2       0            70      700
        bbbbbbbb  app        merge                                                 4      2       2        5      1       0            60      600      aaaaaaaa
        cccccccc  site       merge                                                 13     0       5        3      1       1            70      700
        ");
    insta::assert_snapshot!(q(&s, "select at, substr(ts, 12, 5) hm, turn_kind as kind, one_line(text, 34) text, copy, reply_n, skill, calls, failed, out_tok from turns order by sid, n"), @r#"
        at                 hm     kind       text                                 copy  reply_n  skill  calls  failed  out_tok
        aaaaaaaa a1a1a1a1  10:01  user       fix the failing test                 0                     0      0
        aaaaaaaa b1b1b1b1  10:02  assistant  Looking at the test first. The op…   0     1               3      1       300
        aaaaaaaa a2a2a2a2  10:11  user       thanks, now commit it                0                     0      0
        aaaaaaaa b5b5b5b5  10:12  assistant                                       0     3               1      0       100
        aaaaaaaa 91919191  10:14  interrupt  [Request interrupted by user for …   0     3               0      0
        aaaaaaaa a3a3a3a3  10:15  user       run the whole suite first, then a…   0                     0      0
        aaaaaaaa b6b6b6b6  10:16  assistant  The suite passes without the wrap…   0     6               2      1       300
        bbbbbbbb f1a1a1a1  10:01  user       fix the failing test                 1                     0      0
        bbbbbbbb f1b1b1b1  10:02  assistant  Looking at the test first. The op…   1     1               3      1       300
        bbbbbbbb d1d1d1d1  11:24  user       merge                                0                     0      0
        bbbbbbbb e1e1e1e1  11:25  assistant  Merged into main.                    0     3        kb     2      0       300
        cccccccc a1a1a1a1  09:00  user       merge                                0                     0      0
        cccccccc b1b1b1b1  09:01  assistant  Merged.                              0     1               1      1       200
        cccccccc 71717171  09:04  bash       ls dist                              0                     0      0
        cccccccc a2a2a2a2  09:06  user       merge                                0                     0      0
        cccccccc b3b3b3b3  09:07  assistant                                       0     4               1      0       100
        cccccccc 81818181  09:09  user       also update the changelog            0                     0      0
        cccccccc b4b4b4b4  09:10  assistant  Changelog updated; waiting on the …  0     6               0      0       100
        cccccccc 61616161  09:11  task       completed · Agent "check links" c…   0                     0      0
        cccccccc b5b5b5b5  09:12  assistant  Two links are broken; fixed both.    0     8               0      0       100
        cccccccc d1d1d1d1  09:15  recap      This session is being continued f…   0     8               0      0
        cccccccc a3a3a3a3  09:16  user       merge                                0                     0      0
        cccccccc b6b6b6b6  09:18  assistant  Nothing left to merge.               0     11              1      0       200
        cccccccc 92929292  09:22  interrupt  [Request interrupted by user]        0     11              0      0
        "#);
    insta::assert_snapshot!(q(&s, "select at, tool, program, programs, path, is_error, rejected, signature, result_chars, duration_ms, meta, skill from calls order by sid, n, k"), @r#"
        at                   tool             program     programs                    path                  is_error  rejected  signature                                                            result_chars  duration_ms  meta                              skill
        aaaaaaaa b1b1b1b1.1  Read                                                     /work/app/src/lib.rs  0         0                                                                              39            60000
        aaaaaaaa b1b1b1b1.2  Bash             cargo test  ["cd","cargo test","tail"]                        1         0         assertion failed: add(N, N) == N                                     81            60000        {"interrupted":false}
        aaaaaaaa b1b1b1b1.3  Edit                                                     /work/app/src/lib.rs  0         0                                                                              26            60000        {"userModified":false}
        aaaaaaaa b5b5b5b5.1  Bash             git commit  ["git commit"]                                    1         1                                                                              148           60000
        aaaaaaaa b6b6b6b6.1  Bash             cargo test  ["cargo test"]                                    1         0         (eval):N: command not found: timeout                                 50            60000
        aaaaaaaa b6b6b6b6.2  AskUserQuestion                                                                0         0                                                                              34            60000
        bbbbbbbb f1b1b1b1.1  Read                                                     /work/app/src/lib.rs  0         0                                                                              39            60000
        bbbbbbbb f1b1b1b1.2  Bash             cargo test  ["cd","cargo test","tail"]                        1         0         assertion failed: add(N, N) == N                                     81            60000        {"interrupted":false}
        bbbbbbbb f1b1b1b1.3  Edit                                                     /work/app/src/lib.rs  0         0                                                                              26            60000        {"userModified":false}
        bbbbbbbb e1e1e1e1.1  Read                                                     /work/app/README.md   0         0                                                                              5             60000                                          kb
        bbbbbbbb e1e1e1e1.2  Read                                                     /work/app/README.md   0         0                                                                              5             60000                                          kb
        cccccccc b1b1b1b1.1  Bash             git status  ["echo","git status"]                             1         0         PreToolUse:Bash hook error: [pythonN /…]: blocked: use the worktree  80            60000
        cccccccc b3b3b3b3.1  Agent                                                                          0         0                                                                              9             60000        {"agentId":"ag1","isAsync":true}
        cccccccc b6b6b6b6.1  Bash             sleep       ["sleep"]                                                   0
        "#);
    insta::assert_snapshot!(q(&s, "select at, trigger, turns, calls, failed, out_tok, duration_ms, closing from replies order by sid, n"), @r"
        at                 trigger  turns  calls  failed  out_tok  duration_ms  closing
        aaaaaaaa a1a1a1a1  prompt   1      3      1       300      425000       Fixed: `add` subtracted instead of adding.
        aaaaaaaa a2a2a2a2  prompt   1      1      0       100
        aaaaaaaa a3a3a3a3  prompt   1      2      1       300      120000       Committed as abc1234.
        bbbbbbbb f1a1a1a1  prompt   1      3      1       300      425000       Fixed: `add` subtracted instead of adding.
        bbbbbbbb d1d1d1d1  prompt   1      2      0       300                   Merged into main.
        cccccccc a1a1a1a1  prompt   1      1      1       200                   Merged.
        cccccccc 71717171  prompt   0      0      0       0
        cccccccc a2a2a2a2  prompt   1      1      0       100
        cccccccc 81818181  prompt   1      0      0       100                   Changelog updated; waiting on the link check.
        cccccccc 61616161  task     1      0      0       100      30000        Two links are broken; fixed both.
        cccccccc a3a3a3a3  prompt   1      1      0       200                   Nothing left to merge.
        ");
    insta::assert_snapshot!(q(&s, "select at, turn_kind as kind, source, after_interrupt, one_line(text, 30) text, one_line(reply_to, 30) reply_to, last_call from prompts order by sid, n"), @r#"
        at                 kind  source  after_interrupt  text                            reply_to                        last_call
        aaaaaaaa a1a1a1a1  user  typed   0                fix the failing test
        aaaaaaaa a2a2a2a2  user  typed   0                thanks, now commit it           Fixed: `add` subtracted inste…  Edit /work/app/src/lib.rs
        aaaaaaaa a3a3a3a3  user  typed   1                run the whole suite first, th…                                  Bash git -C /work/app commit -am 'fix add'
        bbbbbbbb f1a1a1a1  user  typed   0                fix the failing test
        bbbbbbbb d1d1d1d1  user  typed   0                merge                           Fixed: `add` subtracted inste…  Edit /work/app/src/lib.rs
        cccccccc a1a1a1a1  user  typed   0                merge
        cccccccc 71717171  bash          0                ls dist                         Merged.                         Bash echo "== status"; git -C /work/site status --short
        cccccccc a2a2a2a2  user  typed   0                merge
        cccccccc 81818181  user  queued  0                also update the changelog                                       Agent check links
        cccccccc a3a3a3a3  user  typed   0                merge                           Two links are broken; fixed b…
        "#);
    insta::assert_snapshot!(q(&s, "select at, q, header, question, options, answer, rejected, wait_ms from questions order by sid, n, k, q"), @r#"
        at                   q  header  question      options                answer       rejected  wait_ms
        aaaaaaaa b6b6b6b6.2  1  Commit  Commit now?   ["Yes","No"]           Yes          0         60000
        aaaaaaaa b6b6b6b6.2  2  Scope   Which files?  ["All","Only lib.rs"]  Only lib.rs  0         60000
        "#);
    insta::assert_snapshot!(q(&s, "select sid, n, at, type, data from events order by sid, ts"), @r#"
        sid       n   at                 type           data
        aaaaaaaa                         hook           {"durationMs":12,"hookName":"SessionStart:startup","hookEvent":"SessionStart","…
        aaaaaaaa  2   aaaaaaaa b1b1b1b1  stop_hook      {"hookInfos":[{"command":"hooks/stop.sh","durationMs":40}],"hookErrors":[],"pre…
        aaaaaaaa  2   aaaaaaaa b1b1b1b1  turn_duration  {"durationMs":425000,"messageCount":8}
        aaaaaaaa  7   aaaaaaaa b6b6b6b6  turn_duration  {"durationMs":120000,"messageCount":6}
        aaaaaaaa  7   aaaaaaaa b6b6b6b6  pr_link        {"prNumber":7,"prUrl":"https://example.test/app/pull/7","prRepository":"work/ap…
        bbbbbbbb                         hook           {"durationMs":12,"hookName":"SessionStart:startup","hookEvent":"SessionStart","…
        bbbbbbbb  2   bbbbbbbb f1b1b1b1  stop_hook      {"hookInfos":[{"command":"hooks/stop.sh","durationMs":40}],"hookErrors":[],"pre…
        bbbbbbbb  2   bbbbbbbb f1b1b1b1  turn_duration  {"durationMs":425000,"messageCount":8}
        cccccccc  9   cccccccc b5b5b5b5  turn_duration  {"durationMs":30000,"messageCount":2}
        cccccccc  9   cccccccc b5b5b5b5  compaction     {"trigger":"auto","preTokens":956000,"postTokens":30000,"durationMs":null}
        cccccccc  11  cccccccc a3a3a3a3  refusal        {"originalModel":"claude-big","fallbackModel":"claude-small","category":"cyber"…
        cccccccc  12  cccccccc b6b6b6b6  plan_exit      {"planFilePath":"/plans/x.md","planExists":false}
        cccccccc  12  cccccccc b6b6b6b6  edited_file    {"filename":"/work/site/index.html"}
        "#);
}

#[test]
fn a_copied_turn_is_counted_once_in_the_session_that_came_first() {
    let root = corpus();
    let s = root.all();
    assert_eq!(one(&s, "select count(*) from prompts where text = 'fix the failing test'"), 1);
    assert_eq!(q(&s, "select sid, n from turns where text = 'fix the failing test'"), "sid       n\naaaaaaaa  1\n");
    // The fork rewrote its message ids, so the copy is known by content.
    assert_eq!(one(&s, "select copied from sessions where sid = 'bbbbbbbb'"), 2);
    assert_eq!(q(&s, "select sid, count(*) n from calls group by sid order by sid"), "sid       n\naaaaaaaa  6\nbbbbbbbb  2\ncccccccc  3\n");
    assert_eq!(one(&s, "select sum(out_tok) from turns"), 700 + 300 + 700);
    // The events of a copied turn are copies too, the session-start hook before the first turn included.
    assert_eq!(one(&s, "select count(*) from events where type in ('turn_duration', 'hook')"), 4);

    let all = root.open(with_copies());
    assert_eq!(one(&all, "select count(*) from prompts where text = 'fix the failing test'"), 2);
    assert_eq!(one(&all, "select sum(copy) from turns"), 2);
    assert_eq!(all.header.text(true).lines().next().unwrap(), "3 sessions · 10 prompts · 14 calls, 4 failed · 1 holds copied turns, included");
    assert_eq!(s.header.text(false).lines().next().unwrap(), "3 sessions · 9 prompts · 11 calls, 3 failed · 1 holds copied turns");
}

#[test]
fn an_unstamped_fork_comes_after_the_file_created_first() {
    let root = Root::new();
    // The parent has the larger id, so ordering by id would make the fork the owner.
    let (parent, fork) = ("ffffffff-0000-0000-0000-000000000001", "00000000-0000-0000-0000-000000000002");
    let mut a = Lines::new("/work/app");
    a.user("a1", "first").assistant("b1", "m1", "one", &[]);
    // A line with no timestamp has no content key, so it is never a copy.
    a.lines.push(json!({ "type": "user", "uuid": uid("a9"), "parentUuid": uid("b1"), "cwd": "/work/app", "message": { "role": "user", "content": "undated" } }));
    root.write(parent, &a);
    std::thread::sleep(Duration::from_millis(30));
    let mut b = a.fork(3, None, false);
    b.user("a2", "second");
    root.write(fork, &b);

    let s = root.open(with_copies());
    assert_eq!(
        q(&s, "select sid, n, turn_kind as kind, text, copy from turns order by sid, n"),
        "sid       n  kind       text     copy\n\
         00000000  1  user       first    1\n\
         00000000  2  assistant  one      1\n\
         00000000  3  user       undated  0\n\
         00000000  4  user       second   0\n\
         ffffffff  1  user       first    0\n\
         ffffffff  2  assistant  one      0\n\
         ffffffff  3  user       undated  0\n"
    );
    // With no stamp, the fork is traced to the owner of its first copied turn.
    assert_eq!(q(&s, "select sid, forked_from from sessions order by sid"), "sid       forked_from\n00000000  ffffffff\nffffffff\n");
}

#[test]
fn calls_are_the_assistants_and_a_reply_ends_at_the_next_prompt_or_task_notice() {
    let root = corpus();
    let s = root.all();
    assert_eq!(one(&s, "select count(*) from calls where tool in ('!', 'task')"), 0);
    assert_eq!(q(&s, "select turn_kind as kind, text from prompts where turn_kind = 'bash'"), "kind  text\nbash  ls dist\n");
    assert_eq!(one(&s, "select count(*) from turns where turn_kind = 'task' and text like '%2 broken links'"), 1);
    // In C: the prompt, the queued prompt and the task notice each start a reply; the bash command has none.
    assert_eq!(
        q(&s, "select n, trigger, turns, closing from replies where sid = 'cccccccc' order by n"),
        "n   trigger  turns  closing\n\
         1   prompt   1      Merged.\n\
         3   prompt   0\n\
         4   prompt   1\n\
         6   prompt   1      Changelog updated; waiting on the link check.\n\
         8   task     1      Two links are broken; fixed both.\n\
         11  prompt   1      Nothing left to merge.\n"
    );
    assert_eq!(one(&s, "select compactions from sessions where sid = 'cccccccc'"), 1);
    assert_eq!(one(&s, "select count(*) from turns where sid = 'cccccccc' and turn_kind = 'recap'"), 1);
}

#[test]
fn questions_come_from_the_structured_result() {
    let root = Root::new();
    let ask = |q: &str| json!({ "questions": [{ "header": "H", "question": q, "options": [{ "label": "x" }, { "label": "y" }] }] });
    let mut l = Lines::new("/work/app");
    l.user("a1", "go")
        .assistant("b1", "m1", "", &[("t1", "AskUserQuestion", ask("One?"))])
        .result_with("c1", "t1", "answered", false, json!({ "answers": { "One?": "x" } }))
        .assistant("b2", "m2", "", &[("t2", "AskUserQuestion", ask("Two?"))])
        .result("c2", "t2", "The user answered in their own words: neither", false)
        .assistant("b3", "m3", "", &[("t3", "AskUserQuestion", ask("Three?"))])
        .result("c3", "t3", "The user doesn't want to proceed with this tool use.", true);
    root.write(A, &l);
    let s = root.all();
    assert_eq!(
        q(&s, "select k, q, question, options, answer, rejected, wait_ms from questions order by k"),
        "k  q  question  options    answer  rejected  wait_ms\n\
         1  1  One?      [\"x\",\"y\"]  x       0         60000\n\
         2  1  Two?      [\"x\",\"y\"]          0         60000\n\
         3  1  Three?    [\"x\",\"y\"]          1         60000\n"
    );
    // Without structured answers, the result text is the place to look.
    assert_eq!(one(&s, "select count(*) from calls where k = 2 and result_head like '%neither'"), 1);
}

#[test]
fn stored_text_is_cut_on_character_boundaries() {
    let root = Root::new();
    let mut l = Lines::new("/work/app");
    l.attachment("01", json!({ "type": "hook_success", "hookName": "Stop", "stdout": "é".repeat(450) }))
        .user("a1", &"ü".repeat(900))
        .assistant("b1", "m1", "", &[("t1", "Bash", json!({ "command": format!("echo {}", "—".repeat(700)) }))])
        .result("c1", "t1", &"ß".repeat(2500), true)
        .assistant("b2", "m2", "", &[("t2", "Bash", json!({ "command": "true" }))])
        .result("c2", "t2", &"ø".repeat(2500), false);
    root.write(A, &l);
    let s = root.all();
    assert_eq!(one(&s, "select length(text) from prompts"), 900, "a prompt is kept whole");
    assert_eq!(one(&s, "select length(json_extract(data, '$.stdout')) from events"), 400);
    assert_eq!(one(&s, "select length(json_extract(input, '$.command')) from calls where k = 1"), 500);
    assert_eq!(one(&s, "select length(summary) from calls where k = 1"), 200);
    assert_eq!(q(&s, "select k, input_chars, length(result_head) head, length(result_tail) tail, result_chars from calls order by k"), "k  input_chars  head  tail  result_chars\n1  705          1200  600   2500\n2  4            300         2500\n");
}

#[test]
fn a_half_written_last_line_is_read_once_it_is_whole() {
    let root = Root::new();
    let mut l = Lines::new("/work/app");
    l.user("a1", "first").assistant("b1", "m1", "one", &[]).user("a2", "second");
    let whole = l.text();
    let cut = whole.len() - 40;
    let path = root.path("/work/app", A);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &whole[..cut]).unwrap();
    assert_eq!(one(&root.all(), "select count(*) from turns"), 2);
    std::fs::write(&path, &whole).unwrap();
    let s = root.all();
    assert_eq!(q(&s, "select n, text from turns where turn_kind = 'user'"), "n  text\n1  first\n3  second\n");
}

#[test]
fn a_session_whose_render_panics_keeps_a_row_with_its_error() {
    let root = corpus();
    let mut st = Store::open(&root.roots(), &root.cache()).unwrap();
    let build = |source: rows::Source<'_>| {
        if matches!(&source, rows::Source::Claude { session, .. } if session.id.to_string() == B) {
            panic!("byte index 4000 is not a char boundary");
        }
        rows::of(source)
    };
    assert_eq!(st.sync_with(&build).unwrap(), store::Synced { read: 3, removed: 0 });
    let info = st.info().unwrap();
    assert_eq!(info.sessions, 3);
    assert_eq!(info.errors.len(), 1);
    assert!(info.errors[0].0.ends_with(&format!("{B}.jsonl")) && info.errors[0].1.contains("not a char boundary"), "{:?}", info.errors);
    drop(st);

    // The file has not changed, so the error stands and the other sessions answer.
    let s = root.all();
    assert_eq!(q(&s, "select sid, turns, error is not null failed from sessions order by sid"), "sid       turns  failed\naaaaaaaa  7      0\nbbbbbbbb         1\ncccccccc  13     0\n");
    assert!(s.header.text(false).contains("failed to load: 1 session · list them: ccm sessions cache --errors\n"), "{}", s.header.text(false));
    assert_eq!(s.header.sessions, 2);
}

#[test]
fn sql_only_reads_and_stops_at_its_time_limit() {
    let root = corpus();
    let s = root.all();
    let outside = root.dir.join("written.db");
    let refused = [
        format!("attach database '{}' as other", outside.display()),
        format!("vacuum into '{}'", outside.display()),
        "insert into s_events values (1, 1, null, 'x', '{}')".to_string(),
        "delete from s_turns".to_string(),
        "pragma journal_mode = delete".to_string(),
        "select load_extension('x')".to_string(),
        "create temp table t as select 1".to_string(),
    ];
    for statement in &refused {
        let e = sql::query(s.conn(), statement, sql::TIME_LIMIT).unwrap_err().to_string();
        assert!(e.contains("only SELECT is allowed"), "{statement}: {e}");
    }
    assert!(!outside.exists());
    assert_eq!(one(&s, "select count(*) from turns"), 22, "nothing was deleted");

    let e = sql::query(s.conn(), "select 1; select 2", sql::TIME_LIMIT).unwrap_err().to_string();
    assert!(e.contains("one statement at a time"), "{e}");
    let endless = "with recursive c(x) as (select 1 union all select x + 1 from c) select count(*) from c";
    let e = sql::query(s.conn(), endless, Duration::from_millis(150)).unwrap_err().to_string();
    assert!(e.contains("was stopped: narrow the scope"), "{e}");
    // The guard and the limit end with the query that set them.
    assert_eq!(q(&s, "select count(*) n from sessions"), "n\n3\n");
    s.conn().execute_batch("create temp table after_guard(x)").unwrap();
}

#[test]
fn sql_has_the_readers_regex_and_its_helpers() {
    let root = corpus();
    let s = root.all();
    assert_eq!(one(&s, "select count(*) from prompts where text regexp '^MERGE$'"), 4);
    assert_eq!(q(&s, "select one_line('a  b\n c', 4) cut, tok(9) tokens, ago('1d') < ago('1h') ordered"), "cut    tokens  ordered\na b …  3       1\n");
    let table = sql::query(s.conn(), "select 'a,b' x, null y, 'line\nbreak' z", sql::TIME_LIMIT).unwrap();
    assert_eq!(table.csv(), "x,y,z\n\"a,b\",,\"line\nbreak\"\n");
    let joined = sql::query(s.conn(), "select s.sid,t.sid from sessions s join turns t using(sid) limit 1", sql::TIME_LIMIT).unwrap();
    assert!(joined.json().unwrap_err().to_string().contains("'sid'. Use AS"), "never discard a duplicate JSON field");
    assert_eq!(table.json().unwrap(), json!([{ "x": "a,b", "y": null, "z": "line\nbreak" }]));
    assert_eq!(table.text(120, None), "x    y  z\na,b     line break\n");
    assert!(sql::query(s.conn(), "select 1 where 'x' regexp '('", sql::TIME_LIMIT).is_err());
    assert_eq!(
        q(&s, "select regexp_substr('a: not found: jq', 'not found: (\\S+)') grp, regexp_substr('Exit CODE 12', 'code \\d+') whole, regexp_substr('x', 'y') is null missing"),
        "grp  whole    missing\njq   CODE 12  1\n"
    );

    let wide = sql::query(s.conn(), "select n from turns", sql::TIME_LIMIT).unwrap();
    let cut = wide.text(120, Some(4));
    assert!(cut.starts_with("n\n") && cut.ends_with(" of 22 rows shown · narrow the query or add a limit, or -o <file> writes every row\n"), "{cut}");
    assert!(cut.lines().count() < 22, "{cut}");
}

#[test]
fn every_report_runs_on_the_fixture() {
    let root = corpus();
    let s = root.all();
    let run = |name: &str| q(&s, report::find(name).unwrap().sql);
    insta::assert_snapshot!(run("activity"), @r"
        workspace  week      sessions  prompts  calls  failed  out_tok  cache_read
        site       2026-W09  1         5        3      1       700      7000
        app        2026-W08  2         4        8      2       1000     10000
        ");
    insta::assert_snapshot!(run("failures"), @r"
        what        signature                                                            n  sessions  last_seen   examples
        cargo test  (eval):N: command not found: timeout                                 1  1         2026-03-01  aaaaaaaa b6b6b6b6.1
        cargo test  assertion failed: add(N, N) == N                                     1  1         2026-03-01  aaaaaaaa b1b1b1b1.2
        git status  PreToolUse:Bash hook error: [pythonN /…]: blocked: use the worktree  1  1         2026-03-05  cccccccc b1b1b1b1.1
        ");
    insta::assert_snapshot!(run("stops"), @r"
        at                   ts                        workspace  stop       running                                     reason                     typed_next
        cccccccc 92929292    2026-03-05T09:22:00.500Z  site       interrupt  Bash sleep 600
        aaaaaaaa b5b5b5b5.1  2026-03-01T10:12:00.250Z  app        declined   Bash git -C /work/app commit -am 'fix add'  run the whole suite first  run the whole suite first, then ask me how to commit
        ");
    insta::assert_snapshot!(run("repeats"), @r"
        n  sessions  last_typed  prompt
        4  2         2026-03-05  merge
        ");
    insta::assert_snapshot!(run("questions"), @r"
        at                   ts                        workspace  header  question      answer       wait_min
        aaaaaaaa b6b6b6b6.2  2026-03-01T10:18:00.250Z  app        Commit  Commit now?   Yes          1
        aaaaaaaa b6b6b6b6.2  2026-03-01T10:18:00.250Z  app        Scope   Which files?  Only lib.rs  1
        ");
    insta::assert_snapshot!(run("skills"), @r"
        skill  replies  sessions  calls  failed  fail_pct  out_tok
        kb     1        1         2      0       0         300
        ");
    insta::assert_snapshot!(run("tools"), @r"
        what             calls  failed  fail_pct  wall_min  result_tok
        Read             3      0       0         3         13
        cargo test       2      2       100       2         33
        Agent            1      0       0         1         3
        AskUserQuestion  1      0       0         1         9
        Edit             1      0       0         1         7
        git commit       1      0       0         1         37
        git status       1      1       100       1         20
        sleep            1
        ");
    insta::assert_snapshot!(run("rereads"), @r"
        sid       workspace  reads  result_tok  path                 first_read
        bbbbbbbb  app        2      3           /work/app/README.md  bbbbbbbb e1e1e1e1.1
        ");
    insta::assert_snapshot!(run("compactions"), @r"
        at                 ts                        workspace  trigger  pre_tokens  post_tokens
        cccccccc b5b5b5b5  2026-03-05T09:14:00.500Z  site       auto     956000      30000
        ");
    insta::assert_snapshot!(run("usage"), @r"
        day         workspace  model        in_tok  out_tok  cache_write  cache_read
        2026-03-05  site       claude-test  70      700      35           7000
        2026-03-01  app        claude-test  100     1000     50           10000
        ");
    insta::assert_snapshot!(run("hooks"), @r"
        hook                     event                 blocked  errors  runs  last_seen   example
        python3 /hooks/guard.py  PreToolUse:Bash       1        0       0     2026-03-05  cccccccc b1b1b1b1.1
        hooks/start.sh           SessionStart:startup  0        0       1     2026-03-01
        hooks/stop.sh            Stop                  0        0       1     2026-03-01
        ");
    assert_eq!(run("silent"), "error  n  sessions  programs  last_seen  examples\n(no rows)\n");
    for r in report::REPORTS {
        sql::query(s.conn(), r.sql, sql::TIME_LIMIT).unwrap();
    }
    for sql_text in report::SCHEMA.lines().filter(|line| line.starts_with("select ")) {
        sql::query(s.conn(), sql_text, sql::TIME_LIMIT).unwrap_or_else(|e| panic!("{sql_text}: {e}"));
    }
    assert!(report::SCHEMA.chars().count() / 4 < 1200, "the schema is meant to cost under 1,200 tokens");
}

#[test]
fn rereads_names_the_earliest_read_whatever_its_turns_id_sorts_as() {
    let read = |id| [(id, "Read", json!({ "file_path": "/work/app/README.md" }))];
    let mut l = Lines::new("/work/app");
    l.user("a1", "read it").assistant("f1", "msg_1", "", &read("t1")).result("c1", "t1", "# app", false);
    l.user("a2", "again").assistant("0b", "msg_2", "", &read("t2")).result("c2", "t2", "# app", false);
    let root = Root::new();
    root.write(A, &l);
    let table = q(&root.all(), report::find("rereads").unwrap().sql);
    let first = table.lines().nth(1).unwrap().split_whitespace().rev().take(2).collect::<Vec<_>>();
    assert_eq!(first, ["f1f1f1f1.1", "aaaaaaaa"], "{table}");
}

#[test]
fn the_hooks_report_counts_a_block_whether_or_not_it_names_its_hook() {
    let root = Root::new();
    let mut l = Lines::new("/work/app");
    l.user("a1", "edit it");
    for (n, said) in [
        "PreToolUse:Bash hook error: [python3 /hooks/guard.py]: blocked: use the worktree",
        "PreToolUse:Bash hook error: This is a read-only snapshot. Run ccm repo add app",
        "PreToolUse:Bash hook error: Use ccm todo to change [todos.json].",
        "PreToolUse:Edit hook error: This main copy changes only by merge.",
        "The docs say PreToolUse:Bash hook error: [guard] means a block",
    ]
    .into_iter()
    .enumerate()
    {
        let call = format!("t{n}");
        l.assistant(&format!("b{n}"), &format!("m{n}"), "", &[(&call, "Bash", json!({ "command": "touch a" }))])
            .result(&format!("c{n}"), &call, said, true);
    }
    root.write(A, &l);
    insta::assert_snapshot!(q(&root.all(), report::find("hooks").unwrap().sql), @r"
        hook                     event            blocked  errors  runs  last_seen   example
                                 PreToolUse:Bash  2        0       0     2026-03-01  aaaaaaaa b0b0b0b0.3
                                 PreToolUse:Edit  1        0       0     2026-03-01  aaaaaaaa b0b0b0b0.4
        python3 /hooks/guard.py  PreToolUse:Bash  1        0       0     2026-03-01  aaaaaaaa b0b0b0b0.1
        ");
}

#[test]
fn the_silent_report_finds_the_shell_errors_an_exit_status_hid() {
    let root = Root::new();
    let bash = |command: &str| json!({ "command": command });
    let mut l = Lines::new("/work/app");
    l.user("a1", "check the build")
        .assistant("b1", "m1", "", &[("t1", "Bash", bash("timeout 60 cargo test 2>&1 | tail -3"))])
        .result("c1", "t1", "(eval):1: command not found: timeout", false)
        .assistant("b2", "m2", "", &[("t2", "Bash", bash("cd /work/app && timeout 5 git status | head"))])
        .result("c2", "t2", "(eval):1: command not found: timeout", false)
        .assistant("b3", "m3", "", &[("t3", "Bash", bash("ls *.log; echo done"))])
        .result("c3", "t3", "(eval):1: no matches found: *.log\ndone", false)
        .assistant("b4", "m4", "", &[("t4", "Bash", bash("cat notes.md; wc -l README.md"))])
        .result("c4", "t4", "cat: notes.md: No such file or directory\n      12 README.md", false)
        // Counted as failures already, or not errors at all: neither belongs here.
        .assistant("b5", "m5", "", &[("t5", "Bash", bash("timeout 5 true"))])
        .result("c5", "t5", "Exit code 127\n(eval):1: command not found: timeout", true)
        .assistant("b6", "m6", "", &[("t6", "Bash", bash("grep -rn 'command not found' docs"))])
        .result("c6", "t6", "docs/shell.md:4: zsh prints command not found: for a missing program", false);
    root.write(A, &l);
    let s = root.all();
    insta::assert_snapshot!(q(&s, report::find("silent").unwrap().sql), @r"
        error                       n  sessions  programs  last_seen   examples
        command not found: timeout  2  1         2         2026-03-01  aaaaaaaa b1b1b1b1.2 | aaaaaaaa b1b1b1b1.1
        no matches found            1  1         1         2026-03-01  aaaaaaaa b1b1b1b1.3
        no such file or directory   1  1         1         2026-03-01  aaaaaaaa b1b1b1b1.4
        ");
}

/// Every page of `entries` at `budget`, each found by following the cursor of the one before.
fn follow(entries: &[Entry], budget: usize) -> (String, usize) {
    let mut out = String::new();
    let mut after: Option<String> = None;
    let mut pages = 0usize;
    loop {
        let rest = out::resume(entries, after.as_deref()).unwrap();
        let (text, more) = out::page(rest, Some(budget));
        out.push_str(&text);
        pages += 1;
        match more {
            Some((cursor, _)) => after = Some(cursor.to_string()),
            None => return (out, pages),
        }
    }
}

#[test]
fn following_after_to_the_end_prints_what_o_writes() {
    let root = corpus();
    let s = root.open(with_copies());
    let listed = list::entries(&list::rows(s.conn(), list::Sort::Recent).unwrap(), Zone::Utc).1;
    let typed = prompts::entries(s.conn(), &prompts::Options { zone: Zone::Utc, ..Default::default() }).unwrap().0;
    let query = reader_find::Query { re: reader_find::pattern("merge", false, false).unwrap(), fields: reader_find::Fields::ALL, user_side: None, tool: None, op: None, max: usize::MAX };
    let found = find::search(s.conn(), &query, true).unwrap().entries(2, Zone::Utc, &|sid| format!("ccm session find {sid} merge"));
    for (entries, budget) in [(&listed, 30), (&typed, 60), (&found, 40)] {
        let whole: String = entries.iter().map(|e| e.text.as_str()).collect();
        let (paged, pages) = follow(entries, budget);
        assert!(pages > 1, "the budget is meant to cut this listing");
        assert_eq!(paged, whole);
    }
}

#[test]
fn list_prompts_and_find_print_the_fixture() {
    let root = corpus();
    let s = root.all();
    let (columns, entries) = list::entries(&list::rows(s.conn(), list::Sort::Recent).unwrap(), Zone::Utc);
    let rows = list::rows(s.conn(), list::Sort::Recent).unwrap();
    let rest = out::resume_by(&rows, Some(&entries[0].cursor), |row| &row.sid).unwrap();
    assert_eq!(list::json(rest), list::json(&rows[1..]), "use the text page cursor before emitting JSON");

    let listed: String = entries.iter().map(|e| e.text.as_str()).collect();
    insta::assert_snapshot!(format!("{}{columns}{listed}", s.header.text(false)), @r"
        3 sessions · 9 prompts · 11 calls, 3 failed · 1 holds copied turns
        sid       provider  last active  prompts  calls  failed  workers  read        workspace  title
        cccccccc  claude    03-05 09:22        5      3       1        0  ~272 tok    site       merge
        bbbbbbbb  claude    03-01 11:25        1      2       0        0  ~149 tok    app        merge
        aaaaaaaa  claude    03-01 10:16        3      6       2        0  ~288 tok    app        run the whole suite first, then ask me how to commit
        ");
    let by_failed: Vec<String> = list::rows(s.conn(), list::Sort::Failed).unwrap().into_iter().map(|r| r.sid).collect();
    assert_eq!(by_failed, ["aaaaaaaa", "cccccccc", "bbbbbbbb"]);

    let (entries, counts) = prompts::entries(s.conn(), &prompts::Options { zone: Zone::Utc, ..Default::default() }).unwrap();
    assert_eq!(counts, prompts::Counts { sessions: 3, prompts: 9, answers: 2 });
    insta::assert_snapshot!(entries.iter().map(|e| e.text.as_str()).collect::<String>(), @r"
        ══ aaaaaaaa · claude · app · 03-01 → 03-01 · 3 prompts · 2 answers
        aaaaaaaa a1a1a1a1 #1 · 03-01 10:01
          > fix the failing test

        aaaaaaaa a2a2a2a2 #3 · 03-01 10:11
          reply: Fixed: `add` subtracted instead of adding.
          > thanks, now commit it

        aaaaaaaa a3a3a3a3 #6 · 03-01 10:15 · after-interrupt
          last call: ▸ Bash git -C /work/app commit -am 'fix add'
          > run the whole suite first, then ask me how to commit

        aaaaaaaa b6b6b6b6.2 #7 · 03-01 10:18 · answer
          question: Commit now?
          > Yes

        aaaaaaaa b6b6b6b6.2 #7 · 03-01 10:18 · answer
          question: Which files?
          > Only lib.rs

        ══ bbbbbbbb · claude · app · 03-01 → 03-01 · 1 prompt
        bbbbbbbb d1d1d1d1 #3 · 03-01 11:24
          reply: Fixed: `add` subtracted instead of adding.
          > merge

        ══ cccccccc · claude · site · 03-05 → 03-05 · 5 prompts
        cccccccc a1a1a1a1 #1 · 03-05 09:00
          > merge

        cccccccc 71717171 #3 · 03-05 09:04
          reply: Merged.
          > ! ls dist

        cccccccc a2a2a2a2 #4 · 03-05 09:06
          > merge

        cccccccc 81818181 #6 · 03-05 09:09 · queued
          last call: ▸ Agent check links
          > also update the changelog

        cccccccc a3a3a3a3 #11 · 03-05 09:16
          reply: Two links are broken; fixed both.
          > merge
        ");
    let narrowed = prompts::Options { after_interrupt: true, zone: Zone::Utc, ..Default::default() };
    let cursors: Vec<String> = prompts::entries(s.conn(), &narrowed).unwrap().0.into_iter().map(|e| e.cursor).collect();
    assert_eq!(cursors, ["aaaaaaaa/6"]);

    let query = |p: &str| reader_find::Query { re: reader_find::pattern(p, false, false).unwrap(), fields: reader_find::Fields::ALL, user_side: None, tool: None, op: None, max: usize::MAX };
    let found = find::search(s.conn(), &query("add|merge"), false).unwrap();
    let hits: String = found.entries(2, Zone::Utc, &|sid| format!("ccm session find {sid} 'add|merge'")).iter().map(|e| e.text.as_str()).collect();
    insta::assert_snapshot!(format!("{}{hits}", found.summary("add|merge")), @r"
        13 matches in 3 sessions (prose 9 · calls 1 · results 3) · 5 more in copied turns, skipped
        aaaaaaaa  claude  app  03-01 → 03-01   6 in 2 turns
          #2 b1b1b1b1.1 result  L1 fn add(a: i32, b: i32) -> i32 { a - b }
          #2 b1b1b1b1.2 result  L3 Exit code 101 running 1 test test add ... FAILED assertion failed: add(2, 2) == 4  ×2
          more in that session: ccm session find aaaaaaaa 'add|merge'
        bbbbbbbb  claude  app  03-01 → 03-01   2 in 2 turns
          #3 d1d1d1d1 prose   merge
          #4 e1e1e1e1 prose   Merged into main.
        cccccccc  claude  site  03-05 → 03-05   5 in 5 turns
          #1 a1a1a1a1 prose   merge
          #2 b1b1b1b1 prose   Merged.
          more in that session: ccm session find cccccccc 'add|merge'
        ");
    insta::assert_snapshot!(found.totals(false, Zone::Utc), @r"
        app   8 in 2 sessions
        site  5 in 1 session
        ");
    insta::assert_snapshot!(found.totals(true, Zone::Utc), @r"
        2026-03-01  8 in 2 sessions
        2026-03-05  5 in 1 session
        ");
    assert_eq!(find::search(s.conn(), &query("zebra"), false).unwrap().summary("zebra"), "no match for /zebra/ in scope\n");
}

#[test]
fn a_pack_holds_the_scope_in_reader_sized_files() {
    let root = corpus();
    let s = root.all();
    let o = prompts::Options { zone: Zone::Utc, ..Default::default() };
    let blocks = pack::prompt_blocks(prompts::entries(s.conn(), &o).unwrap().0);
    let chunks = pack::plan(&blocks, 150);
    let dir = root.dir.join("pack");
    std::fs::write(root.dir.join("chunk-99.txt"), "").unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("chunk-07.txt"), "left by an earlier pack").unwrap();
    std::fs::write(dir.join("notes.txt"), "not a chunk").unwrap();
    let files = pack::write(&chunks, &dir).unwrap();
    let plan = pack::text(pack::View::Prompts, &chunks, &files, &s.header.left_out()).replace(&dir.display().to_string(), "<dir>");
    insta::assert_snapshot!(plan, @r"
        view prompts · 3 sessions · 9 prompts · ~286 tok · 2 chunks
        1/2  <dir>/chunk-01.txt  1 session  3 prompts  ~145 tok
        2/2  <dir>/chunk-02.txt  2 sessions  6 prompts  ~142 tok
        ");
    assert!(!dir.join("chunk-07.txt").exists() && dir.join("notes.txt").exists());
    let written: String = files.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
    let whole: String = prompts::entries(s.conn(), &o).unwrap().0.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(written, whole);
    let plan = pack::plan_json(pack::View::Prompts, json!({}), json!({}), &chunks, &files);
    assert_eq!(plan["totals"]["sessions"], 3);
    assert_eq!(plan["totals"]["prompts"], 9);
    assert_eq!(plan["chunks"][0]["first"], "aaaaaaaa/1");

    let (outline, unread) = pack::rendered_blocks(s.conn(), pack::View::Outline, false, Zone::Utc, "ccm session").unwrap();
    assert_eq!(unread, 0);
    insta::assert_snapshot!(outline.iter().flat_map(|b| b.pieces.iter().map(|p| p.text.as_str())).collect::<String>(), @r#"
        ══ aaaaaaaa · claude · app · 03-01 → 03-01 · 3 prompts
        #1 user a1a1a1a1 03-01 10:01  fix the failing test
        #2 assistant b1b1b1b1 03-01 10:02  3 calls: Bash 1 · Edit 1 · Read 1 · 1 failed · ~87 tok
             ⟶ Fixed: `add` subtracted instead of adding.
        #3 user a2a2a2a2 03-01 10:11  thanks, now commit it
        #4 assistant b5b5b5b5 03-01 10:12  1 call: Bash 1 · 1 failed · ~47 tok
        #5 interrupt 91919191 03-01 10:14  [Request interrupted by user for tool use]
        #6 user a3a3a3a3 03-01 10:15  run the whole suite first, then ask me how to commit
        #7 assistant b6b6b6b6 03-01 10:16  2 calls: AskUserQuestion 1 · Bash 1 · 1 failed · ~96 tok
             ⟶ Committed as abc1234.

        ══ bbbbbbbb · claude · app · 03-01 → 03-01 · 1 prompt
        #3 user d1d1d1d1 03-01 11:24  merge
        #4 assistant e1e1e1e1 03-01 11:25  2 calls: Read 2 · ~17 tok
             ⟶ Merged into main.

        ══ cccccccc · claude · site · 03-05 → 03-05 · 5 prompts
        ── segment 1/2 ──
        #1 user a1a1a1a1 03-05 09:00  merge
        #2 assistant b1b1b1b1 03-05 09:01  1 call: Bash 1 · 1 failed · ~35 tok
             ⟶ Merged.
        #3 bash 71717171 03-05 09:04  ! ls dist · ~3 tok
        #4 user a2a2a2a2 03-05 09:06  merge
        #5 assistant b3b3b3b3 03-05 09:07  1 call: Agent 1 · ~15 tok
        #6 user 81818181 03-05 09:09  also update the changelog
        #7 assistant b4b4b4b4 03-05 09:10  ~12 tok
             ⟶ Changelog updated; waiting on the link check.
        #8 task 61616161 03-05 09:11  completed · Agent "check links" completed · ~4 tok
        #9 assistant b5b5b5b5 03-05 09:12  ~9 tok
             ⟶ Two links are broken; fixed both.
        ── segment 2/2 ──
        #11 user a3a3a3a3 03-05 09:16  merge
        #12 assistant b6b6b6b6 03-05 09:18  1 call: Bash 1 · ~8 tok
             ⟶ Nothing left to merge.
        #13 interrupt 92929292 03-05 09:22  [Request interrupted by user]
        "#);
    let (read, _) = pack::rendered_blocks(s.conn(), pack::View::Read(claude_code_manager_core::session::reader::view::Detail::Calls), false, Zone::Utc, "ccm session").unwrap();
    let b = read.iter().find(|b| b.sid == "bbbbbbbb").unwrap();
    insta::assert_snapshot!(b.pieces.iter().map(|p| p.text.as_str()).collect::<String>(), @r"
        ══ bbbbbbbb · claude · app · 03-01 → 03-01 · 1 prompt
        ── #3 user d1d1d1d1 · 03-01 11:24
        merge

        ── #4 assistant e1e1e1e1 · 03-01 11:25 · 2 calls
        ▸1 Read: /work/app/README.md → # app
        ▸2 Read: /work/app/README.md → # app
        Merged into main.
        ");
}

#[test]
fn a_session_flag_finds_its_id_in_any_case() {
    let root = Root::new();
    let (mixed, other) = ("ABCDEFab-0000-0000-0000-000000000001", "bbbbbbbb-0000-0000-0000-000000000002");
    for id in [mixed, other] {
        let mut lines = Lines::new("/work/app");
        lines.user("a1", id);
        root.write(id, &lines);
    }
    let ids = |scope| {
        let s = root.open(scope);
        let mut q = s.conn().prepare("select id from sessions order by id").unwrap();
        q.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap()
    };
    for typed in ["abcd", "ABCD", "abCDefAB-0000", mixed] {
        assert_eq!(ids(Scope { sessions: vec![typed.into()], ..Scope::default() }), [mixed], "--session {typed}");
        assert_eq!(ids(Scope { exclude: vec![typed.into()], ..Scope::default() }), [other], "--exclude-session {typed}");
    }
}

#[test]
fn check_says_whether_each_quote_is_at_its_address() {
    let root = corpus();
    let s = root.open(with_copies());
    let file = [
        r#"{"addr": "aaaaaaaa #6", "quote": "Run the whole   suite first…", "kind": "correction"}"#,
        r#"{"addr": "aaaaaaaa a2a2a2a2", "quote": "thanks, now commit it"}"#,
        r#"{"addr": "aaaaaaaa #1", "quote": "run the whole suite first, then ask me"}"#,
        r#"{"addr": "cccccccc #6", "quote": "merge"}"#,
        r#"{"addr": "cccccccc #1", "quote": "this was never said by anyone"}"#,
        r#"{"addr": "cccccccc #2", "quote": "Two links are broken; fixed both", "check": "stale"}"#,
        r#"{"addr": "dddddddd #1", "quote": "no such session at all, anywhere"}"#,
        "",
        "not json",
        r#"{"addr": "bbbbbbbb f1b1b1b1.2", "quote": "the operator is wrong"}"#,
    ]
    .join("\n")
        + "\n";
    let roots = root.roots();
    let checked = check::check(&mut check::Sources::new(s.conn(), &roots), &file).unwrap();
    insta::assert_snapshot!(checked.report, @r#"
        9 quotes · 3 ok · 2 moved · 1 ambiguous · 2 missing · 1 invalid
        L3 moved → aaaaaaaa #6  aaaaaaaa #1  "run the whole suite first, then ask me"
        L4 ambiguous  cccccccc #6  "merge"
        L5 missing  cccccccc #1  "this was never said by anyone"
        L6 moved → cccccccc #9  cccccccc #2  "Two links are broken; fixed both"
        L7 missing  dddddddd #1  "no such session at all, anywhere"
        L9 invalid  not a JSON object with addr and quote
        "#);
    insta::assert_snapshot!(checked.fixed, @r#"
        {"addr": "aaaaaaaa #6", "quote": "Run the whole   suite first…", "kind": "correction"}
        {"addr": "aaaaaaaa a2a2a2a2", "quote": "thanks, now commit it"}
        {"addr":"aaaaaaaa #6","quote":"run the whole suite first, then ask me"}
        {"addr":"cccccccc #6","quote":"merge","check":"ambiguous"}
        {"addr":"cccccccc #1","quote":"this was never said by anyone","check":"missing"}
        {"addr":"cccccccc #9","quote":"Two links are broken; fixed both"}
        {"addr":"dddddddd #1","quote":"no such session at all, anywhere","check":"missing"}

        not json
        {"addr": "bbbbbbbb f1b1b1b1.2", "quote": "the operator is wrong"}
        "#);
    use check::Status::*;
    let statuses: Vec<check::Status> = checked.results.iter().map(|(_, st)| st.clone()).collect();
    assert_eq!(statuses[..7], [Ok, Ok, Moved("aaaaaaaa #6".into()), Ambiguous, Missing, Moved("cccccccc #9".into()), Missing]);
    // Checking what `--fix` wrote changes nothing more.
    assert_eq!(check::check(&mut check::Sources::new(s.conn(), &roots), &checked.fixed).unwrap().fixed, checked.fixed);
    // A line found where it now says drops the verdict an earlier `--fix` left on it.
    let corrected = r#"{"addr":"aaaaaaaa #6","quote":"run the whole suite first, then ask me","check":"missing"}"#;
    let again = check::check(&mut check::Sources::new(s.conn(), &roots), corrected).unwrap();
    assert_eq!(again.fixed, "{\"addr\":\"aaaaaaaa #6\",\"quote\":\"run the whole suite first, then ask me\"}\n");
}

#[test]
fn the_store_is_the_users_alone_and_one_of_another_version_is_rebuilt() {
    let root = corpus();
    drop(root.all());
    let path = store::db_path(&root.roots(), &root.cache());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("pragma user_version = 0; delete from s_turns;").unwrap();
    drop(conn);
    assert_eq!(one(&root.all(), "select count(*) from turns"), 22);
}

#[test]
fn commands_opening_a_store_of_another_version_at_once_all_read_the_rebuilt_one() {
    let root = corpus();
    drop(root.all());
    let path = store::db_path(&root.roots(), &root.cache());
    for round in 0..8 {
        Connection::open(&path).unwrap().execute_batch(&format!("pragma user_version = {};", store::VERSION - 1)).unwrap();
        let turns: Vec<Result<i64, String>> = std::thread::scope(|s| {
            let commands: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        let sessions = Sessions::open(&root.roots(), &root.cache(), Scope::default()).map_err(|e| format!("{e:#}"))?;
                        Ok(one(&sessions, "select count(*) from turns"))
                    })
                })
                .collect();
            commands.into_iter().map(|c| c.join().unwrap()).collect()
        });
        assert_eq!(turns, vec![Ok(22); 4], "round {round}");
    }
}

#[test]
fn commands_opening_a_fresh_or_just_dropped_store_at_once_all_open_it() {
    let root = corpus();
    let path = store::db_path(&root.roots(), &root.cache());
    for round in 0..12 {
        if round % 2 == 1 {
            Store::delete(&path).unwrap();
        }
        let opened: Vec<Result<i64, String>> = std::thread::scope(|s| {
            let commands: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        let st = Store::open(&root.roots(), &root.cache()).map_err(|e| format!("{e:#}"))?;
                        st.conn.query_row("select count(*) from s_sessions", [], |r| r.get(0)).map_err(|e| e.to_string())
                    })
                })
                .collect();
            commands.into_iter().map(|c| c.join().unwrap()).collect()
        });
        assert!(opened.iter().all(Result::is_ok), "round {round}: {opened:?}");
        if round % 2 == 1 {
            std::fs::remove_dir_all(root.cache()).unwrap();
        }
    }
}

#[test]
fn deleting_the_store_waits_for_the_commands_that_have_it_open() {
    let root = corpus();
    let (first, second) = (root.all(), root.all());
    let path = store::db_path(&root.roots(), &root.cache());
    std::thread::scope(|s| {
        let drop_ = s.spawn(|| Store::delete(&path).unwrap());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!drop_.is_finished(), "Store::delete removed the files under two open commands");
        assert_eq!(one(&first, "select count(*) from turns"), 22);
        drop(first);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!drop_.is_finished(), "Store::delete removed the files under an open command");
        assert_eq!(one(&second, "select count(*) from turns"), 22);
        drop(second);
        drop_.join().unwrap();
    });
    assert!(!path.exists());
    assert_eq!(one(&root.all(), "select count(*) from turns"), 22);
}

#[derive(Debug, Clone)]
enum Op {
    New(u8),
    Append(u8, u8),
    Delete(u8),
    Fork(u8, u8, bool),
    AgyNew(u8),
    AgyAppend(u8, u8),
    AgyDelete(u8),
    /// agy's database copied and cut by the app's fork.
    AgyFork(u8, u8),
    /// OpenCode's sessions, all in one database.
    OpenNew(u8),
    /// The session goes on, or the subagent it spawned does.
    OpenAppend(u8, u8),
    OpenRename(u8, u8),
    OpenArchive(u8),
    OpenFork(u8, u8),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        1 => any::<u8>().prop_map(Op::New),
        1 => (any::<u8>(), any::<u8>()).prop_map(|(s, n)| Op::Append(s, n)),
        1 => any::<u8>().prop_map(Op::Delete),
        1 => (any::<u8>(), any::<u8>(), any::<bool>()).prop_map(|(s, n, stamp)| Op::Fork(s, n, stamp)),
        1 => any::<u8>().prop_map(Op::AgyNew),
        1 => (any::<u8>(), any::<u8>()).prop_map(|(s, n)| Op::AgyAppend(s, n)),
        1 => any::<u8>().prop_map(Op::AgyDelete),
        1 => (any::<u8>(), any::<u8>()).prop_map(|(s, n)| Op::AgyFork(s, n)),
        5 => open_op(),
    ]
}

fn open_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        any::<u8>().prop_map(Op::OpenNew),
        (any::<u8>(), any::<u8>()).prop_map(|(s, n)| Op::OpenAppend(s, n)),
        (any::<u8>(), any::<u8>()).prop_map(|(s, n)| Op::OpenRename(s, n)),
        any::<u8>().prop_map(Op::OpenArchive),
        (any::<u8>(), any::<u8>()).prop_map(|(s, n)| Op::OpenFork(s, n)),
    ]
}

/// Half of the runs are OpenCode's alone, since only there does one file hold what every step changes.
fn ops() -> impl Strategy<Value = Vec<Op>> {
    prop_oneof![proptest::collection::vec(op(), 1..9), proptest::collection::vec(open_op(), 1..9)]
}

/// One prompt and its reply as agy writes them: a command that passes or fails, then text.
fn agy_exchange(f: &mut Fixture, tag: usize, variant: u8) {
    f.user(&format!("prompt {tag} {variant}"))
        .planner("working", &[("run_command", json!({ "CommandLine": format!("make step-{variant}") }))]);
    if variant.is_multiple_of(3) {
        f.failed_result("make: *** no rule");
    } else {
        f.result("ok");
    }
    f.planner(&format!("done {tag}"), &[]);
}

/// The same as OpenCode writes it, stopped before its end for one variant in five.
fn open_exchange(talk: &mut Talk, tag: usize, variant: u8) {
    let state = if variant.is_multiple_of(3) { done("make: *** no rule\nExit code: 2", json!({ "exit": 2 })) } else { done("ok", json!({ "exit": 0 })) };
    talk.user(&format!("prompt {tag} {variant}")).reply("working", &[("shell", json!({ "command": format!("make step-{variant}") }), state)]);
    if variant.is_multiple_of(5) {
        talk.stop();
    } else {
        talk.reply(&format!("done {tag}"), &[]).idle("succeeded");
    }
}

/// Ids made in one hour, as OpenCode's are: alike in the characters after `ses_` that a short name starts with.
fn open_id(made: usize) -> String {
    format!("ses_0d43eb1c{:04x}{made:014}", 0xffff - made)
}

fn exchange(l: &mut Lines, tag: usize, variant: u8) {
    let id = |kind: char, i: usize| format!("{kind}{:x}", (tag * 4 + i) % 0xfff);
    l.user(&id('a', 0), &format!("prompt {tag} {variant}"));
    let failing = variant.is_multiple_of(3);
    let tid = format!("t{tag}");
    l.assistant(&id('b', 0), &format!("m{tag}"), "working", &[(tid.as_str(), "Bash", json!({ "command": format!("make step-{variant}") }))]);
    l.result(&id('c', 0), &tid, if failing { "Exit code 2\nmake: *** no rule" } else { "ok" }, failing);
    l.assistant(&id('b', 1), &format!("m{tag}b"), &format!("done {tag}"), &[]);
}

/// Run `ops`, syncing one store after each step and comparing it with a store built from nothing.
fn sync_through(ops: &[Op]) {
    let root = Root::new();
    let mut sessions: Vec<(String, Lines)> = Vec::new();
    let mut agy: Vec<Fixture> = Vec::new();
    // Forks the app made: deleted, never appended to.
    let mut agy_forks: Vec<std::path::PathBuf> = Vec::new();
    let opencode = root.opencode();
    // OpenCode's sessions, each with the subagent it spawned.
    let mut open: Vec<(String, Option<String>)> = Vec::new();
    let mut made = 0usize;
    let mut store = Store::open(&root.roots(), &root.cache()).unwrap();
    for (step, op) in ops.iter().enumerate() {
        let pick = |s: u8, len: usize| (len > 0).then(|| s as usize % len.max(1));
        match op {
            Op::New(v) => {
                let mut l = Lines::new(if v.is_multiple_of(2) { "/work/app" } else { "/work/site" });
                l.at(&format!("2026-03-{:02}T10:00:00.000Z", 1 + made % 20));
                exchange(&mut l, step * 10, *v);
                sessions.push((format!("{:08x}-0000-0000-0000-000000000000", 0x1000_0000 + made), l));
                made += 1;
            }
            Op::Append(s, v) => {
                let Some(i) = pick(*s, sessions.len()) else { continue };
                exchange(&mut sessions[i].1, step * 10 + 1, *v);
            }
            Op::Delete(s) => {
                let Some(i) = pick(*s, sessions.len()) else { continue };
                let (id, lines) = sessions.remove(i);
                std::fs::remove_file(root.path(&lines.cwd, &id)).ok();
            }
            Op::Fork(s, n, stamp) => {
                let Some(i) = pick(*s, sessions.len()) else { continue };
                let (parent, lines) = &sessions[i];
                let upto = 1 + *n as usize % lines.lines.len();
                let mut fork = lines.fork(upto, stamp.then_some(parent.as_str()), *stamp);
                exchange(&mut fork, step * 10 + 2, *n);
                sessions.push((format!("{:08x}-0000-0000-0000-000000000000", 0x1000_0000 + made), fork));
                made += 1;
            }
            Op::AgyNew(v) => {
                let id = uuid::Uuid::parse_str(&format!("{:08x}-0000-0000-0000-00000000000a", 0x2000_0000 + made)).unwrap();
                let mut f = Fixture::new(&root.agy(), id, if v.is_multiple_of(2) { "/work/app" } else { "/work/site" });
                f.start += chrono::Duration::minutes(made as i64);
                agy_exchange(&mut f, step * 10, *v);
                agy.push(f);
                made += 1;
            }
            Op::AgyAppend(s, v) => {
                let Some(i) = pick(*s, agy.len()) else { continue };
                agy_exchange(&mut agy[i], step * 10 + 1, *v);
            }
            Op::AgyDelete(s) => {
                let forks = agy_forks.len();
                let Some(i) = pick(*s, agy.len() + forks) else { continue };
                if i < forks {
                    std::fs::remove_file(agy_forks.remove(i)).unwrap();
                } else {
                    std::fs::remove_file(agy.remove(i - forks).files().db).unwrap();
                }
            }
            Op::AgyFork(s, n) => {
                let Some(i) = pick(*s, agy.len()) else { continue };
                let f = &mut agy[i];
                let files = f.write();
                std::fs::remove_file(files.presence_lock()).ok();
                let cut = *n as u64 % f.next();
                let forked = fork::fork(&files.db, agy_step_uuid(f.cid, cut)).unwrap();
                agy_forks.push(forked.new_path.into());
            }
            Op::OpenNew(v) => {
                let at = kit::twins::TEN + made as i64 * 60_000;
                let mut talk = opencode.begin(&open_id(made), if v.is_multiple_of(2) { "/work/app" } else { "/work/site" }, at);
                open_exchange(&mut talk, step * 10, *v);
                let agent = (!v.is_multiple_of(4)).then(|| open_id(made + 1));
                if let Some(agent) = &agent {
                    talk.user("delegate").spawn(agent, "look around");
                }
                open.push((open_id(made), agent));
                made += 2;
            }
            Op::OpenAppend(s, v) => {
                let Some(i) = pick(*s, open.len()) else { continue };
                let (id, agent) = &open[i];
                let on = agent.as_ref().filter(|_| v.is_multiple_of(2)).unwrap_or(id);
                open_exchange(&mut opencode.talk(on), step * 10 + 1, *v);
            }
            Op::OpenRename(s, v) => {
                let Some(i) = pick(*s, open.len()) else { continue };
                opencode.talk(&open[i].0).rename(&format!("title {v}"));
            }
            Op::OpenArchive(s) => {
                let Some(i) = pick(*s, open.len()) else { continue };
                opencode.talk(&open.remove(i).0).archive();
            }
            Op::OpenFork(s, n) => {
                let Some(i) = pick(*s, open.len()) else { continue };
                let talk = opencode.talk(&open[i].0);
                let mut fork = talk.fork(&open_id(made), n.is_multiple_of(2).then(|| talk.try_newest("user")).flatten().as_deref());
                if n.is_multiple_of(3) {
                    open_exchange(&mut fork, step * 10 + 3, *n);
                }
                open.push((open_id(made), None));
                made += 1;
            }
        }
        for f in &mut agy {
            f.write();
        }
        for (id, lines) in &sessions {
            root.write(id, lines);
        }
        store.sync().unwrap();
        let fresh_dir = root.dir.join(format!("fresh-{step}"));
        let mut fresh = Store::open(&root.roots(), &fresh_dir).unwrap();
        fresh.sync().unwrap();
        assert_eq!(dump(&store.conn), dump(&fresh.conn));
        // A second sync finds nothing to read.
        assert_eq!(store.sync().unwrap(), store::Synced::default());
    }
}

#[test]
fn a_fork_that_holds_no_prompt_is_forked_whole() {
    sync_through(&[Op::OpenNew(44), Op::OpenFork(0, 56), Op::OpenNew(0), Op::OpenFork(64, 8)]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    #[test]
    fn syncing_gives_the_rows_of_a_build_from_nothing(ops in ops()) {
        sync_through(&ops);
    }

    #[test]
    fn a_scope_returns_the_unscoped_rows_that_fall_inside_it(
        repo in prop_oneof![Just(None), Just(Some("APP")), Just(Some("site")), Just(Some("work"))],
        since in prop_oneof![Just(None), Just(Some("2026-03-01T10:05:00.000Z")), Just(Some("2026-03-01T11:00:00.000Z")), Just(Some("2026-03-05T09:10:00.000Z"))],
        until in prop_oneof![Just(None), Just(Some("2026-03-01T10:15:00.250Z")), Just(Some("2026-03-05T09:07:00.500Z")), Just(Some("2026-02-01T00:00:00.000Z"))],
        only in prop_oneof![Just(vec![]), Just(vec!["aaaaaaaa"]), Just(vec!["bbbb", "cccccccc-0000"]), Just(vec!["dddd", "ses_0d43"])],
        copies in any::<bool>(),
        provider in prop_oneof![Just(None), Just(Some("claude")), Just(Some("agy")), Just(Some("opencode"))],
    ) {
        let root = mixed_corpus();
        let everything = root.open(with_copies());
        let scope = Scope {
            work: claude_code_manager_core::registry::WorkFilter {repo: repo.map(str::to_string),..Default::default()},
            provider: provider.map(str::to_string),
            since: since.map(str::to_string),
            until: until.map(str::to_string),
            sessions: only.iter().map(|s| s.to_string()).collect(),
            exclude: vec![],
            copies,
            workers: false, archived: Default::default(),
        };
        let rows = |s: &Sessions, query: &str| -> Vec<Vec<String>> {
            let t = sql::query(s.conn(), query, sql::TIME_LIMIT).unwrap();
            t.rows.iter().map(|r| r.iter().map(|v| format!("{v:?}")).collect()).collect()
        };
        // From the unscoped views: which sessions pass the filters, and which turns are copies.
        let inside = |ts: &str| since.is_none_or(|s| ts >= s) && until.is_none_or(|u| ts <= u);
        let text = |v: &str| v.trim_start_matches("Text(\"").trim_end_matches("\")").to_string();
        let cwd_of: std::collections::HashMap<String, String> =
            rows(&everything, "select sid, cwd from sessions").into_iter().map(|r| (text(&r[0]), text(&r[1]))).collect();
        let provider_of: std::collections::HashMap<String, String> =
            rows(&everything, "select sid, provider from sessions").into_iter().map(|r| (text(&r[0]), text(&r[1]))).collect();
        let passes = |sid: &str, cwd: &str| {
            repo.is_none_or(|p| cwd.split('/').any(|part|part.eq_ignore_ascii_case(p)))
                && (only.is_empty() || only.iter().any(|o| format!("{sid}-0000").starts_with(o)))
                && provider.is_none_or(|p| provider_of[sid] == p)
        };
        let copy: BTreeSet<(String, String)> =
            rows(&everything, "select sid, n from turns where copy").into_iter().map(|r| (text(&r[0]), r[1].clone())).collect();
        let visible = |sid: &str, n: &str, ts: &str| passes(sid, &cwd_of[sid]) && inside(ts) && (copies || !copy.contains(&(sid.to_string(), n.to_string())));
        let in_scope: BTreeSet<String> = rows(&everything, "select sid, n, ts from turns")
            .into_iter()
            .filter(|r| visible(&text(&r[0]), &r[1], &text(&r[2])))
            .map(|r| text(&r[0]))
            .collect();

        let scoped = root.open(scope);
        for view in ["turns", "prompts", "replies", "calls", "questions", "events"] {
            // An event before the first turn goes with that turn.
            let query = format!("select sid, coalesce(n, 1), ts, * from {view}");
            let mut expected: Vec<Vec<String>> = rows(&everything, &query)
                .into_iter()
                .filter(|r| in_scope.contains(&text(&r[0])) && visible(&text(&r[0]), &r[1], &text(&r[2])))
                .collect();
            let mut got = rows(&scoped, &query);
            expected.sort();
            got.sort();
            prop_assert_eq!(got, expected, "{}", view);
        }
        let listed: BTreeSet<String> = rows(&scoped, "select sid from sessions").into_iter().map(|r| text(&r[0])).collect();
        prop_assert_eq!(listed, in_scope);
    }
}
