use serde_json::json;

use super::*;
use crate::session::reader::address;
use crate::session::reader::treekit::*;
use crate::session::reader::view::{info, info_json};

#[test]
fn a_count_line_names_each_kind_with_a_runs_agents() {
    let c = Counts { workflows: 7, workflow_agents: 99, subagents: 1, ..Counts::default() };
    assert_eq!(count_line(&c), "7 workflows (99 agents) · 1 subagent");
    let c = Counts { teammates: 2, swarm_workers: 1, board_posts: 22, ..Counts::default() };
    assert_eq!(count_line(&c), "2 teammates · 1 swarm worker · 22 board posts");
    assert_eq!(count_line(&Counts { workflow_agents: 28, ..Counts::default() }), "28 workflow agents");
    assert_eq!(count_line(&Counts::default()), "");
}

#[test]
fn token_counts_and_durations_read_at_a_glance() {
    assert_eq!([45_000, 269_483, 900_000, 7_500_000].map(duration), ["45s", "4m", "15m", "2h 5m"]);
    assert_eq!(["wf_c9ba42b7-7fd", SUB, "ses_0d43eb1c2ffeAbCd"].map(short), ["wf_c9ba42b7", "a70cd75c", "ses_0d43eb1c"]);
}

#[test]
fn a_sessions_kin_is_its_top_children_and_a_runs_is_its_agents() {
    let tmp = Tmp::new("kin");
    let parent = Doc::open(&claude(&tmp)).unwrap();
    let kin = Kin::new(&parent, None);
    let mut top: Vec<&str> = kin.children().iter().map(|c| c.id.as_str()).collect();
    top.sort();
    assert_eq!(top, [SUB, MATE, RUN], "a run's agents sit under the run");
    let c = kin.counts();
    assert_eq!((c.workflows, c.workflow_agents, c.subagents, c.teammates), (1, 5, 1, 1));

    let run = address::open(&tmp.roots(), &format!("{SID}/wf_c9ba42b7")).unwrap();
    let kin = Kin::new(&run.doc, run.family);
    assert_eq!((kin.of.as_deref(), kin.children().len()), (Some(RUN), 5));
    assert_eq!(count_line(&kin.counts()), "5 workflow agents");
    assert_eq!(kin.spawn(&run.doc).as_deref(), Some("#2.1"), "read from the session's Workflow call");
}

#[test]
fn info_names_the_kind_and_children_in_place_of_what_it_did_not_read() {
    let tmp = Tmp::new("kin-info");
    let parent = Doc::open(&claude(&tmp)).unwrap();
    let kin = Kin::new(&parent, None);
    let text = info(&parent, &kin, &opts("da50b299"));
    assert!(text.contains(&format!("session  {SID}\nkind     session\nprovider claude\n")), "{text}");
    assert!(text.contains("children 1 workflow (5 agents) · 1 subagent · 1 teammate → ccm session tree da50b299\n"), "{text}");
    assert!(!text.contains("not read"), "{text}");
    let j = info_json(&parent, &kin, &opts("da50b299"));
    assert_eq!(j["children"], json!({"subagents": 1, "teammates": 1, "workflows": 1, "workflow_agents": 5, "swarm_workers": 0, "board_posts": 0}));
    assert_eq!((j["kind"].clone(), j["origin"].clone()), (json!("session"), Value::Null));
}

/// `info`'s lines from `kind` to `provider` for the child at `addr`, with its spawn filled in as the CLI does.
fn origin_of(tmp: &Tmp, addr: &str) -> (String, Value) {
    let mut opened = address::open(&tmp.roots(), addr).unwrap();
    let kin = Kin::new(&opened.doc, opened.family.take());
    opened.doc.origin.spawn = kin.spawn(&opened.doc);
    let o = opts(&opened.name);
    (origin(&opened.doc, &o), info_json(&opened.doc, &kin, &o))
}

#[test]
fn each_claude_kind_says_where_it_came_from() {
    let tmp = Tmp::new("kin-claude");
    claude(&tmp);
    let (text, j) = origin_of(&tmp, &format!("{SID}/{SUB}"));
    assert_eq!(text, format!("kind     subagent\nparent   {SID} · spawned at #2.2\nagent    general-purpose · code-review · depth 1\nabout    /code-review\n"));
    assert_eq!((j["kind"].clone(), j["origin"]["addr"].clone(), j["origin"]["spawn"].clone()), (json!("subagent"), json!("da50b299/a70cd75c"), json!("#2.2")));
    assert_eq!(j["origin"]["meta"]["agentType"], json!("general-purpose"));

    let (text, _) = origin_of(&tmp, &format!("{SID}/companion-main"));
    assert!(text.ends_with("teammate companion-main · team t · runs as general-purpose\n"), "{text}");

    let (text, j) = origin_of(&tmp, REVIEW);
    let run = format!("workflow {RUN} · call 1.1 · phase Review · review:topup-logic\nrun      done · claude-opus-5-5 · 25 calls · 1.2K tok · 240s\n");
    assert_eq!(text, format!("kind     workflow_agent\nparent   {SID}\n{run}"), "a run's agent is its call, not a spawn");
    assert_eq!(j["origin"]["spawn"], Value::Null);

    let (text, _) = origin_of(&tmp, &format!("{SID}/wf_c9ba42b7"));
    let expected = format!(
        "kind     workflow\nparent   {SID} · spawned at #2.1\nworkflow review-pr2155 · completed in 15m · 2 phases · 5 agents · 6.0K tok · 125 calls\nsummary  2 findings\nsections script · args · logs · result → ccm session show da50b299/wf_c9ba42b7 <section>\n"
    );
    assert_eq!(text, expected);
}

#[test]
fn agy_workers_and_boards_carry_their_swarm_and_a_fork_names_its_owner() {
    let tmp = Tmp::new("kin-agy");
    let root = agy(&tmp);
    let (text, _) = origin_of(&tmp, "0a572bd7/stage2-integrator");
    assert!(text.ends_with(&format!("parent   {COORD} · spawned at #2.2\nswarm    0a572bd7 · stage2-integrator · worker · gemini-4-neon-high · inherit workspace\nstate    KILLED · read up to #2 · killed\n")), "{text}");
    let (text, j) = origin_of(&tmp, "0a572bd7/board");
    assert!(text.ends_with("swarm    0a572bd7 · KB Full Audit · created 2026-11-30T19:35:19Z · local\ngoal     Audit the KB\nmembers  2: coordinator, stage2-integrator\n"), "{text}");
    assert_eq!(j["children"]["board_posts"], 0, "a board has no children of its own");

    let coord = Doc::open(&root.join("conversations").join(format!("{COORD}.db"))).unwrap();
    let c = Kin::new(&coord, None).counts();
    assert_eq!((c.swarm_workers, c.subagents, c.board_posts), (1, 1, 2));
    let fork = Doc::open(&root.join("conversations").join(format!("{FORK}.db"))).unwrap();
    let kin = Kin::new(&fork, None);
    assert_eq!((kin.inherited_swarm(), kin.counts()), (Some(COORD), Counts::default()));
    assert_eq!(children(&kin, &opts("a9d23263")), "children a swarm inherited from 0a572bd7 → ccm session tree a9d23263\n");
    assert_eq!(info_json(&fork, &kin, &opts("a9d23263"))["children"]["inherited_swarm"], json!(COORD));
}
