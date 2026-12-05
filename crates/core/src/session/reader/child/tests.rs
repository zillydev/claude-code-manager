use serde_json::json;

use super::*;
use crate::session::reader::treekit::*;
use crate::session::reader::Kind;
use crate::store::Provider;

fn claude_family(tmp: &Tmp) -> (Family, Doc) {
    let file = claude(tmp);
    let parent = Doc::open(&file).unwrap();
    (Family::of(&parent), parent)
}

#[test]
fn a_subagent_opens_with_its_origin_and_the_call_that_spawned_it() {
    let tmp = Tmp::new("child-sub");
    let (family, parent) = claude_family(&tmp);
    let sub = family.get(SUB).unwrap();
    let doc = family.open_child(sub, Some(&parent)).unwrap();
    assert_eq!((doc.session_id.as_str(), doc.title.as_str()), (SUB, "Review the diff"), "a prompt title stays");
    let o = &doc.origin;
    assert_eq!((o.kind, o.addr.as_str(), o.parent.as_deref(), o.spawn.as_deref()), (DocKind::Subagent, "da50b299/a70cd75c", Some(SID), Some("#2.2")));
    assert_eq!((o.meta["agentType"].clone(), o.meta["spawnDepth"].clone()), (json!("general-purpose"), json!(1)));
    assert_eq!(family.open_child(sub, None).unwrap().origin.spawn, None, "without the parent no call is named");
}

#[test]
fn a_teammate_with_no_prompt_takes_its_name_and_a_workflow_agent_its_label() {
    let tmp = Tmp::new("child-titles");
    let (family, _) = claude_family(&tmp);
    let mate = family.open_child(family.get(MATE).unwrap(), None).unwrap();
    assert_eq!(mate.turns[0].kind, Kind::Peer);
    assert_eq!((mate.title.as_str(), mate.origin.kind, mate.origin.addr.as_str()), ("companion-main", DocKind::Teammate, "da50b299/companion-main"));
    assert_eq!(mate.origin.meta["teamName"], json!("t"));

    let review = family.open_child(family.get(REVIEW).unwrap(), None).unwrap();
    assert_eq!((review.title.as_str(), review.origin.kind), ("review:topup-logic", DocKind::WorkflowAgent));
    assert_eq!((review.origin.meta["call"].clone(), review.origin.meta["workflow"].clone()), (json!("1.1"), json!(RUN)));

    let err = family.open_child(family.get(FAILING).unwrap(), None).unwrap_err().to_string();
    assert!(err.starts_with("da50b299/a0000000000000002 has no transcript on disk: its workflow wf_c9ba42b7-7fd's run record"), "{err}");
}

#[test]
fn a_workflow_keeps_its_own_metadata_and_sections_under_its_scoped_address() {
    let tmp = Tmp::new("child-wf");
    let (family, parent) = claude_family(&tmp);
    let doc = family.open_child(family.get(RUN).unwrap(), Some(&parent)).unwrap();
    let o = &doc.origin;
    assert_eq!((o.kind, o.addr.as_str(), o.spawn.as_deref()), (DocKind::Workflow, "da50b299/wf_c9ba42b7", Some("#2.1")));
    assert_eq!((o.meta["runId"].clone(), o.meta["phases"].as_array().unwrap().len()), (json!(RUN), 3));
    assert_eq!(o.sections.len(), 4);
    assert_eq!(doc.title, "review-pr2155");
}

#[test]
fn agy_children_open_through_the_agy_reader_with_their_roster_or_role_as_title() {
    let tmp = Tmp::new("child-agy");
    let root = agy(&tmp);
    let parent = Doc::open(&root.join("conversations").join(format!("{COORD}.db"))).unwrap();
    let family = Family::of(&parent);
    let worker = family.open_child(family.select("stage2-integrator").unwrap(), Some(&parent)).unwrap();
    assert_eq!((worker.session_id.as_str(), worker.provider), (WORKER, Provider::Agy));
    assert_eq!((worker.title.as_str(), worker.origin.kind, worker.origin.spawn.as_deref()), ("stage2-integrator", DocKind::SwarmWorker, Some("#2.2")));
    assert_eq!((worker.origin.meta["swarm_id"].clone(), worker.origin.meta["killed"].clone()), (json!(COORD), json!(true)));

    let persona = family.open_child(family.get(PERSONA).unwrap(), Some(&parent)).unwrap();
    assert_eq!((persona.title.as_str(), persona.origin.kind, persona.origin.spawn.as_deref()), ("System Cartographer", DocKind::Subagent, Some("#2.1")));

    let board = family.open_child(family.select("board").unwrap(), None).unwrap();
    assert_eq!((board.origin.kind, board.origin.addr.as_str(), board.origin.meta["posts"].clone()), (DocKind::SwarmBoard, "0a572bd7/board", json!(2)));
}

