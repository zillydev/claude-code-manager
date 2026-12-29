//! OpenCode sessions in the store, from the databases OpenCode 2.6.7 wrote (`crates/core/testdata/opencode/`): what each
//! view holds for them, what a fork copied, and a sync that reads again only what changed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod kit;

use std::collections::HashSet;
use std::path::PathBuf;

use rusqlite::Connection;

use claude_code_manager_core::store::opencode::ids::message_uuid;
use claude_code_manager_core::store::opencode::testkit::{sql as recorded, Store as OpenCode};
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_query::store::{Store, Synced};
use claude_code_manager_query::{check, report, sql, Scope, Sessions};
use kit::twins::{twins, AGY, OPENCODE, TEN};
use kit::{mixed_corpus, one, q, session_a, Root, A};

/// Recordings in one database, and the store made from it beside them.
struct Recorded {
    opencode: OpenCode,
    cache: PathBuf,
}

impl Recorded {
    fn of(names: &[&str]) -> Recorded {
        let opencode = OpenCode::of(names);
        Recorded { cache: opencode.home.state.join("ccm"), opencode }
    }

    fn roots(&self) -> Roots {
        Roots { opencode: Some(self.opencode.home.clone()), ..Roots::default() }
    }

    fn open(&self, scope: Scope) -> Sessions {
        Sessions::open(&self.roots(), &self.cache, scope).unwrap()
    }

    fn all(&self) -> Sessions {
        self.open(Scope::default())
    }

    fn copies(&self) -> Sessions {
        self.open(Scope { copies: true, ..Scope::default() })
    }

    /// The id of each session whose first column `query` gives.
    fn ids(&self, query: &str) -> Vec<String> {
        let mut found = self.opencode.writer.prepare(query).unwrap();
        found.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }
}

