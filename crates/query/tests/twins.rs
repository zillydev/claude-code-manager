//! The same conversation gives the same rows, whichever CLI recorded it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod kit;

use claude_code_manager_query::{report, sql, Scope, Sessions};
use kit::twins::twins;
use kit::*;

fn rows(s: &Sessions, query: &str) -> Vec<Vec<String>> {
    let t = sql::query(s.conn(), query, sql::TIME_LIMIT).unwrap();
    t.rows.iter().map(|r| r.iter().map(|v| format!("{v:?}")).collect()).collect()
}

fn one_provider(root: &Root, provider: &str) -> Sessions {
    root.open(Scope { provider: Some(provider.into()), ..Scope::default() })
}

#[test]
fn the_same_conversation_gives_the_same_rows_whichever_cli_recorded_it() {
    let root = twins();
    let [claude, agy, opencode] = ["claude", "agy", "opencode"].map(|cli| one_provider(&root, cli));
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
        assert_eq!(rows(&agy, query), rows(&claude, query), "agy: {query}");
        assert_eq!(rows(&opencode, query), rows(&claude, query), "opencode: {query}");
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
        8   user       0                                            0      0
        9   recap      0            8                               0      0
        10  assistant  0            8        gemini-4-neon  high    0      0       1019    50                    200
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
    insta::assert_snapshot!(q(&opencode, "select n, turn_kind as kind, interrupted, reply_n, model, effort, version, calls, failed, in_tok, out_tok, cache_write, cache_read from turns order by n"), @r"
        n   kind       interrupted  reply_n  model   effort  version  calls  failed  in_tok  out_tok  cache_write  cache_read
        1   user       0                                     2.6.7    0      0
        2   assistant  0            1        stub/m  high    2.6.7    3      1       400     60       0            160
        3   command    0                                     2.6.7    0      0
        4   user       0                                     2.6.7    0      0
        5   interrupt  1            4                        2.6.7    0      0
        6   user       0                                     2.6.7    0      0
        7   assistant  0            6        stub/m  high    2.6.7    2      0       300     45       0            120
        8   user       0                                     2.6.7    0      0
        9   recap      0            8                        2.6.7    0      0
        10  assistant  0            8        stub/m  high    2.6.7    0      0       100     15       0            40
        ");
    insta::assert_snapshot!(q(&opencode, "select sid, provider, workspace, title, turns, prompts, in_tok, out_tok, cache_write, cache_read, versions from sessions"), @r#"
        sid           provider  workspace  title                 turns  prompts  in_tok  out_tok  cache_write  cache_read  versions
        ses_0d43eb1c  opencode  app        Fix the failing test  10     5        1700    210      0            320         ["2.6.7"]
        "#);
    insta::assert_snapshot!(q(&opencode, "select at, op, tool, program, duration_ms, meta from calls order by n, k"), @r#"
        at                       op     tool      program     duration_ms  meta
        ses_0d43eb1c 4395ab8f.1  read   read                  500
        ses_0d43eb1c 4395ab8f.2  shell  shell     cargo test  500          {"exit_code":101}
        ses_0d43eb1c 4395ab8f.3  edit   edit                  500
        ses_0d43eb1c 1eb5480b.1  shell  shell     cargo test  500          {"exit_code":0}
        ses_0d43eb1c 1eb5480b.2  ask    question              500
        "#);
}

#[test]
fn every_report_finds_in_each_twin_what_it_finds_in_the_claude_one() {
    let root = twins();
    let claude = one_provider(&root, "claude");
    let stop = |s: &Sessions| rows(s, &format!("select stop, typed_next from ({})", report::find("stops").unwrap().sql));
    assert_eq!(stop(&claude), vec![vec!["Text(\"interrupt\")".to_string(), "Text(\"run it again, then ask me\")".to_string()]]);
    // Agy times every reply, the stopped one too, OpenCode each that ended by itself, and Claude Code none in this fixture.
    for (cli, timed) in [("agy", 5), ("opencode", 3)] {
        let twin = one_provider(&root, cli);
        for r in report::REPORTS.iter().filter(|r| r.name != "hooks") {
            let count = |s: &Sessions| sql::query(s.conn(), r.sql, sql::TIME_LIMIT).unwrap().rows.len();
            let want = if r.name == "slow" { timed } else { count(&claude) };
            assert_eq!(count(&twin), want, "{cli}: {}", r.name);
        }
        assert_eq!(stop(&twin), stop(&claude), "{cli}");
    }
}

#[test]
fn every_cli_answers_one_query() {
    let root = twins();
    let s = root.all();
    assert!(s.header.text(false).starts_with("3 sessions (1 claude · 1 agy · 1 opencode) · 15 prompts"), "{}", s.header.text(false));
    insta::assert_snapshot!(q(&s, "select provider, tool, program, count(*) n, sum(is_error) failed from commands group by 1, 2, 3 order by 1, 2, 3"), @r"
        provider  tool         program     n  failed
        agy       run_command  cargo test  2  1
        claude    Bash         cargo test  2  1
        opencode  shell        cargo test  2  1
        ");
    // Short ids are worked out across every CLI, and --session finds any.
    let sids = "sid           provider\naaaaaaaa-0    claude\naaaaaaaa-1    agy\nses_0d43eb1c  opencode\n";
    assert_eq!(q(&s, "select sid, provider from sessions order by sid"), sids);
    for (prefix, cli) in [("aaaaaaaa-1", "agy"), ("SES_0d43EB", "opencode")] {
        let only = root.open(Scope { sessions: vec![prefix.into()], ..Scope::default() });
        assert_eq!(q(&only, "select provider from sessions"), format!("provider\n{cli}\n"));
    }
    let err = Sessions::open(&root.roots(), &root.cache(), Scope { provider: Some("gemini".into()), ..Scope::default() }).err().unwrap();
    assert!(err.to_string().contains("--provider must be claude, agy, codex or opencode"), "{err}");
}

