use serde_json::json;

use super::*;
use crate::session::reader::address;
use crate::session::reader::testkit::Lines;
use crate::session::reader::treekit::*;

const NESTED: &str = "a1111111111111111";
const GHOST: &str = "a2222222222222222";

/// The Claude Code fixture, plus a subagent `SUB` started, and one whose transcript is gone.
fn claude_tree(tmp: &Tmp) -> Doc {
    let file = claude(tmp);
    let sub = project(tmp).join(SID).join("subagents");
    let mut l = Lines::new();
    l.sidechain = true;
    l.user("f0", "Review the diff")
        .assistant("e1", "", &[("t1", "Agent", json!({ "prompt": "dig" }))])
        .result("e2", "t1", &format!("agentId: {NESTED}"), false);
    l.write(&sub.join(format!("agent-{SUB}.jsonl")));
    put_json(&sub.join(format!("agent-{NESTED}.meta.json")), json!({"agentType": "Explore", "parentAgentId": SUB, "spawnDepth": 2}));
    let mut n = Lines::new();
    n.sidechain = true;
    n.user("b7", "dig").assistant("b8", "Dug.", &[]);
    n.write(&sub.join(format!("agent-{NESTED}.jsonl")));
    put_json(&sub.join(format!("agent-{GHOST}.meta.json")), json!({"agentType": "Plan"}));
    Doc::open(&file).unwrap()
}

#[test]
fn a_session_lists_its_runs_teammates_and_subagents_with_nested_ones_under_their_agent() {
    let tmp = Tmp::new("tree-claude");
    let doc = claude_tree(&tmp);
    let kin = Kin::new(&doc, None);
    let tree = build(&doc, &kin, "da50b299");
    let run = &tree.workflows[0];
    assert_eq!((run.addr.as_str(), run.spawn.as_deref(), run.phases, run.agents, run.tokens), ("da50b299/wf_c9ba42b7", Some("#2.1"), 2, Some(5), Some(6000)));
    assert_eq!(tree.teammates.iter().map(|a| a.addr.as_str()).collect::<Vec<_>>(), ["da50b299/companion-main"]);
    let subs: Vec<(&str, Option<&str>)> = tree.subagents.iter().map(|a| (a.id.as_str(), a.spawn.as_deref())).collect();
    assert_eq!(subs, [(SUB, Some("#2.2")), (GHOST, None)], "spawned first, then those no call names");
    let sub = &tree.subagents[0];
    assert_eq!((sub.turns, sub.calls, sub.failed, sub.model.as_deref()), (Some(2), Some(1), Some(0), Some("claude-test")));
    let nested = &sub.children[0];
    assert_eq!((nested.id.as_str(), nested.spawn.as_deref(), nested.role.as_deref()), (NESTED, Some("#2.1"), Some("Explore")));
    assert!(tree.subagents[1].error.as_deref().is_some_and(|e| e.contains("no transcript on disk")));

    let out = text(&tree, &opts("da50b299"));
    let expected = "da50b299 · session · review the PR\n\
                    children 1 workflow (5 agents) · 3 subagents · 1 teammate\n\
                    \n\
                    workflows\n\
                    └─ #2.1  da50b299/wf_c9ba42b7  review-pr2155 · completed in 15m · 2 phases · 5 agents · 6.0K tok · 125 calls\n\
                    \u{20}     2 findings\n";
    assert!(out.starts_with(expected), "{out}");
    assert!(out.contains("teammates\n└─ -  da50b299/companion-main  teammate · general-purpose · unfinished · claude-test · 2 turns · 1 call\n"), "{out}");
    assert!(out.contains("├─ #2.2  da50b299/a70cd75c  subagent · general-purpose · code-review · unfinished · claude-test · 2 turns · 1 call\n│  └─ #2.1  da50b299/a1111111  subagent · Explore · unfinished · claude-test · 2 turns · 0 calls\n└─ -     da50b299/a2222222  subagent · Plan · not read: "), "{out}");
    assert!(out.ends_with("next     ccm session info <addr> · ccm session read <addr> · a run's agents: ccm session tree <workflow addr>\n"), "{out}");
}