/// Each row's first column, and the four counts after it.
fn columns(conn: &Connection, query: &str) -> Vec<(String, [i64; 4])> {
    let count = |r: &rusqlite::Row, i: usize| r.get::<_, f64>(i).map(|n| n as i64);
    let mut rows = conn.prepare(query).unwrap();
    let rows = rows.query_map([], |r| Ok((r.get(0)?, [count(r, 1)?, count(r, 2)?, count(r, 3)?, count(r, 4)?]))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn titled(title: &str) -> String {
    format!("sid in (select sid from sessions where title = '{title}')")
}

#[test]
fn sessions_are_the_ones_a_user_can_name_and_their_subagents_are_children() {
    let r = Recorded::of(&["subagents", "multi"]);
    let s = r.all();
    insta::assert_snapshot!(q(&s, "select sid, title, cwd, turns, prompts, calls, subagents, child_calls, child_in_tok > 0 as child_used, started from sessions order by started"), @r"
    sid           title        cwd                 turns  prompts  calls  subagents  child_calls  child_used  started
    ses_d43dd33b  Stub title   /Users/dev/project  8      4        1      0          0            0           2026-12-28T10:12:07.142Z
    ses_d43dd318  My own name  /Users/dev/project  2      1        0      0          0            0           2026-12-28T10:12:07.423Z
    ses_d43dce4b  Parent       /Users/dev/project  8      2        1      2          2            1           2026-12-28T10:12:27.318Z
    ");
    insta::assert_snapshot!(q(&s, "select addr, child_kind as kind, parent, call_at, name, role, model, state, turns, calls, failed, in_tok, out_tok, cache_read from children order by addr"), @r"
    addr                       kind      parent        call_at  name        role     model   state  turns  calls  failed  in_tok  out_tok  cache_read
    ses_d43dce4b/ses_d43dce38  subagent  ses_d43dce3a  #2.1     Inner task  explore  stub/m  done   2      1      0       130     12       40
    ses_d43dce4b/ses_d43dce3a  subagent                #2.1     Outer task  general  stub/m  done   2      1      0       180     15       120
    ");
    insta::assert_snapshot!(q(&s, &format!("select at, op, summary, meta from calls where {}", titled("Parent"))), @r#"
    at                       op     summary     meta
    ses_d43dce4b 5b56b808.1  agent  Outer task  {"agentId":"ses_d43dce3a6ffeSW0vBdy2AU7nQA"}
    "#);
}

/// OpenCode counts a request on its session's own row as it is made, whatever becomes of the reply.
#[test]
fn a_sessions_tokens_are_opencodes_own_count_and_a_forks_hold_what_it_copied_too() {
    let mut compared = 0;
    for name in ["multi", "tools", "compacted", "reverts", "failures", "fork", "fork_midturn", "subagents", "legacy"] {
        let r = Recorded::of(&[name]);
        let s = r.copies();
        for (id, counted) in columns(s.conn(), "select id, in_tok, out_tok, cache_write, cache_read from sessions") {
            let own = format!("select id, tokens_input, tokens_output + tokens_reasoning, tokens_cache_write, tokens_cache_read from session_v2 where id = '{id}'");
            let copied = format!(
                "select '', total(in_tok), total(out_tok), total(cache_write), total(cache_read) from turns
                    where copy and sid in (select sid from sessions where id = '{id}')"
            );
            let (own, copied) = (columns(&r.opencode.writer, &own)[0].1, columns(s.conn(), &copied)[0].1);
            assert_eq!(counted, [0, 1, 2, 3].map(|i| own[i] + copied[i]), "{name}: {id}");
            compared += 1;
        }
    }
    assert_eq!(compared, 30);
}

/// OpenCode ends a copied message's id in the `_<seq>` it keeps, which says exactly what a fork copied.
#[test]
fn a_forks_copies_are_the_turns_opencode_copied_and_nothing_counts_twice() {
    for names in [&["fork"][..], &["fork_cuts"], &["fork_midturn"], &["compacted"]] {
        let r = Recorded::of(names);
        let s = r.copies();
        let own: HashSet<String> =
            r.ids("select id from session_message m where not m.id glob '*[_]' || m.seq").iter().map(|id| message_uuid(id).to_string()).collect();
        let mut turns = s.conn().prepare("select x.id, x.title, t.id, t.copy from turns t join sessions x using (sid) order by x.id, t.n").unwrap();
        let turns: Vec<(String, String, String, bool)> =
            turns.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect();
        let mut went_on = HashSet::new();
        for (session, title, turn, copy) in &turns {
            // A turn with no id, such as a compaction's summary, is its neighbours'.
            if !turn.is_empty() && own.iter().any(|id| id.starts_with(turn.as_str())) {
                went_on.insert(session);
            }
            assert_eq!(*copy, !went_on.contains(session), "{names:?}: {title}: {turn}");
        }
        assert!(turns.iter().any(|t| t.3), "{names:?} copies nothing");
        let once = r.all();
        let typed = "select count(*) from session_message m join session_v2 s on s.id = m.session_id
            where s.parent_id is null and m.type = 'user' and not m.id glob '*[_]' || m.seq";
        let typed: i64 = r.opencode.writer.query_row(typed, [], |r| r.get(0)).unwrap();
        assert_eq!(one(&once, "select count(*) from prompts where turn_kind = 'user'"), typed, "{names:?}");
    }
    let r = Recorded::of(&["fork"]);
    insta::assert_snapshot!(q(&r.copies(), "select sid, forked_from, copied, turns, prompts from sessions order by id"), @r"
    sid            forked_from    copied  turns  prompts
    ses_d43dce97   ses_d43dcebfa  6       8      4
    ses_d43dcebf6  ses_d43dcf06   6       6      3
    ses_d43dcebfa  ses_d43dcf06   4       6      3
    ses_d43dcf06                  0       6      3
    ");
    assert_eq!(one(&r.all(), "select count(*) from calls"), 1, "the one call, which three forks hold too");
}

/// The first fork was taken while its parent's second request ran. The next is of a subagent, whose turns count among its
/// session's children, and the last is of that one.
#[test]
fn a_fork_taken_mid_reply_or_of_a_subagent_counts_nothing_again() {
    let r = Recorded::of(&["fork_midturn"]);
    let s = r.all();
    insta::assert_snapshot!(q(&s, "select title, forked_from, copied, turns, child_calls, child_in_tok from sessions order by title"), @r"
    title                  forked_from   copied  turns  child_calls  child_in_tok
    Looks twice                          0       2      0            0
    Looks twice (fork #1)  ses_d4204ec1  2       4      0            0
    Sends someone                        0       4      1            120
    Work (fork #1)         ses_d4204dd6  2       4      0            0
    ");
    insta::assert_snapshot!(q(&s, "select x.title, p.text from prompts p join sessions x using (sid) order by p.ts"), @r"
    title                  text
    Looks twice            Look twice
    Looks twice (fork #1)  And here
    Sends someone          Send someone
    Work (fork #1)         Go on
    ");
    let calls = "select x.title, c.summary, t.in_tok from calls c join sessions x using (sid) join turns t using (sid, n) order by c.ts";
    insta::assert_snapshot!(q(&s, calls), @r"
    title          summary            in_tok
    Looks twice    echo one           180
    Looks twice    sleep 3; echo two  180
    Sends someone  Work               120
    ");
    let archive = |title: &str| {
        r.opencode.talk(&r.opencode.titled(title).id).archive();
        q(&r.all(), calls)
    };
    assert_eq!(archive("Work (fork #1)"), q(&s, calls), "its own fork holds the subagent's turns too");
    insta::assert_snapshot!(archive("Sends someone"), @r"
    title           summary            in_tok
    Looks twice     echo one           180
    Looks twice     sleep 3; echo two  180
    Work (fork #2)  echo child         120
    ");
}

#[test]
fn a_stop_is_a_turn_of_its_own_and_the_call_it_cut_no_failure() {
    let r = Recorded::of(&["failures"]);
    let s = r.all();
    let cut = titled("Stopped mid-tool");
    insta::assert_snapshot!(q(&s, &format!("select n, turn_kind as kind, interrupted, calls, failed from turns where {cut} order by n")), @r"
    n  kind       interrupted  calls  failed
    1  user       0            0      0
    2  assistant  0            1      0
    3  interrupt  1            0      0
    ");
    insta::assert_snapshot!(q(&s, &format!("select op, command, is_error, rejected, exit_code from commands where {cut}")), @r"
    op     command               is_error  rejected  exit_code
    shell  echo begun; sleep 30  1         1
    ");
    assert_eq!(one(&s, "select count(*) from failures"), 0);
    let stops = report::find("stops").unwrap().sql;
    insta::assert_snapshot!(q(&s, &format!("select stop, running, typed_next from ({stops})")), @r"
    stop       running                     typed_next
    declined   shell echo begun; sleep 30
    interrupt                              Carry on
    ");
    insta::assert_snapshot!(q(&s, &format!("select n, trigger, duration_ms from replies where {} order by n", titled("Stopped mid-text"))), @r"
    n  trigger  duration_ms
    1  prompt   21
    3  prompt
    6  prompt   23
    ");
}

/// The service's own end, its death and the user's Stop each cut a command, a permission request and a question.
#[test]
fn a_call_the_service_cut_is_no_choice_of_the_users() {
    let r = Recorded::of(&["cut_off"]);
    let s = r.all();
    let calls = |which: &str| {
        let which = format!("select sid, one_line(result_head, 80) as failed_with from {which}");
        q(&s, &format!("select x.title, c.failed_with from ({which}) c join sessions x using (sid) order by x.title"))
    };
    insta::assert_snapshot!(calls("failures"), @r"
    title              failed_with
    Command ended      Tool execution interrupted
    Command killed     Tool execution interrupted: shell
    Never resumed      Tool execution interrupted
    Permission ended   Permission request cancelled because the location shut down.
    Permission killed  Tool execution interrupted: shell
    Question ended     Interaction cancelled because the location shut down
    Question killed    Tool execution interrupted: question
    ");
    insta::assert_snapshot!(calls("calls where rejected"), @r"
    title               failed_with
    Command stopped     begun [full output saved to /Users/dev/data/opencode/shell/aeebf5680100901200c5…
    Permission stopped  Command interrupted by the user before it started.
    Question stopped    Tool execution interrupted
    ");
    let stops = report::find("stops").unwrap().sql;
    insta::assert_snapshot!(q(&s, &format!("select stop, running from ({stops}) order by running")), @r"
    stop      running
    declined  question Which?
    declined  shell echo asked
    declined  shell echo begun; sleep 30
    ");
}

#[test]
fn a_call_carries_what_it_did_how_it_ended_and_what_the_user_answered() {
    let r = Recorded::of(&["tools"]);
    let s = r.all();
    insta::assert_snapshot!(q(&s, "select tool, op, path, program, is_error, tool_failed, exit_code, rejected, duration_ms from calls order by sid, n, k"), @r"
    tool        op     path         program  is_error  tool_failed  exit_code  rejected  duration_ms
    patch       edit   added.txt             0         0                       0         5
    shell       shell               exit     1         1            3          0         75
    read        read   a.txt                 0         0                       0         2
    read        read   .                     0         0                       0         2
    read        read   dot.png               0         0                       0         8
    read        read   missing.txt           1         1                       0         3
    write       write  new.txt               0         0                       0         3
    edit        edit   a.txt                 0         0                       0         2
    edit        edit   a.txt                 1         1                       0         1
    glob                                     0         0                       0         11
    grep               .                     0         0                       0         8
    webfetch                                 0         0                       0         3
    skill                                    0         0                       0         2
    todowrite                                0         0                       0         1
    nosuchtool                               1         1                       0         1
    execute                                  0         0                       0         9
    shell       shell               yes      0         0            0          0         11
    shell       shell               echo     0         0            0          0         12
    shell       shell               echo     0         0            0          0         9
    question    ask                          0         0                       0         301
    question    ask                          1         1                       1         48
    ");
    insta::assert_snapshot!(q(&s, "select header, question, options, answer, rejected, wait_ms from questions order by n, k, q"), @r#"
    header  question       options         answer  rejected  wait_ms
    Colour  Which colour?  ["Red","Blue"]  Red     0         301
    Sizes   Which sizes?   ["S","L"]       S, L    0         301
    Go      Go on?         ["Yes"]                 1         48
    "#);
}

#[test]
fn a_compaction_and_each_finished_turn_are_events_and_every_report_runs() {
    let r = Recorded::of(&["compacted", "multi"]);
    let s = r.all();
    let of = |title: &str| q(&s, &format!("select n, type, data from events where {} order by n, type", titled(title)));
    insta::assert_snapshot!(of("Compacted"), @r#"
    n  type           data
    2  turn_duration  {"durationMs":53}
    4  turn_duration  {"durationMs":32}
    5  compaction     {"trigger":"manual","preTokens":100,"postTokens":null,"durationMs":null}
    6  turn_duration  {"durationMs":9}
    8  turn_duration  {"durationMs":40}
    "#);
    insta::assert_snapshot!(of("Compaction failed"), @r#"
    n  type           data
    2  turn_duration  {"durationMs":26}
    3  turn_duration  {"durationMs":10}
    "#);
    insta::assert_snapshot!(q(&s, &format!("select n, turn_kind as kind, one_line(text, 20) as text from turns where {} and n between 4 and 7", titled("Compacted"))), @r"
    n  kind       text
    4  assistant  Two.
    5  command    /compact
    6  recap      ## Objective - Talk …
    7  user       After
    ");
    insta::assert_snapshot!(q(&s, "select n, model, effort from turns where turn_kind = 'assistant' and sid in (select sid from sessions where title = 'Stub title') order by n"), @r"
    n  model   effort
    2  stub/m
    4  stub/m
    6  stub/m  high
    8  stub/n
    ");
    for r in report::REPORTS {
        sql::query(s.conn(), r.sql, sql::TIME_LIMIT).unwrap_or_else(|e| panic!("report {}: {e}", r.name));
    }
}

/// Every session's rows are in one file, so what that file's own stamp says would read them all again.
#[test]
fn a_change_to_one_session_or_its_subagent_reads_that_session_alone() {
    let r = Recorded::of(&["subagents", "multi"]);
    let mut store = Store::open(&r.roots(), &r.cache).unwrap();
    assert_eq!(store.sync().unwrap(), Synced { read: 3, removed: 0 });
    assert_eq!(store.sync().unwrap(), Synced::default());
    let (parent, inner) = ("ses_d43dce4bbffedzAu3d91CrMvpX", "ses_d43dce38bffeL2aWYYvmDHe0FW");
    let mut changed = |by: &dyn Fn()| {
        by();
        let synced = store.sync().unwrap();
        (synced, store.sync().unwrap())
    };
    let one = (Synced { read: 1, removed: 0 }, Synced::default());
    assert_eq!(changed(&|| { r.opencode.talk(parent).user("more"); }), one);
    assert_eq!(changed(&|| { r.opencode.talk(inner).user("more"); }), one, "a subagent's subagent is in its rows too");
    assert_eq!(changed(&|| { r.opencode.talk(parent).rename("Other"); }), one);
    assert_eq!(changed(&|| { r.opencode.talk(parent).archive(); }), (Synced { read: 0, removed: 1 }, Synced::default()));
    let viewed = "update session_v2 set time_viewed = 1; update project set time_updated = 1";
    assert_eq!(changed(&|| r.opencode.writer.execute_batch(viewed).unwrap()).0, Synced::default(), "the file changed, and no session");
}

#[test]
fn a_database_that_cannot_be_read_says_why_and_leaves_the_other_clis_sessions() {
    let root = Root::new();
    root.write(A, &session_a());
    let db = root.opencode().home.db;
    let first = root.all();
    assert_eq!((first.header.sessions, first.header.unreadable), (1, 0), "a database with no session in it");
    drop(first);
    let broken = |root: &Root| {
        let s = root.all();
        let errors = Store::open(&root.roots(), &root.cache()).unwrap().info().unwrap().errors;
        assert_eq!((s.header.sessions, s.header.unreadable), (1, 1));
        assert!(s.header.text(false).contains("failed to load: 1 session · list them: ccm sessions cache --errors"), "{}", s.header.text(false));
        let [(path, why)] = errors.as_slice() else { panic!("{errors:?}") };
        assert_eq!(path, &db.to_string_lossy());
        why.clone()
    };
    let opencode = root.opencode();
    opencode.writer.execute_batch("alter table session_v2 rename column time_busy to busy_since").unwrap();
    assert!(broken(&root).ends_with("is from an OpenCode this ccm can't read (no such column: s.time_busy)"), "{}", broken(&root));
    let mut store = Store::open(&root.roots(), &root.cache()).unwrap();
    assert_eq!(store.sync().unwrap(), Synced::default(), "the same failure is stored once");
    opencode.writer.execute_batch("delete from migration").unwrap();
    assert!(broken(&root).ends_with("is from an older OpenCode: open OpenCode once to update it"), "{}", broken(&root));
    opencode.writer.execute_batch("alter table session_v2 rename column busy_since to time_busy").unwrap();
    opencode.writer.execute_batch(&recorded("whole")).unwrap();
    let mended = root.all();
    assert_eq!((mended.header.sessions, mended.header.unreadable), (2, 0));
}

#[test]
fn a_quote_is_checked_under_any_spelling_of_its_session_and_in_its_subagents() {
    let root = mixed_corpus();
    let s = root.all();
    let lines = [
        ("ses_0d43eb1c #3", "take theirs"),
        ("SES_0D43EB1C2FFEabcdefghijklmn #2", "Conflict in lib.rs."),
        ("ses_0d43 #1", "take theirs"),
        ("ses_0d43eb1c/ses_0d43eb1c0 #2", "It builds."),
    ];
    let file: String = lines.map(|(addr, quote)| serde_json::json!({ "addr": addr, "quote": quote }).to_string() + "\n").concat();
    let checked = check::check(&mut check::Sources::new(s.conn(), &root.roots()), &file).unwrap();
    use check::Status::{Ambiguous, Ok};
    let found: Vec<_> = checked.results.into_iter().map(|(_, status)| status).collect();
    assert_eq!(found, [Ok, Ok, Ambiguous, Ok], "{}", checked.report);
}

#[test]
fn an_opencode_worker_belongs_to_the_session_that_spawned_it_and_owns_the_ones_it_did() {
    let root = twins();
    let s = root.open_spawned(Scope::default(), &[(OPENCODE, A), (AGY, OPENCODE)]);
    assert_eq!(q(&s, "select sid, workers from sessions"), "sid         workers\naaaaaaaa-0  2\n");
    insta::assert_snapshot!(q(&s, "select addr, provider, child_kind as kind, parent, name, model, turns, calls, failed, duration_ms from children order by addr"), @r"
    addr          provider  kind            parent        name                  model          turns  calls  failed  duration_ms
    aaaaaaaa-1    agy       spawned_worker  ses_0d43eb1c  anything left?        gemini-4-neon  10     5      1       160000
    ses_0d43eb1c  opencode  spawned_worker                Fix the failing test  stub/m         10     5      1       12000
    ");
}

/// Workers started together store their turns in the same millisecond.
#[test]
fn different_turns_of_one_millisecond_are_no_copies() {
    let root = Root::new();
    let store = root.opencode();
    for (id, prompt) in [(OPENCODE, "lint it"), ("ses_0d43eb1c1ffeZyXwVuTsRqPoNm", "test it")] {
        store.begin(id, "/work/app", TEN).user(prompt).reply(&format!("Will {prompt}."), &[]).idle("succeeded");
    }
    let s = root.all();
    assert_eq!((one(&s, "select sum(turns) from sessions"), one(&s, "select count(*) from turns")), (4, 4));
}
