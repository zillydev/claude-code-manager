//! Sessions an agent spawned as workers: folded into the session that owns them unless asked for, and searched with it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod kit;

use claude_code_manager_core::session::reader::find::{pattern, Fields, Query};
use claude_code_manager_core::store::agy::testkit::Fixture;
use claude_code_manager_query::store::Store;
use claude_code_manager_query::{family, find, list, out, out::Zone, report, rows, Scope, Sessions};
use kit::*;
use serde_json::json;

const LEAD: &str = "11111111-0000-0000-0000-000000000001";
const DEEP: &str = "22222222-0000-0000-0000-000000000002";
const AGY: &str = "33333333-0000-0000-0000-000000000003";
const LOST: &str = "44444444-0000-0000-0000-000000000004";
const GONE: &str = "99999999-0000-0000-0000-000000000009";
/// `A` spawned `LEAD` and `AGY`, `LEAD` spawned `DEEP`, and `LOST`'s parent is no longer on disk.
const SPAWNED: &[(&str, &str)] = &[(LEAD, A), (DEEP, LEAD), (AGY, A), (LOST, GONE)];

/// Each starts at an hour of its own: turns alike to the millisecond are copies of one another.
fn worker(hour: u32, prompt: &str) -> Lines {
    let mut l = Lines::new("/work/fam");
    l.at(&format!("2026-03-02T{hour:02}:00:00Z"))
        .user("f1", prompt)
        .assistant("f2", "msg_f1", "Testing.", &[("ft1", "Bash", json!({ "command": "go test ./..." }))])
        .result("f3", "ft1", "FAIL", true)
        .assistant("f4", "msg_f2", "Done.", &[])
        .system("f5", json!({ "subtype": "turn_duration", "durationMs": 60000, "messageCount": 4 }));
    l
}

fn fleet() -> Root {
    let root = Root::new();
    root.write(A, &session_a());
    root.write(LEAD, &worker(10, "lead the zebra work"));
    root.write(DEEP, &worker(12, "count the zebra stripes"));
    root.write(LOST, &worker(13, "find the lost zebra"));
    let mut f = Fixture::new(&root.agy(), uuid::Uuid::parse_str(AGY).unwrap(), "/work/app");
    f.start = "2026-03-02T11:00:00Z".parse().unwrap();
    f.user("paint the zebra").planner("", &[("run_command", json!({ "CommandLine": "make paint" }))]).failed_result("make: *** no rule").planner("Painted.", &[]);
    f.write();
    root
}

fn workers() -> Scope {
    Scope { workers: true, ..Scope::default() }
}

fn named(ids: &[&str]) -> Scope {
    Scope { sessions: ids.iter().map(|s| s.to_string()).collect(), ..Scope::default() }
}

