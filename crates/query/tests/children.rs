//! What a session started, in the store: its child conversations, workflow runs, swarm and board, the views over
//! them and the session's rollups, and a sync that follows a child's files.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod kit;

use std::io::Write;

use claude_code_manager_query::store::{Store, Synced};
use claude_code_manager_query::Scope;
use kit::*;

#[test]
fn tree_and_the_children_view_give_every_child_the_same_model_state_and_counts() {
    use claude_code_manager_core::session::reader::about::Kin;
    use claude_code_manager_core::session::reader::{tree, Doc};
    let root = family_corpus();
    let s = root.all();
    let agy_db = root.agy().join("conversations").join(format!("{COORD}.db"));
    for (path, sid) in [(root.path("/work/fam", E), "eeeeeeee"), (agy_db, "0a572bd7")] {
        let doc = Doc::open(&path).unwrap();
        let t = tree::build(&doc, &Kin::new(&doc, None), sid);
        let mut agents: Vec<&tree::Agent> = t.teammates.iter().chain(&t.subagents).chain(t.swarm.iter().flat_map(|w| &w.members)).collect();
        let mut seen = 0;
        while let Some(a) = agents.pop() {
            agents.extend(&a.children);
            let fact = |v: Option<String>| v.unwrap_or_default();
            let n = |v: Option<usize>| v.map_or(String::new(), |v| v.to_string());
            let mine = format!("{} {} {} {} {} {}", fact(a.model.clone()), fact(a.state.clone()), n(a.turns), n(a.calls), n(a.failed), a.addr);
            let sql = format!("select model || ' ' || coalesce(state, '') || ' ' || turns || ' ' || calls || ' ' || failed || ' ' || addr from children where addr = '{}'", a.addr);
            assert_eq!(s.conn().query_row(&sql, [], |r| r.get::<_, String>(0)).unwrap(), mine);
            seen += 1;
        }
        assert!(seen >= 2, "{sid}: {seen}");
    }
}

#[test]
fn each_child_conversation_is_a_row_with_the_call_that_started_it_and_its_stats() {
    let root = family_corpus();
    let s = root.all();
    assert_eq!(
        q(&s, "select addr, child_kind as kind, parent, workflow, call_at, name, role, model, state, turns, calls, failed, in_tok, out_tok, duration_ms from children where sid = 'eeeeeeee' order by addr"),
        "\
addr                     kind            parent       workflow     call_at  name            role               model            state       turns  calls  failed  in_tok  out_tok  duration_ms
eeeeeeee/a0000000        workflow_agent  wf_c9ba42b7  wf_c9ba42b7  #1.2     review:style                       claude-opus-5-5  failed             25                              239721
eeeeeeee/a1111111        subagent        a70cd75c                           find callers    Explore            claude-test      unfinished  2      1      1       20      200      180000
eeeeeeee/a6563289        workflow_agent  wf_c9ba42b7  wf_c9ba42b7  #1.1     review:logic    workflow-subagent  claude-test      done        2      1      1       20      200      239721
eeeeeeee/a70cd75c        subagent                                  #2.2     check the diff  general-purpose    claude-test      unfinished  2      1      1       20      200      180000
eeeeeeee/companion-main  teammate                                           companion-main  general-purpose    claude-test      unfinished  2      1      1       20      200      180000
",
        "a workflow agent with no transcript keeps its record's calls and time; a nested subagent names the agent that started it; \
         an agent with no record is done or unfinished as its transcript ends"
    );
    assert_eq!(
        q(&s, "select addr, child_kind as kind, call_at, role, model, state, turns, calls, failed, in_tok, out_tok, cache_write, cache_read from children where sid = '0a572bd7' order by addr"),
        "\
addr                        kind          call_at  role                 model          state   turns  calls  failed  in_tok  out_tok  cache_write  cache_read
0a572bd7/5c873c79           subagent      #2.1     System Cartographer  gemini-4-neon  ALIVE   1      0      0       1000    50                    200
0a572bd7/stage2-integrator  swarm_worker  #2.2     worker               gemini-4-neon  KILLED  1      1      1       1000    50                    200
",
        "an Antigravity child is read from its own database; agy reports no cache writes"
    );
    assert_eq!(one(&s, "select count(*) from children where sid = 'a9d23263'"), 0, "a fork's copy of a swarm brings no workers");
}

