use serde_json::json;

use super::*;
use crate::session::reader::treekit::*;
use crate::session::reader::DocKind;

/// Both roots filled: the Claude Code session family and the Antigravity swarm.
fn roots(tmp: &Tmp) -> Roots {
    claude(tmp);
    agy(tmp);
    tmp.roots()
}

fn named(roots: &Roots, s: &str) -> (String, DocKind, String) {
    let o = open(roots, s).unwrap_or_else(|e| panic!("{s}: {e:#}"));
    assert_eq!(o.family.is_some(), o.doc.origin.kind != DocKind::Session, "{s}");
    if o.family.is_some() {
        assert_eq!(o.doc.origin.addr, o.name, "{s}");
    }
    (o.name, o.doc.origin.kind, o.doc.session_id)
}

fn err(roots: &Roots, s: &str) -> String {
    format!("{:#}", open(roots, s).unwrap_err())
}

#[test]
fn a_scoped_address_names_a_child_of_a_session_by_id_name_or_prefix() {
    let tmp = Tmp::new("addr-scoped");
    let roots = roots(&tmp);
    let wf = ("da50b299/wf_c9ba42b7".to_string(), DocKind::Workflow, RUN.to_string());
    assert_eq!(named(&roots, "da50b299/wf_c9ba42b7"), wf);
    assert_eq!(named(&roots, &format!("{SID}/{RUN}")), wf);
    assert_eq!(named(&roots, "da50/companion-main").1, DocKind::Teammate);
    assert_eq!(named(&roots, "da50b299/a6563289"), ("da50b299/a6563289".to_string(), DocKind::WorkflowAgent, REVIEW.to_string()));
    assert_eq!(named(&roots, "da50b299/wf_c9ba42b7/a6563289").2, REVIEW, "a nested selector is looked up in the same family");
    assert_eq!(named(&roots, "0a572bd7/board"), ("0a572bd7/board".to_string(), DocKind::SwarmBoard, "board".to_string()));
    assert_eq!(named(&roots, "0a57/stage2-integrator"), ("0a572bd7/stage2-integrator".to_string(), DocKind::SwarmWorker, WORKER.to_string()));
    assert_eq!(named(&roots, "a9d23263/board").0, "a9d23263/board", "a fork's copied board opens under the fork");

    let file = project(&tmp).join(format!("{SID}.jsonl"));
    assert_eq!(named(&roots, &format!("{}/code-review", file.display())).2, SUB, "the parent may be a path");
    assert!(err(&roots, "da50b299/nope").starts_with("no child 'nope' in da50b299; its children:"));
    assert_eq!(err(&roots, "da50b299/"), "'da50b299/' names no child after the '/'");
    assert!(err(&roots, "ffff0000/board").starts_with("session 'ffff0000' not found"));
}

/// OpenCode's session ids open with `ses`, and `<database>/<id>` names one of its sessions.
#[test]
fn a_child_named_like_an_opencode_session_opens_under_its_own_sessions_path() {
    let tmp = Tmp::new("addr-ses");
    let roots = roots(&tmp);
    let claude = project(&tmp).join(format!("{SID}.jsonl")).display().to_string();
    let sub = project(&tmp).join(SID).join("subagents");
    for name in ["session-auditor", "ses_auditor"] {
        let id = format!("a{name}-0123456789abcdef");
        put_json(&sub.join(format!("agent-{id}.meta.json")), json!({"agentType": "general-purpose", "name": name}));
        agent(&sub.join(format!("agent-{id}.jsonl")), &["Audit"], "Audited.");
        for parent in [claude.as_str(), "da50b299"] {
            assert_eq!(named(&roots, &format!("{parent}/{name}")), (format!("da50b299/{name}"), DocKind::Subagent, id.clone()));
        }
    }
    let agy = agy_root(&tmp).join("conversations").join(format!("{COORD}.db"));
    let missing = err(&roots, &format!("{}/session-nope", agy.display()));
    assert!(missing.starts_with("no child 'session-nope' in 0a572bd7; its children:"), "{missing}");
}

#[test]
fn a_child_s_file_opens_under_its_scoped_address() {
    let tmp = Tmp::new("addr-path");
    let roots = roots(&tmp);
    let dir = project(&tmp).join(SID);
    let path = |p: PathBuf| p.display().to_string();
    let agent = dir.join("subagents").join(format!("agent-{SUB}.jsonl"));
    assert_eq!(named(&roots, &path(agent)).0, "da50b299/a70cd75c");
    let wf_agent = dir.join("subagents").join("workflows").join(RUN).join(format!("agent-{REVIEW}.jsonl"));
    assert_eq!(named(&roots, &path(wf_agent)).0, "da50b299/a6563289");
    assert_eq!(named(&roots, &path(dir.join("workflows").join(format!("{RUN}.json")))).0, "da50b299/wf_c9ba42b7");
    let agy = agy_root(&tmp);
    assert_eq!(named(&roots, &path(swarm_dir(&agy, COORD).join("board.jsonl"))).0, "0a572bd7/board");
    assert_eq!(named(&roots, &path(swarm_dir(&agy, FORK).join("board.jsonl"))).0, "a9d23263/board");
    let worker = agy.join("conversations").join(format!("{WORKER}.db"));
    assert_eq!(named(&roots, &path(worker)), ("0a572bd7/stage2-integrator".to_string(), DocKind::SwarmWorker, WORKER.to_string()));

    let top = path(project(&tmp).join(format!("{SID}.jsonl")));
    assert_eq!(named(&roots, &top), (top.clone(), DocKind::Session, SID.to_string()), "a session's path is its name");
    let coord = path(agy.join("conversations").join(format!("{COORD}.db")));
    assert_eq!(named(&roots, &coord).1, DocKind::Session);
}