fn sids(s: &Sessions) -> Vec<String> {
    let mut q = s.conn().prepare("select sid from sessions order by sid").unwrap();
    let rows = q.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

fn zebra() -> Query {
    Query { re: pattern("zebra", true, false).unwrap(), fields: Fields::ALL, user_side: None, tool: None, op: None, max: usize::MAX }
}

fn tree(s: &Sessions) -> find::Found {
    find::search_with(s.conn(), &zebra(), s.scope.copies, &find::Options { tree: true, ..Default::default() }).unwrap()
}

fn found(s: &Sessions) -> Vec<String> {
    let mut sids: Vec<String> = tree(s).sessions.iter().filter(|d| !d.hits.is_empty()).map(|d| d.session.sid.clone()).collect();
    sids.sort();
    sids
}

#[test]
fn a_worker_is_in_the_top_level_views_only_when_asked_for_or_named() {
    let root = fleet();
    let s = root.open_spawned(Scope::default(), SPAWNED);
    assert_eq!(sids(&s), ["aaaaaaaa"]);
    for view in ["turns", "prompts", "replies", "calls", "questions", "events", "commands", "failures"] {
        assert_eq!(one(&s, &format!("select count(*) from {view} where sid <> 'aaaaaaaa'")), 0, "{view}");
    }
    let header = s.header.text(false);
    assert!(header.starts_with("1 session · "), "{header}");
    assert!(header.contains("\nchildren: 0 agents, 3 spawned workers, 0 workflow runs in the children and workflows views · "), "{header}");
    assert!(header.ends_with("\ntop-level views skip 4 spawned workers · include them: --workers\n"), "{header}");

    let s = root.open_spawned(workers(), SPAWNED);
    assert_eq!(sids(&s).len(), 5);
    assert_eq!((s.header.included_workers, s.header.excluded_workers), (4, 0));
    assert!(s.header.text(false).starts_with("5 sessions (4 claude · 1 agy; 4 spawned workers) · "), "{}", s.header.text(false));
    assert_eq!(
        q(&s, "select sid, workers, spawned_by, spawn_root from sessions order by sid"),
        "\
sid       workers  spawned_by  spawn_root
11111111  0        aaaaaaaa    aaaaaaaa
22222222  0        11111111    aaaaaaaa
33333333  0        aaaaaaaa    aaaaaaaa
44444444  0        99999999    99999999
aaaaaaaa  3
"
    );

    let s = root.open_spawned(named(&["2222"]), SPAWNED);
    assert_eq!(sids(&s), ["22222222"]);
    assert_eq!((s.header.included_workers, s.header.excluded_workers), (1, 0));
    assert_eq!(sids(&root.open_spawned(Scope { exclude: vec!["2222".into()], ..named(&["2222", "aaaa"]) }, SPAWNED)), ["aaaaaaaa"]);
    assert_eq!(sids(&root.all()).len(), 5, "without a record of spawns every session is its own");
}

#[test]
fn the_header_counts_only_the_workers_every_other_filter_would_keep() {
    let root = fleet();
    let skipped = |scope: Scope| {
        let s = root.open_spawned(scope, SPAWNED);
        (s.header.sessions, s.header.excluded_workers, s.header.unreached_workers)
    };
    assert_eq!(skipped(Scope::default()), (1, 4, 1));
    assert_eq!(skipped(Scope { provider: Some("agy".into()), ..Scope::default() }), (0, 1, 1));
    assert_eq!(skipped(Scope { exclude: vec!["2222".into()], ..Scope::default() }), (1, 3, 1));
    assert_eq!(skipped(Scope { until: Some("2026-03-01T23:00:00.000Z".into()), ..Scope::default() }), (1, 0, 0));
    assert_eq!(skipped(named(&["aaaa"])), (1, 0, 0));

    let s = root.open_spawned(Scope { provider: Some("agy".into()), ..Scope::default() }, SPAWNED);
    assert_eq!(s.header.text(false), "0 sessions · 0 prompts · 0 calls, 0 failed\ntop-level views skip 1 spawned worker · include them: --workers\n");
    assert!(s.header.coverage(true).contains("not searched: 1 spawned worker whose owner is outside the scope"), "{}", s.header.coverage(true));
}

/// Sync the store with session `id` failing to load.
fn sync_without(root: &Root, id: &'static str) {
    let mut st = Store::open(&root.roots(), &root.cache()).unwrap();
    st.sync_with(&move |source: rows::Source<'_>| {
        if matches!(&source, rows::Source::Claude { session, .. } if session.id.to_string() == id) {
            panic!("unreadable");
        }
        rows::of(source)
    })
    .unwrap();
}

#[test]
fn a_worker_that_failed_to_load_is_reported_and_adds_to_nothing() {
    let root = fleet();
    sync_without(&root, DEEP);
    let s = root.open_spawned(Scope::default(), SPAWNED);
    assert_eq!((s.header.excluded_workers, s.header.spawned_workers, s.header.unreadable), (3, 2, 1));
    assert_eq!(one(&s, "select workers from sessions where sid = 'aaaaaaaa'"), 2);
}

#[test]
fn an_owner_named_outright_reports_the_workers_below_it_that_failed_to_load() {
    let root = fleet();
    sync_without(&root, DEEP);
    let unreadable = |scope: Scope| {
        let s = root.open_spawned(scope, SPAWNED);
        let line = "failed to load: 1 session · list them: ccm sessions cache --errors\n";
        for tree in [false, true] {
            assert_eq!(s.header.coverage(tree).contains(line), s.header.unreadable == 1, "{}", s.header.coverage(tree));
        }
        s.header.unreadable
    };
    assert_eq!(unreadable(named(&["aaaa"])), 1);
    assert_eq!(unreadable(named(&["aaaa", "2222"])), 1, "one named beside its owner counts once");
    assert_eq!(unreadable(Scope { workers: true, ..named(&["aaaa"]) }), 1);
    assert_eq!(unreadable(Scope { until: Some("2026-03-01T23:00:00.000Z".into()), ..named(&["aaaa"]) }), 1, "time filters apply to owners");
    assert_eq!(unreadable(Scope { exclude: vec!["2222".into()], ..named(&["aaaa"]) }), 0);
    assert_eq!(unreadable(named(&["4444"])), 0, "another session's worker is not this one's");
}