#[test]
fn a_subagents_tree_is_the_agents_it_started() {
    let tmp = Tmp::new("tree-sub");
    claude_tree(&tmp);
    let opened = address::open(&tmp.roots(), &format!("{SID}/{SUB}")).unwrap();
    let kin = Kin::new(&opened.doc, opened.family);
    let tree = build(&opened.doc, &kin, &opened.name);
    assert_eq!(tree.subagents.iter().map(|a| (a.id.as_str(), a.spawn.as_deref())).collect::<Vec<_>>(), [(NESTED, Some("#2.1"))]);
    assert!(tree.workflows.is_empty() && tree.teammates.is_empty());
}

#[test]
fn a_workflows_tree_is_its_phases_and_their_agents() {
    let tmp = Tmp::new("tree-wf");
    claude(&tmp);
    let opened = address::open(&tmp.roots(), &format!("{SID}/wf_c9ba42b7")).unwrap();
    let kin = Kin::new(&opened.doc, opened.family);
    let tree = build(&opened.doc, &kin, &opened.name);
    let calls: Vec<Vec<&str>> = tree.phases.iter().map(|p| p.agents.iter().map(|a| a.call.as_str()).collect()).collect();
    assert_eq!(calls, [vec!["1.1", "1.2"], vec!["2.1"], vec!["3.1", "3.2"]]);
    let a = &tree.phases[0].agents[0];
    assert_eq!((a.addr.as_deref().unwrap(), a.label.as_deref(), a.state.as_deref(), a.tokens), ("da50b299/a6563289", Some("review:topup-logic"), Some("done"), Some(1200)));
    let out = text(&tree, &opts(&opened.name));
    let phase1 = "da50b299/wf_c9ba42b7 · workflow · review-pr2155\n\
                  ├─ #1 Review — one finder per dimension · 2 agents\n\
                  │  ├─ 1.1  da50b299/a6563289           review:topup-logic  claude-test      done  1 calls · 1.2K tok · 240s\n\
                  │  └─ 1.2  da50b299/a0000000000000003  review:late         claude-opus-5-5  done  0 calls · 1.2K tok · 240s\n\
                  ├─ #2 Verify · 1 agent\n";
    assert!(out.starts_with(phase1), "an agent with a transcript takes its model and calls from it, as the children view does: {out}");
    assert!(out.contains("└─ #3 (no phase) · 2 agents\n   ├─ 3.1"), "{out}");
    assert!(out.contains("   └─ 3.2  da50b299/a00000000000000f   extra:label  claude-test  unfinished  1 calls · 0 tok · 120s\n"), "an agent the record does not list, sized from its transcript: {out}");
    let j = json(&tree);
    assert_eq!((j["kind"].clone(), j["phases"][1]["agents"][0]["state"].clone()), (json!("workflow"), json!("failed")));
    assert!(j.get("workflows").is_none());
}