#[test]
fn a_bare_id_finds_sessions_and_claude_children_and_an_ambiguous_one_lists_each_address() {
    let tmp = Tmp::new("addr-id");
    let roots = roots(&tmp);
    assert_eq!(named(&roots, "da50b299"), ("da50b299".to_string(), DocKind::Session, SID.to_string()));
    assert_eq!(named(&roots, "wf_c9ba42b7"), ("da50b299/wf_c9ba42b7".to_string(), DocKind::Workflow, RUN.to_string()));
    assert_eq!(named(&roots, "a6563289").0, "da50b299/a6563289");
    assert_eq!(named(&roots, "acompanion").0, "da50b299/companion-main");
    assert_eq!(named(&roots, "bc96853b"), ("0a572bd7/stage2-integrator".to_string(), DocKind::SwarmWorker, WORKER.to_string()));
    assert_eq!(named(&roots, "5c873c79").0, "0a572bd7/5c873c79");
    assert_eq!(named(&roots, "a9d23263").1, DocKind::Session, "a fork is a session, not a child of the swarm it copied");

    assert_eq!(named(&roots, "a70c").2, SID2, "a prefix a session has names that session, never the children it also prefixes");
    assert_eq!(named(&roots, "a70cd").0, "da50b299/a70cd75c", "children are searched when no session has the prefix");
    assert_eq!(named(&roots, SUB).0, "da50b299/a70cd75c");
    let agents = err(&roots, "a000");
    let listed = "da50b299/a0000000000000003 (workflow_agent), da50b299/a0000000000000004 (workflow_agent), da50b299/a00000000000000f (workflow_agent)";
    assert_eq!(agents, format!("'a000' matches 3 children: {listed}"), "an agent known only from its run record has no file to find");
    assert!(err(&roots, "ffff0000").starts_with("session 'ffff0000' not found"));
    assert!(err(&roots, "wf_ffff").starts_with("session 'wf_ffff' not found"));
}

#[test]
fn children_sharing_a_name_or_an_agent_id_each_get_an_address_that_opens_only_them() {
    use crate::session::reader::about::Kin;
    let tmp = Tmp::new("addr-twins");
    let roots = roots(&tmp);
    let sub = project(&tmp).join(SID).join("subagents");
    for (id, prompt) in [("ateam-x-1111", "first x"), ("ateam-x-2222", "second x")] {
        put_json(&sub.join(format!("agent-{id}.meta.json")), json!({"taskKind": "in_process_teammate", "name": "x"}));
        agent(&sub.join(format!("agent-{id}.jsonl")), &[prompt], "ok");
    }
    // A subagent that went on with workflow agent REVIEW's conversation keeps its agentId.
    put_json(&sub.join(format!("agent-{REVIEW}.meta.json")), json!({"agentType": "general-purpose", "description": "went on"}));
    agent(&sub.join(format!("agent-{REVIEW}.jsonl")), &["go on"], "ok");

    let opened = |s: &str| {
        let o = open(&roots, s).unwrap_or_else(|e| panic!("{s}: {e:#}"));
        let me = Kin::new(&o.doc, o.family).me(&o.doc).map(|c| (c.id.clone(), c.kind));
        (o.name, o.doc.title, me)
    };
    let second = ("da50b299/x~ateam-x-2".to_string(), "second x".to_string(), Some(("ateam-x-2222".to_string(), DocKind::Teammate)));
    assert_eq!(opened("da50b299/x~ateam-x-2"), second);
    assert_eq!(opened("ateam-x-2222"), second, "by id, the child is the one opened, not the first of its name");
    assert_eq!(opened("da50b299/x~ateam-x-1").1, "first x");
    let both = err(&roots, "da50b299/x");
    assert!(both.contains("da50b299/x~ateam-x-1 (teammate), da50b299/x~ateam-x-2 (teammate)"), "{both}");

    assert_eq!(opened("da50b299/a6563289").2, Some((REVIEW.to_string(), DocKind::Subagent)));
    let twin = opened("da50b299/wf_c9ba42b7/a6563289");
    assert_eq!((twin.0.as_str(), twin.2), ("da50b299/wf_c9ba42b7/a6563289", Some((REVIEW.to_string(), DocKind::WorkflowAgent))));
    assert_eq!(opened(&format!("{SID}/{RUN}/{REVIEW}")).0, "da50b299/wf_c9ba42b7/a6563289");
    let by_id = err(&roots, REVIEW);
    assert!(by_id.contains("da50b299/a6563289 (subagent), da50b299/wf_c9ba42b7/a6563289 (workflow_agent)"), "{by_id}");
    assert!(err(&roots, "da50b299/a70cd75ca/a6563289").starts_with("no child 'a6563289' under da50b299/a70cd75c"));
}