#[test]
fn an_owner_s_children_and_rollups_hold_every_worker_below_it_once() {
    let root = fleet();
    let s = root.open_spawned(Scope::default(), SPAWNED);
    assert_eq!(
        q(&s, "select sid, addr, provider, workspace, child, parent, workflow, call_at, name, role, model, state, turns, calls, failed, out_tok, duration_ms from children where provider = 'claude' order by addr"),
        "\
sid       addr      provider  workspace  child     parent    workflow  call_at  name                     role  model        state  turns  calls  failed  out_tok  duration_ms
aaaaaaaa  11111111  claude    app        11111111                               lead the zebra work            claude-test         2      1      1       200      60000
aaaaaaaa  22222222  claude    app        22222222  11111111                     count the zebra stripes        claude-test         2      1      1       200      60000
"
    );
    assert_eq!(one(&s, "select count(*) from children where addr = '33333333' and provider = 'agy' and child_kind = 'spawned_worker'"), 1);
    assert_eq!(q(&s, "select workers, child_calls, child_failed from sessions"), "workers  child_calls  child_failed\n3        3            3\n");
    let delegation = q(&s, report::find("delegation").unwrap().sql);
    assert!(delegation.lines().nth(1).unwrap().starts_with("spawned_worker  3       3      3 "), "{delegation}");

    let all = root.open_spawned(workers(), SPAWNED);
    assert_eq!(one(&all, "select sum(child_calls) from sessions"), 3, "a worker between the two rolls nothing up");
    for sum in ["calls", "failed", "in_tok", "out_tok"] {
        let children = one(&all, &format!("select sum({sum}) from children"));
        assert_eq!(one(&all, &format!("select sum(child_{sum}) from sessions")), children, "{sum}");
    }
}