#[test]
fn a_fork_is_titled_by_its_description_and_a_forked_skill_is_spawned_by_the_turn_that_launched_it() {
    use crate::session::reader::testkit::uid;
    let tmp = Tmp::new("child-fork");
    let file = claude(&tmp);
    let sub = project(&tmp).join(SID).join("subagents");
    let (fork, skill) = ("af0000000000000001", "as0000000000000001");
    put_json(&sub.join(format!("agent-{fork}.meta.json")), json!({"agentType": "fork", "isFork": true, "description": "Triage ticket 6a5cabb8"}));
    agent(&sub.join(format!("agent-{fork}.jsonl")), &["<fork-boilerplate> You are a worker fork. The transcript above is the parent's history"], "");
    put_json(&sub.join(format!("agent-{skill}.meta.json")), json!({"agentType": "general-purpose", "name": "code-review"}));
    put_json(&sub.join(format!("agent-{skill}.forked-skill.json")), json!({"skillName": "code-review"}));
    agent(&sub.join(format!("agent-{skill}.jsonl")), &["Review the PR"], "");
    let command = json!({"type": "user", "uuid": uid("e0"), "parentUuid": uid("b2"), "timestamp": "2026-03-01T11:00:00Z",
                         "cwd": "/work/app", "isSidechain": false, "message": {"role": "user", "content": "/code-review high x"}});
    let launch = format!(r#"<local-command-stdout>Running in the background as @code-review</local-command-stdout>
<forked-skill-launch>{{"agentId":"{skill}","skillName":"code-review"}}</forked-skill-launch>"#);
    let system = json!({"type": "system", "subtype": "local_command", "uuid": uid("e1"), "parentUuid": uid("e0"), "timestamp": "2026-03-01T11:00:01Z", "cwd": "/work/app", "isSidechain": false, "content": launch});
    let text = std::fs::read_to_string(&file).unwrap() + &format!("{command}\n{system}\n");
    put(&file, &text);

    let parent = Doc::open(&file).unwrap();
    let family = Family::of(&parent);
    let opened = family.open_child(family.get(fork).unwrap(), None).unwrap();
    assert_eq!(opened.title, "Triage ticket 6a5cabb8", "a fork's first prompt is the harness's frame");
    let launched = parent.turns.iter().find(|t| t.uuids.contains(&uid("e0"))).expect("the command is a turn").n;
    let doc = family.open_child(family.get(skill).unwrap(), Some(&parent)).unwrap();
    assert_eq!(doc.origin.spawn, Some(format!("#{launched}")), "a forked skill is started by its command's turn, not a call");
    assert_eq!(doc.origin.meta["forkedSkill"], json!("code-review"));
    let marked = marked(&file);
    assert!(marked.origin.marks.spawns.values().all(|m| !m.contains("as000000")), "no call line to mark");
}

#[test]
fn a_skill_the_skill_tool_forked_is_spawned_by_that_call() {
    use crate::session::reader::testkit::uid;
    let tmp = Tmp::new("child-skill-call");
    let file = claude(&tmp);
    let sub = project(&tmp).join(SID).join("subagents");
    let skill = "as0000000000000002";
    put_json(&sub.join(format!("agent-{skill}.meta.json")), json!({"agentType": "general-purpose", "name": "code-review"}));
    agent(&sub.join(format!("agent-{skill}.jsonl")), &["Review the PR"], "");
    let call = json!({"type": "assistant", "uuid": uid("f1"), "parentUuid": uid("b2"), "timestamp": "2026-03-01T11:00:00Z", "cwd": "/work/app", "isSidechain": false,
                      "message": {"role": "assistant", "model": "claude-test", "content": [{"type": "tool_use", "id": "toolu_skill", "name": "Skill", "input": {"skill": "code-review"}}]}});
    let result = json!({"type": "user", "uuid": uid("f2"), "parentUuid": uid("f1"), "timestamp": "2026-03-01T11:00:01Z", "cwd": "/work/app", "isSidechain": false,
                        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_skill", "content": "Skill \"code-review\" launched (forked execution, running in the background)."}]},
                        "toolUseResult": {"success": true, "commandName": "code-review", "status": "forked", "background": true, "agentId": skill}});
    put(&file, &(std::fs::read_to_string(&file).unwrap() + &format!("{call}\n{result}\n")));

    let parent = Doc::open(&file).unwrap();
    let family = Family::of(&parent);
    let (n, k) = parent.turns.iter().find_map(|t| Some((t.n, t.calls().find(|c| c.id == "toolu_skill")?.k))).expect("the call");
    let doc = family.open_child(family.get(skill).unwrap(), Some(&parent)).unwrap();
    assert_eq!(doc.origin.spawn, Some(format!("#{n}.{k}")), "its result names no agent; the line's toolUseResult does");
    let marked = marked(&file);
    assert_eq!(marked.origin.marks.spawn(n, k), " [→ da50b299/as000000 · subagent]");
}