#[test]
fn a_workflow_run_is_one_row_with_its_record_s_totals_and_result() {
    let root = family_corpus();
    let s = root.all();
    assert_eq!(
        q(&s, "select addr, call_at, name, status, summary, model, phases, agents, calls, tokens, duration_ms, error, result_head from workflows"),
        "\
addr                  call_at  name       status     summary     model            phases  agents  calls  tokens  duration_ms  error  result_head
eeeeeeee/wf_c9ba42b7  #2.1     review-pr  completed  2 findings  claude-opus-5-5  1       2       50     6000    900000              { \"ok\": true }
"
    );
}

#[test]
fn a_run_with_no_record_is_sized_from_its_agents_transcripts() {
    let root = family_corpus();
    let agents = root.path("/work/fam", E).with_extension("").join("subagents").join("workflows").join("wf_feedbeef-001");
    put(&agents.join("agent-a1234567890abcdef.meta.json"), &serde_json::json!({"agentType": "workflow-subagent", "description": "write:a", "workflowPhase": "Write"}).to_string());
    put(&agents.join("agent-a1234567890abcdef.jsonl"), &agent_lines("Write it").text());
    let s = root.all();
    assert_eq!(
        q(&s, "select addr, status, model, phases, agents, calls, tokens from workflows where wf = 'wf_feedbeef'"),
        "\
addr                  status         model        phases  agents  calls  tokens
eeeeeeee/wf_feedbeef  no run record  claude-test  1       1       1      230
"
    );
    assert_eq!(q(&s, "select model, state, calls from children where workflow = 'wf_feedbeef'"), "model        state       calls\nclaude-test  unfinished  1\n");
}

#[test]
fn a_swarm_s_board_is_stored_once_and_a_fork_s_copy_is_only_a_swarms_row() {
    let root = family_corpus();
    let s = root.all();
    assert_eq!(
        q(&s, "select addr, title, goal, members, posts, inherited from swarms order by sid"),
        "\
addr            title     goal          members  posts  inherited
0a572bd7/board  KB Audit  Audit the KB  2        2      0
a9d23263/board  KB Audit  Audit the KB  2        2      1
"
    );
    assert_eq!(
        q(&s, "select at, ts, post_kind as kind, agent, mentions, text from board"),
        "\
at                ts                        kind   agent              mentions           text
0a572bd7/board 1  2026-03-02T11:07:51.000Z  brief  coordinator        stage2-integrator  @stage2-integrator go; @stage2-integrator report
0a572bd7/board 2  2026-03-02T11:09:00.000Z  post   stage2-integrator  coordinator        done, @coordinator (cc me@example.com)
",
        "posts in seq order; a name mentioned twice is listed once, and an email address is no mention"
    );
    let window = root.open(Scope { since: Some("2026-03-02T11:00:00.000Z".into()), until: Some("2026-03-02T11:08:00.000Z".into()), ..Scope::default() });
    assert_eq!(q(&window, "select seq from board"), "seq\n1\n", "posts are kept by their own time, as turns are");
}

#[test]
fn a_session_sums_its_children_beside_its_own_counts() {
    let root = family_corpus();
    let s = root.all();
    assert_eq!(
        q(&s, "select sid, subagents, workflows, calls, child_calls, child_failed, child_in_tok, child_out_tok, swarms from sessions order by sid"),
        "\
sid       subagents  workflows  calls  child_calls  child_failed  child_in_tok  child_out_tok  swarms
0a572bd7  2          0          2      1            1             2000          100            1
a9d23263  0          0          0      0            0             0             0              0
eeeeeeee  5          1          2      29           4             80            800            0
",
        "a fork's copy of a swarm is not a swarm it runs"
    );
    assert!(s.header.text(false).contains("children: 7 agents, 1 workflow run in the children and workflows views"), "{}", s.header.text(false));
}