#[test]
fn a_forked_worker_adds_only_the_work_it_did_not_copy_unless_copies_are_asked_for() {
    let root = Root::new();
    root.write(A, &session_a());
    root.write(B, &session_b(&session_a()));
    let counted = |copies: bool| {
        let s = root.open_spawned(Scope { copies, ..Scope::default() }, &[(B, A)]);
        let columns = "turns, calls, failed, in_tok, out_tok, cache_write, cache_read, duration_ms";
        let children = q(&s, &format!("select {columns} from children"));
        assert_eq!(
            q(&s, "select child_calls calls, child_failed failed, child_in_tok in_tok, child_out_tok out_tok from sessions"),
            q(&s, "select calls, failed, in_tok, out_tok from children"),
            "the owner's rollup is its one child"
        );
        assert_eq!(q(&s, "select sum(calls) calls, sum(failed) failed, sum(out_tok) out_tok from children"), {
            let delegation = report::find("delegation").unwrap().sql;
            q(&s, &format!("select calls, failed, out_tok from ({delegation})"))
        });
        assert_eq!(family::failures(s.conn()).unwrap(), 0);
        assert_eq!(one(&s, "select count(*) from child_errors"), one(&s, "select failed from children"), "as report failures --tree counts them");
        let own = root.open_spawned(Scope { copies, ..named(&[B]) }, &[]);
        let sums = "count(*) turns, sum(calls) calls, sum(failed) failed, sum(in_tok) in_tok, sum(out_tok) out_tok, sum(cache_write) cache_write, sum(cache_read) cache_read";
        assert_eq!(q(&own, &format!("select {sums}, (select sum(duration_ms) from replies) duration_ms from turns")), children, "as its own turns count");
        children
    };
    insta::assert_snapshot!(counted(false), @r"
        turns  calls  failed  in_tok  out_tok  cache_write  cache_read  duration_ms
        2      2      0       30      300      15           3000
        ");
    insta::assert_snapshot!(counted(true), @r"
        turns  calls  failed  in_tok  out_tok  cache_write  cache_read  duration_ms
        4      5      1       60      600      30           6000        425000
        ");
}

#[test]
fn workers_join_the_children_a_cli_records_itself() {
    let root = family_corpus();
    let before = one(&root.all(), "select child_calls from sessions where sid = 'eeeeeeee'");
    root.write(LEAD, &worker(14, "lead"));
    let s = root.open_spawned(Scope::default(), &[(LEAD, E)]);
    assert_eq!(one(&s, "select child_calls from sessions where sid = 'eeeeeeee'"), before + 1);
    assert_eq!(one(&s, "select count(*) from children where sid = 'eeeeeeee'"), 6);
    assert!(s.header.text(false).contains("children: 7 agents, 1 spawned worker, 1 workflow run in"), "{}", s.header.text(false));
}

#[test]
fn a_cycle_keeps_one_session_at_the_top_that_owns_the_rest() {
    let root = fleet();
    let s = root.open_spawned(workers(), &[(LEAD, DEEP), (DEEP, LEAD), (LOST, DEEP), (A, A)]);
    assert_eq!(
        q(&s, "select sid, workers, spawned_by, spawn_root from sessions where sid <> '33333333' order by sid"),
        "\
sid       workers  spawned_by  spawn_root
11111111  2
22222222  0        11111111    11111111
44444444  0        22222222    11111111
aaaaaaaa  0
"
    );
}

#[test]
fn the_list_counts_an_owner_s_workers_and_names_who_spawned_a_worker() {
    let root = fleet();
    let listed = |scope: Scope| {
        let s = root.open_spawned(scope, SPAWNED);
        let rows = list::rows(s.conn(), list::Sort::Recent).unwrap();
        let (columns, entries) = list::entries(&rows, Zone::Utc);
        (columns + &entries.iter().map(|e| e.text.as_str()).collect::<String>(), list::json(&rows))
    };
    let (text, json) = listed(Scope::default());
    insta::assert_snapshot!(text, @r"
        sid       provider  last active  prompts  calls  failed  workers  read        workspace  title
        aaaaaaaa  claude    03-01 10:16        3      6       2        3  ~288 tok    app        run the whole suite first, then ask me how to commit
        ");
    assert_eq!((&json[0]["workers"], &json[0]["spawned_by"], &json[0]["spawn_root"]), (&json!(3), &json!(null), &json!(null)));
    let (text, json) = listed(named(&["aaaa", "2222"]));
    insta::assert_snapshot!(text, @r"
        sid       provider  last active  prompts  calls  failed  workers  spawned by  read        workspace  title
        22222222  claude    03-02 12:01        1      1       1        0  11111111    ~42 tok     fam        count the zebra stripes
        aaaaaaaa  claude    03-01 10:16        3      6       2        3  -           ~288 tok    app        run the whole suite first, then ask me how to commit
        ");
    assert_eq!((&json[0]["spawned_by"], &json[0]["spawn_root"]), (&json!("11111111"), &json!("aaaaaaaa")));
}

#[test]
fn a_title_starts_under_its_heading_whatever_the_workspaces_are_called() {
    let root = Root::new();
    let long = "01a2c801-9d8b-76b0-abfc-b329c0d848de";
    for (hour, id, name) in [(10, LEAD, "fam"), (11, DEEP, long), (12, LOST, "zoë")] {
        let mut l = Lines::new(&format!("/work/{name}"));
        l.at(&format!("2026-03-02T{hour}:00:00Z")).user("f1", "count the stripes");
        root.write(id, &l);
    }
    let s = root.all();
    let (columns, entries) = list::entries(&list::rows(s.conn(), list::Sort::Recent).unwrap(), Zone::Utc);
    let at = |line: &str, what: &str| line.split_once(what).unwrap().0.chars().count();
    assert!(entries.iter().any(|e| e.text.contains(long)), "{entries:?}");
    for e in &entries {
        assert_eq!(at(&e.text, "count the stripes"), at(&columns, "title"), "{columns}{}", e.text);
    }
}

#[test]
fn columns_after_a_name_line_up_by_the_cells_it_takes_on_a_terminal() {
    let root = Root::new();
    // Each with the cells it takes: wide characters, a name macOS decomposed, and an emoji joined from three.
    let names = [(LEAD, "日本語", 6), (DEEP, "zoe\u{308}", 3), (LOST, "👩\u{200d}🚀 lab", 6), (AGY, "a-long-workspace", 16)];
    for (hour, (id, name, _)) in names.iter().enumerate() {
        let mut l = Lines::new(&format!("/work/{name}"));
        l.at(&format!("2026-03-02T1{hour}:00:00Z")).user("f1", "count the zebra");
        root.write(id, &l);
    }
    let s = root.all();
    let listed: String = list::entries(&list::rows(s.conn(), list::Sort::Recent).unwrap(), Zone::Utc).1.into_iter().map(|e| e.text).collect();
    let totals = find::search(s.conn(), &zebra(), false).unwrap().totals(false, Zone::Utc);
    let table = q(&s, "select label, 'next' as n from sessions");
    for (_, name, cells) in names {
        let pad = " ".repeat(16 - cells);
        for (text, next) in [(&listed, "count the zebra"), (&totals, "1 in 1 session"), (&table, "next")] {
            assert!(text.contains(&format!("{name}{pad}  {next}\n")), "{name}:\n{text}");
        }
    }
}

#[test]
fn a_tree_search_reads_each_worker_once_and_selects_its_owner() {
    let root = fleet();
    let s = root.open_spawned(Scope::default(), SPAWNED);
    assert!(find::search(s.conn(), &zebra(), false).unwrap().sessions.is_empty());
    assert_eq!(found(&s), ["11111111", "22222222", "33333333"]);
    let hits = tree(&s);
    assert!(hits.summary("zebra").contains("3 documents across 1 session "), "{}", hits.summary("zebra"));
    assert!(hits.sessions.iter().all(|d| d.session.id == A), "a selection names the owner");
    let agy = hits.sessions.iter().find(|d| d.session.sid == "33333333").unwrap();
    assert_eq!(agy.session.provider, "agy");

    assert_eq!(found(&root.open_spawned(workers(), SPAWNED)), ["11111111", "22222222", "33333333", "44444444"]);
    assert_eq!(found(&root.open_spawned(named(&["aaaa", "2222"]), SPAWNED)), ["11111111", "22222222", "33333333"]);
    let early = Scope { until: Some("2026-03-01T23:00:00.000Z".into()), ..Scope::default() };
    assert_eq!(found(&root.open_spawned(early, SPAWNED)), ["11111111", "22222222", "33333333"], "time filters apply to owners");
}

#[test]
fn the_tree_failures_hold_each_worker_s_failed_calls_once() {
    let root = fleet();
    let errors = |scope: Scope| {
        let s = root.open_spawned(scope, SPAWNED);
        assert_eq!(family::failures(s.conn()).unwrap(), 0);
        q(&s, "select sid, at, program from child_errors where at not like '33333333%' order by at") + &one(&s, "select count(*) from child_errors").to_string()
    };
    assert_eq!(
        errors(Scope::default()),
        "sid       at                   program\naaaaaaaa  11111111 f2f2f2f2.1  go test\naaaaaaaa  22222222 f2f2f2f2.1  go test\n3"
    );
    assert!(errors(workers()).ends_with("(no rows)\n0"), "{}", errors(workers()));
    let s = root.open_spawned(workers(), SPAWNED);
    assert_eq!(one(&s, "select count(*) from failures where sid <> 'aaaaaaaa'"), 4);
}

#[test]
fn a_tree_reaches_the_agents_a_worker_started_and_skips_the_turns_it_copied() {
    let root = family_corpus();
    root.write(A, &session_a());
    root.write(B, &session_b(&session_a()));
    let spawned = [(E, A), (B, A)];
    let s = root.open_spawned(named(&["aaaa"]), &spawned);
    let query = Query { re: pattern("Find the callers|fix the failing test", false, false).unwrap(), ..zebra() };
    let opts = find::Options { tree: true, ..Default::default() };
    let hits = find::search_with(s.conn(), &query, false, &opts).unwrap();
    let at: Vec<&str> = hits.sessions.iter().filter(|d| !d.hits.is_empty()).map(|d| d.session.sid.as_str()).collect();
    assert_eq!(at, ["aaaaaaaa", "eeeeeeee/a1111111"]);

    assert_eq!(family::failures(s.conn()).unwrap(), 0);
    assert_eq!(one(&s, "select count(*) from child_errors where at like 'eeeeeeee/%' and sid = 'aaaaaaaa'"), 4);
    assert_eq!(one(&s, "select count(*) from child_errors where at like 'bbbbbbbb%'"), 0, "the fork's one failure is the owner's own");
}

#[test]
fn a_tree_reads_the_workers_of_an_owner_that_failed_to_load() {
    let root = fleet();
    sync_without(&root, A);
    let s = root.open_spawned(Scope::default(), &SPAWNED[..3]);
    assert_eq!((s.header.unreadable, s.header.spawned_workers, s.header.unreached_workers), (1, 3, 0));
    let hits = tree(&s);
    let entries = hits.entries(1, Zone::Utc, &|sid| sid.to_string());
    let order: Vec<&str> = entries.iter().map(|e| e.cursor.as_str()).collect();
    assert_eq!(order, ["44444444", "11111111", "33333333", "22222222"], "sessions that loaded, then the workers left over, oldest first");
    for (i, e) in entries.iter().enumerate() {
        let rest = out::resume(&entries, Some(&e.cursor)).unwrap();
        assert_eq!(rest.iter().map(|e| e.cursor.as_str()).collect::<Vec<_>>(), order[i + 1..], "a page after {} misses and repeats nothing", e.cursor);
    }
    assert!(hits.summary("zebra").contains("4 documents across 2 sessions "), "{}", hits.summary("zebra"));
    assert!(hits.sessions.iter().filter(|d| d.session.sid != "44444444").all(|d| d.session.id == A), "a selection still names the owner");
    assert_eq!(family::failures(s.conn()).unwrap(), 0);
    assert_eq!(one(&s, "select count(*) from child_errors where sid = 'aaaaaaaa'"), 3);
}

#[test]
fn the_agents_of_an_unreadable_owner_s_worker_fail_under_that_owner() {
    let root = family_corpus();
    root.write(A, &session_a());
    sync_without(&root, A);
    let s = root.open_spawned(named(&["aaaa"]), &[(E, A)]);
    let query = Query { re: pattern("Find the callers", true, false).unwrap(), ..zebra() };
    let hits = find::search_with(s.conn(), &query, false, &find::Options { tree: true, ..Default::default() }).unwrap();
    assert_eq!(hits.sessions.iter().map(|d| d.session.sid.as_str()).collect::<Vec<_>>(), ["eeeeeeee/a1111111"]);
    assert_eq!(family::failures(s.conn()).unwrap(), 0);
    assert_eq!(q(&s, "select sid, count(*) n from child_errors group by sid"), "sid       n\naaaaaaaa  4\n");
}

#[test]
fn an_excluded_worker_leaves_its_owner_s_children_rollups_and_trees_but_not_the_workers_it_spawned() {
    let root = fleet();
    let without = |id: &str| root.open_spawned(Scope { exclude: vec![id.into()], ..Scope::default() }, SPAWNED);
    let s = without(LEAD);
    assert_eq!(found(&s), ["22222222", "33333333"]);
    assert_eq!(
        q(&s, "select addr, parent, child_kind as kind from children order by addr"),
        "addr      parent    kind\n22222222  11111111  spawned_worker\n33333333            spawned_worker\n",
        "a worker the excluded one spawned still belongs to the owner at the top"
    );
    assert_eq!(q(&s, "select workers, child_calls, child_failed from sessions"), "workers  child_calls  child_failed\n2        2            2\n");
    for sum in ["in_tok", "out_tok"] {
        assert_eq!(one(&s, &format!("select child_{sum} from sessions")), one(&s, &format!("select sum({sum}) from children")), "{sum}");
    }
    assert_eq!((s.header.spawned_workers, s.header.excluded_workers), (2, 3));
    assert_eq!(family::failures(s.conn()).unwrap(), 0);
    assert_eq!(one(&s, "select count(*) from child_errors"), 2);
    assert_eq!(one(&s, "select count(*) from child_errors where at like '11111111%'"), 0);

    let family = family_corpus();
    family.write(A, &session_a());
    let s = family.open_spawned(Scope { exclude: vec![E.into()], ..named(&["aaaa"]) }, &[(E, A)]);
    assert_eq!(family::failures(s.conn()).unwrap(), 0);
    assert_eq!(one(&s, "select count(*) from child_errors"), 0, "nor are the agents it started read");
}

#[test]
fn an_archived_owner_takes_its_workers_with_it_and_only_where_the_scope_asks() {
    use claude_code_manager_core::store::session_meta::Marks;
    use claude_code_manager_query::Archived;
    let root = fleet();
    let ms = |ts: &str| ts.parse::<chrono::DateTime<chrono::Utc>>().unwrap().timestamp_millis() as u64;
    let marks = |at: u64| Marks { archived: [(A.to_string(), at)].into(), promoted: [AGY.to_string()].into() };
    let open = |archived, workers, sessions: &[&str], at| {
        let scope = Scope { archived, workers, ..named(sessions) };
        root.open_marked(scope, SPAWNED, &marks(at))
    };
    let late = ms("2027-01-01T00:00:00Z");
    let count = |s: &Sessions| s.header.archived;
    assert_eq!(sids(&open(Archived::Included, false, &[], late)), ["aaaaaaaa"], "every other command reads it");
    let hidden = open(Archived::LeftOut, false, &[], late);
    assert!(sids(&hidden).is_empty() && count(&hidden) == 1);
    assert!(hidden.header.text(false).contains("\nleft out: 1 archived session · include them: --all\n"), "{}", hidden.header.text(false));
    assert_eq!(sids(&open(Archived::LeftOut, true, &[], late)), ["33333333", "44444444"], "a kept worker and a stranger's stay");
    assert_eq!(sids(&open(Archived::Only, true, &[], late)), ["11111111", "22222222", "aaaaaaaa"]);
    assert_eq!(sids(&open(Archived::LeftOut, false, &["aaaa"], late)), ["aaaaaaaa"], "one named outright is there");
    let rows = list::rows(open(Archived::Included, false, &[], late).conn(), list::Sort::Recent).unwrap();
    assert!(rows[0].archived && list::json(&rows)[0]["archived"] == true);
    assert_eq!(sids(&open(Archived::LeftOut, false, &[], ms("2026-01-01T00:00:00Z"))), ["aaaaaaaa"], "a turn since brings it back");
}

/// With no app or daemon running, the list alone says a session is back, so it counts what the app counts as a turn.
#[test]
fn a_command_run_since_the_archive_brings_a_session_back_to_the_list_and_a_recap_does_not() {
    use claude_code_manager_core::store::session_meta::Marks;
    use claude_code_manager_query::Archived;
    let told = |add: &dyn Fn(&mut Lines)| {
        let root = Root::new();
        let mut l = Lines::new("/work/app");
        l.at("2026-03-02T10:00:00Z").user("a1", "ask").assistant("b1", "msg_1", "Done.", &[]);
        add(l.at("2026-03-02T12:00:00Z"));
        root.write(A, &l);
        let at = "2026-03-02T11:00:00Z".parse::<chrono::DateTime<chrono::Utc>>().unwrap().timestamp_millis() as u64;
        let marks = Marks { archived: [(A.to_string(), at)].into(), ..Marks::default() };
        let s = root.open_marked(Scope { archived: Archived::LeftOut, ..Scope::default() }, &[], &marks);
        let kind = s.conn().query_row("select kind from s_turns order by n desc limit 1", [], |r| r.get::<_, String>(0)).unwrap();
        (kind, sids(&s).len())
    };
    let command = "<command-name>/review</command-name><command-message>review</command-message><command-args></command-args>";
    assert_eq!(told(&|l| _ = l.harness("c1", command)), ("command".to_owned(), 1));
    assert_eq!(told(&|l| _ = l.harness("c1", "<bash-input>ls</bash-input>")), ("bash".to_owned(), 1));
    assert_eq!(told(&|l| _ = l.harness("c1", "[Request interrupted by user]")), ("interrupt".to_owned(), 1));
    assert_eq!(told(&|l| _ = l.compact("c", "what came before")), ("recap".to_owned(), 0));
}

#[test]
fn a_workers_turn_since_the_archive_brings_its_owner_and_the_workers_under_it_back() {
    use claude_code_manager_core::store::session_meta::Marks;
    use claude_code_manager_query::Archived;
    let root = fleet();
    // After `A`'s and `LEAD`'s last turns, before `DEEP`'s.
    let at = "2026-03-02T11:30:00Z".parse::<chrono::DateTime<chrono::Utc>>().unwrap().timestamp_millis() as u64;
    let open = |archived, workers, kept: &[&str]| {
        let marks = Marks { archived: [(A.to_string(), at)].into(), promoted: kept.iter().map(|s| s.to_string()).collect() };
        sids(&root.open_marked(Scope { archived, workers, ..Scope::default() }, SPAWNED, &marks))
    };
    assert_eq!(open(Archived::LeftOut, false, &[]), ["aaaaaaaa"]);
    assert_eq!(open(Archived::LeftOut, true, &[]).len(), 5, "its workers with it");
    assert!(open(Archived::Only, true, &[]).is_empty());
    assert!(open(Archived::LeftOut, false, &[DEEP]).is_empty(), "a kept worker's turn is its own");
}