#[test]
fn a_relative_path_to_a_child_file_opens_the_child() {
    let tmp = Tmp::new("addr-relative");
    let roots = roots(&tmp);
    let abs = project(&tmp).join(SID).join("subagents").join(format!("agent-{SUB}.jsonl"));
    let cwd = std::env::current_dir().unwrap();
    let up = "../".repeat(cwd.components().count() - 1);
    let rel = format!("{up}{}", abs.display().to_string().trim_start_matches('/'));
    assert_eq!(named(&roots, &rel).0, "da50b299/a70cd75c");
    let dotted = abs.parent().unwrap().join("..").join("subagents").join(".").join(format!("agent-{SUB}.jsonl"));
    assert_eq!(named(&roots, &dotted.display().to_string()).0, "da50b299/a70cd75c");
}

#[test]
fn a_forks_address_for_an_inherited_worker_opens_it_as_its_owners() {
    let tmp = Tmp::new("addr-inherited");
    let roots = roots(&tmp);
    let o = open(&roots, "a9d23263/stage2-integrator").unwrap();
    assert_eq!((o.name.as_str(), o.doc.origin.parent.as_deref()), ("0a572bd7/stage2-integrator", Some(COORD)));
    assert_eq!(o.family.map(|f| f.parent), Some(COORD.to_string()));
    let missing = err(&roots, "a9d23263/nope");
    assert!(missing.contains("its children: board") && !missing.contains("stage2-integrator"), "{missing}");
    assert_eq!(named(&roots, "a9d23263/board").0, "a9d23263/board", "the fork's copy of the board stays readable");
}

#[test]
fn a_childs_or_an_orphaned_sessions_id_opens_it_in_capitals() {
    let tmp = Tmp::new("addr-capitals");
    let spawned = codex::testkit::Root::of(&["spawn"]);
    let roots = Roots { codex: Some(spawned.dir.clone()), ..roots(&tmp) };
    let runs = project(&tmp).join(SID).join("subagents").join("workflows");
    agent(&runs.join("wf_0badcafe-111").join("agent-a7770000000000001.jsonl"), &["unrecorded"], "ok");
    let orphan = project(&tmp).join("0be1d000-1111-4222-8333-444444444444").join("subagents");
    agent(&orphan.join("agent-a5550000000000001.jsonl"), &["Look around"], "Looked.");
    for (typed, name, kind) in [
        ("A70CD75C", "da50b299/a70cd75c", DocKind::Subagent),
        ("A6563289", "da50b299/a6563289", DocKind::WorkflowAgent),
        ("WF_C9BA42B7", "da50b299/wf_c9ba42b7", DocKind::Workflow),
        ("WF_0BADCAFE", "da50b299/wf_0badcafe", DocKind::Workflow),
        ("01A24D63-69", "01a24d63/child", DocKind::Subagent),
    ] {
        let (opened, is, _) = named(&roots, typed);
        assert_eq!((opened.as_str(), is), (name, kind), "{typed}");
    }
    assert_eq!(open_tree(&roots, "0BE1D000").unwrap().name, "0be1d000");
}

#[test]
fn a_session_dir_whose_transcript_is_gone_still_opens_its_children() {
    let tmp = Tmp::new("addr-orphan");
    let roots = roots(&tmp);
    let orphan = "0be1d000-1111-4222-8333-444444444444";
    let sub = project(&tmp).join(orphan).join("subagents");
    put_json(&sub.join("agent-a5550000000000001.meta.json"), json!({"agentType": "Explore", "description": "look"}));
    agent(&sub.join("agent-a5550000000000001.jsonl"), &["Look around"], "Looked.");
    assert_eq!(named(&roots, "0be1d000/a5550000"), ("0be1d000/a5550000".to_string(), DocKind::Subagent, "a5550000000000001".to_string()));
    assert_eq!(named(&roots, "a5550000").0, "0be1d000/a5550000", "by id, under the address that opens it");
    assert_eq!(err(&roots, "0be1d000"), format!("{orphan}: transcript missing; its dir holds 1 subagent → ccm session tree 0be1d000"));
    let opened = open_tree(&roots, "0be1d000").unwrap();
    assert_eq!((opened.name.as_str(), opened.doc.turns.len(), opened.doc.title.as_str()), ("0be1d000", 0, "(transcript missing)"));
    let kin = super::super::about::Kin::new(&opened.doc, opened.family);
    let tree = super::super::tree::build(&opened.doc, &kin, &opened.name);
    assert_eq!(tree.subagents.iter().map(|a| a.addr.as_str()).collect::<Vec<_>>(), ["0be1d000/a5550000"]);
    assert!(err(&roots, "0be1d0001").contains("not found"), "an id no dir starts with is still not found");
}