#[test]
fn a_child_written_to_re_syncs_the_session_that_started_it() {
    let root = family_corpus();
    let mut store = Store::open(&root.roots(), &root.cache()).unwrap();
    assert_eq!(store.sync().unwrap().read, 3, "E, the coordinator and its fork; their children are no sessions");
    assert_eq!(store.sync().unwrap(), Synced::default());

    let dir = root.path("/work/fam", E).with_extension("");
    let agent = dir.join("subagents").join(format!("agent-{SUB}.jsonl"));
    let mut more = Lines::new("/work/fam");
    more.at("2026-03-02T10:10:00Z").user("g1", "one more").assistant("g2", "msg_g1", "", &[("gt1", "Bash", serde_json::json!({ "command": "ls" }))]);
    std::fs::OpenOptions::new().append(true).open(&agent).unwrap().write_all(more.text().as_bytes()).unwrap();
    assert_eq!(store.sync().unwrap().read, 1, "a subagent's transcript is part of its session's signature");
    let calls = |store: &Store| store.conn.query_row("select calls from s_children where child = 'a70cd75c'", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(calls(&store), 2);

    let record = dir.join("workflows").join(format!("{RUN}.json"));
    let text = std::fs::read_to_string(&record).unwrap().replace("\"completed\"", "\"failed\"");
    std::fs::write(&record, text).unwrap();
    assert_eq!(store.sync().unwrap().read, 1, "so is a workflow's run record");

    let board = root.agy().join("brain").join(COORD).join(".system_generated").join("swarm").join("board.jsonl");
    std::fs::OpenOptions::new().append(true).open(&board).unwrap().write_all(b"\n{\"seq\": 3, \"agent\": \"coordinator\", \"text\": \"wrap up\"}").unwrap();
    assert_eq!(store.sync().unwrap().read, 1, "and a swarm's board; the fork's copy is its own file");
    let posts: i64 = store.conn.query_row("select count(*) from s_board", [], |r| r.get(0)).unwrap();
    assert_eq!(posts, 3);
}

#[test]
fn an_agent_id_naming_two_transcripts_is_two_rows_each_with_its_own_address_and_call() {
    let root = family_corpus();
    let dir = root.path("/work/fam", E).with_extension("").join("subagents");
    let agent = format!("agent-{REVIEW}.jsonl");
    std::fs::copy(dir.join("workflows").join(RUN).join(&agent), dir.join(&agent)).unwrap();
    // Its meta names the session's Workflow call, so the subagent links there; the run's agent keeps its p.k.
    put(&dir.join(format!("agent-{REVIEW}.meta.json")), &serde_json::json!({"agentType": "general-purpose", "toolUseId": "t1"}).to_string());
    let s = root.all();
    assert_eq!(
        q(&s, "select addr, child_kind as kind, call_at, calls from children where child like '%a6563289%' order by child_kind"),
        "\
addr                           kind            call_at  calls
eeeeeeee/a6563289              subagent        #2.1     1
eeeeeeee/wf_c9ba42b7/a6563289  workflow_agent  #1.1     1
",
        "a workflow agent a background subagent went on with: both are read, and the sync does not fail"
    );
}

#[test]
fn a_family_of_a_hundred_is_read_whole_across_threads() {
    let root = family_corpus();
    let dir = root.path("/work/fam", E).with_extension("").join("subagents");
    let text = std::fs::read_to_string(dir.join(format!("agent-{SUB}.jsonl"))).unwrap();
    for i in 0..100 {
        std::fs::write(dir.join(format!("agent-b{i:016}.jsonl")), &text).unwrap();
    }
    let s = root.all();
    assert_eq!(one(&s, "select count(*) from children where child like 'b%' and calls = 1 and out_tok = 200"), 100);
}


#[test]
fn each_call_at_opens_with_ccm_session_show_where_the_schema_says() {
    use claude_code_manager_core::session::reader::address;
    let root = family_corpus();
    let s = root.all();
    let mut stmt = s.conn().prepare("select sid, workflow, call_at from children where sid = 'eeeeeeee' and call_at != ''").unwrap();
    let rows: Vec<(String, String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 3);
    for (sid, workflow, call_at) in rows {
        // A workflow agent's call is in its run; any other child's in the session.
        let doc = if workflow.is_empty() { sid } else { format!("{sid}/{workflow}") };
        let at = call_at.strip_prefix('#').expect("call_at starts with '#'");
        let opened = address::open(&root.roots(), &doc).unwrap();
        assert!(opened.doc.resolve(at).unwrap().call.is_some(), "`ccm session show {doc} {at}` opens a call");
    }
    assert_eq!(one(&s, "select count(*) from children where parent != '' and child_kind != 'workflow_agent' and call_at != ''"), 0);
    let schema = claude_code_manager_query::report::SCHEMA;
    for form in ["`ccm session show <sid> n.k`", "`#n` for a forked skill", "`#p.k` in its run", "empty when no call names it"] {
        assert!(schema.contains(form), "the schema says what call_at holds: {form}");
    }
}

#[test]
fn check_finds_a_quote_in_a_child_or_a_board_by_its_scoped_address() {
    use claude_code_manager_query::check;
    let root = family_corpus();
    let s = root.all();
    let file = [
        r#"{"addr": "eeeeeeee/a70cd75c #1", "quote": "Review the diff"}"#,
        r#"{"addr": "0a572bd7/board 1", "quote": "@stage2-integrator go"}"#,
        r#"{"addr": "0a572bd7/board 1", "quote": "done, @coordinator (cc me@example.com)"}"#,
        r#"{"addr": "eeeeeeee/nope #1", "quote": "Review the diff"}"#,
    ]
    .join("\n");
    let roots = root.roots();
    let checked = check::check(&mut check::Sources::new(s.conn(), &roots), &file).unwrap();
    assert_eq!(
        checked.report,
        "4 quotes · 2 ok · 1 moved · 0 ambiguous · 1 missing\n\
         L3 moved → 0a572bd7/board #2  0a572bd7/board 1  \"done, @coordinator (cc me@example.com)\"\n\
         L4 missing  eeeeeeee/nope #1  \"Review the diff\"\n"
    );
}

#[test]
fn cross_session_trees_keep_child_addresses_and_parent_scope() {
    use claude_code_manager_core::session::reader::find::{pattern, Fields, Query};
    use claude_code_manager_query::{family, find, report};
    let root = family_corpus();
    let s = root.open(Scope { sessions: vec![E.into()], ..Scope::default() });
    let query = Query {
        re: pattern("Find the callers", true, false).unwrap(), fields: Fields::ALL, user_side: None,
        tool: None, op: None, max: 2,
    };
    assert!(find::search(s.conn(), &query, false).unwrap().sessions.is_empty());
    let opts = find::Options { tree: true, ..Default::default() };
    let found = find::search_with(s.conn(), &query, false, &opts).unwrap();
    assert!(found.summary("Find the callers").contains("document across 1 session"));
    assert_eq!(found.sessions[0].session.sid, "eeeeeeee/a1111111");
    assert_eq!(found.sessions[0].session.id, E, "selection IDs always name the parent");
    assert_eq!(family::failures(s.conn()).unwrap(), 0);
    assert_eq!(one(&s, "select count(*) from child_errors"), 4);
    assert!(q(&s, &report::family_failures()).contains("eeeeeeee/"));
}