#[test]
fn a_coordinator_lists_its_swarm_and_a_fork_only_names_the_owner() {
    let tmp = Tmp::new("tree-agy");
    let root = agy(&tmp);
    let coord = Doc::open(&root.join("conversations").join(format!("{COORD}.db"))).unwrap();
    let kin = Kin::new(&coord, None);
    let tree = build(&coord, &kin, "0a572bd7");
    let swarm = tree.swarm.as_ref().unwrap();
    assert_eq!((swarm.briefs, swarm.posts, swarm.goal.as_deref(), swarm.inherited_from.as_deref()), (1, 1, Some("Audit the KB"), None));
    let worker = &swarm.members[0];
    assert_eq!((worker.addr.as_str(), worker.spawn.as_deref(), worker.state.as_deref()), ("0a572bd7/stage2-integrator", Some("#2.2"), Some("KILLED")));
    assert_eq!((tree.subagents[0].id.as_str(), tree.subagents[0].spawn.as_deref()), (PERSONA, Some("#2.1")));
    let out = text(&tree, &opts("0a572bd7"));
    assert!(out.contains("\nswarm    0a572bd7/board · KB Full Audit · 2 posts (1 briefs · 1 posts · ~"), "{out}");
    assert!(out.contains("goal     Audit the KB\n└─ #2.2  0a572bd7/stage2-integrator  swarm_worker · bc96853b · KILLED · gemini-4-neon · 1 turn · 0 calls\n"), "{out}");
    assert!(out.contains("subagents\n└─ #2.1  0a572bd7/5c873c79  subagent · System Cartographer · "), "{out}");

    let fork = Doc::open(&root.join("conversations").join(format!("{FORK}.db"))).unwrap();
    let kin = Kin::new(&fork, None);
    let tree = build(&fork, &kin, "a9d23263");
    let swarm = tree.swarm.as_ref().unwrap();
    assert_eq!((swarm.inherited_from.as_deref(), swarm.members.len(), swarm.posts), (Some(COORD), 0, 0));
    let out = text(&tree, &opts("a9d23263"));
    assert!(out.contains(&format!("swarm    a9d23263/board · KB Full Audit · inherited from {COORD} → ccm session tree 0a572bd7\n")), "{out}");
    assert!(!out.contains("stage2-integrator"), "{out}");
}

#[test]
fn a_document_with_no_children_says_so() {
    let tmp = Tmp::new("tree-none");
    let root = agy(&tmp);
    let worker = Doc::open(&root.join("conversations").join(format!("{WORKER}.db"))).unwrap();
    let kin = Kin::new(&worker, None);
    let tree = build(&worker, &kin, "bc96853b");
    assert!(text(&tree, &opts("bc96853b")).ends_with("no children: no subagents, teammates, workflow runs or swarm started from it\n"));
    let none = json!({"subagents": 0, "teammates": 0, "workflows": 0, "workflow_agents": 0, "swarm_workers": 0, "board_posts": 0});
    assert_eq!(json(&tree), json!({"addr": "bc96853b", "kind": "session", "title": tree.title, "children": none}));
}

#[test]
fn a_run_with_no_record_is_sized_from_its_agents_transcripts() {
    let tmp = Tmp::new("tree-norecord");
    let file = claude(&tmp);
    let agents = project(&tmp).join(SID).join("subagents").join("workflows").join("wf_feedbeef-001");
    put_json(&agents.join("agent-a1234567890abcdef.meta.json"), json!({"agentType": "workflow-subagent", "description": "write:a", "workflowPhase": "Write"}));
    agent(&agents.join("agent-a1234567890abcdef.jsonl"), &["Write it"], "Writing.");
    let doc = Doc::open(&file).unwrap();
    let tree = build(&doc, &Kin::new(&doc, None), "da50b299");
    let run = tree.workflows.iter().find(|r| r.id == "wf_feedbeef-001").unwrap();
    assert_eq!((run.status.as_deref(), run.tool_calls, run.tokens), (Some("no run record"), Some(1), Some(0)));

    let opened = address::open(&tmp.roots(), "da50b299/wf_feedbeef").unwrap();
    let kin = Kin::new(&opened.doc, opened.family);
    let tree = build(&opened.doc, &kin, &opened.name);
    let a = &tree.phases[0].agents[0];
    assert_eq!((a.label.as_deref(), a.model.as_deref(), a.state.as_deref(), a.tool_calls), (Some("write:a"), Some("claude-test"), Some("unfinished"), Some(1)));
    let err = crate::session::reader::sections::show(&opened.doc, "script", &Default::default(), &opts(&opened.name)).unwrap_err().to_string();
    assert!(err.starts_with("da50b299/wf_feedbeef has no run record, so no script, args, logs, result or error"), "{err}");
}
