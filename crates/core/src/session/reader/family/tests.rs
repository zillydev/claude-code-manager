use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use uuid::Uuid;

use super::*;
use crate::session::reader::{Call, CallResult, Kind, Part, Turn};

struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Tmp {
        let dir = std::env::temp_dir().join(format!("ccm-family-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn put_json(path: &Path, v: Value) {
    put(path, &v.to_string());
}

const SID: &str = "da50b299-0885-4eea-ac7e-13ed71b4c3a9";
const RUN: &str = "wf_c9ba42b7-7fd";
const REVIEW: &str = "a65632894a80d0065";

/// A Claude session with a forked-skill subagent, a nested subagent sharing its first 8 characters, a teammate, a
/// two-phase workflow run (one agent known only from its record, one file the record does not name) and the agent
/// files of a run with no record yet.
fn claude_session(tmp: &Tmp) -> PathBuf {
    let file = tmp.0.join(format!("{SID}.jsonl"));
    put(&file, "");
    let dir = tmp.0.join(SID);
    let sub = dir.join("subagents");
    put_json(
        &sub.join("agent-a70cd75ca0f100098.meta.json"),
        json!({"agentType": "general-purpose", "description": "/code-review high", "name": "code-review", "spawnDepth": 1, "toolUseId": "toolu_9"}),
    );
    put(&sub.join("agent-a70cd75ca0f100098.jsonl"), "");
    put(&sub.join("agent-a70cd75ca0f100098.forked-skill.json"), "{}");
    put(&sub.join("agent-a70cd75ca0f100098.forked-skill.marker.json"), "{}");
    put_json(
        &sub.join("agent-a70cd75cbbbb00001.meta.json"),
        json!({"agentType": "Explore", "description": "find callers", "parentAgentId": "a70cd75ca0f100098", "spawnDepth": 2, "worktreePath": "/w"}),
    );
    put(&sub.join("agent-a70cd75cbbbb00001.jsonl"), "");
    put_json(
        &sub.join("agent-acompanion-main-cf8c177509465845.meta.json"),
        json!({"agentType": "companion-main", "name": "companion-main", "spawnDepth": 0, "taskKind": "in_process_teammate", "teamName": "session-4493c77f", "color": "blue", "spawnedAgentType": "general-purpose", "model": "fable"}),
    );
    put(&sub.join("agent-acompanion-main-cf8c177509465845.jsonl"), "");
    let agent = |index: u64, phase: u64, label: &str, id: &str| {
        let title = ["Review", "Verify"][phase as usize - 1];
        json!({"type": "workflow_agent", "index": index, "phaseIndex": phase, "phaseTitle": title,
               "label": label, "agentId": id, "model": "claude-opus-5-5", "state": "done", "tokens": 1200, "toolCalls": 25,
               "durationMs": 240000, "promptPreview": "You are reviewing", "resultPreview": "{}"})
    };
    put_json(
        &dir.join("workflows").join(format!("{RUN}.json")),
        json!({
            "runId": RUN, "workflowName": "review-pr2155-revision", "status": "completed", "durationMs": 900000,
            "defaultModel": "claude-opus-5-5", "agentCount": 3, "totalTokens": 3600, "totalToolCalls": 60,
            "scriptPath": "/elsewhere/scripts/x.js", "script": "phase('Review')", "summary": "2 findings", "startTime": 1791299033620u64,
            "phases": [{"title": "Review", "detail": "one finder per dimension"}, {"title": "Verify", "detail": "skeptic per finding"}],
            "workflowProgress": [
                {"type": "workflow_phase", "index": 1, "title": "Review"},
                agent(3, 2, "verify:b", "a0000000000000003"),
                agent(1, 1, "review:topup-logic", REVIEW),
                {"type": "workflow_phase", "index": 2, "title": "Verify"},
                agent(2, 2, "verify:a", "a0000000000000002"),
            ],
        }),
    );
    std::fs::create_dir_all(dir.join("workflows").join("scripts")).unwrap();
    let agents = sub.join("workflows").join(RUN);
    put(&agents.join("journal.jsonl"), "{\"type\":\"launched\"}\n");
    for id in [REVIEW, "a0000000000000002", "a00000000000000ff"] {
        put_json(&agents.join(format!("agent-{id}.meta.json")), json!({"agentType": "workflow-subagent", "description": "x", "workflowPhase": "Review"}));
        put(&agents.join(format!("agent-{id}.jsonl")), "");
    }
    put(&sub.join("workflows").join("wf_feedbeef-001").join("agent-a1234567890abcdef.jsonl"), "");
    file
}

fn kinds(f: &Family) -> Vec<(&str, &str)> {
    f.children.iter().map(|c| (c.kind.as_str(), c.short.as_str())).collect()
}

#[test]
fn an_opencode_session_s_handle_keeps_8_characters_after_the_prefix_every_id_has() {
    let family = |id| Family::at(Path::new("/none"), Provider::Claude, id).short().to_owned();
    assert_eq!((family("ses_0d43eb1c2ffeAbCd").as_str(), family(SID).as_str()), ("ses_0d43eb1c", "da50b299"));
}

#[test]
fn a_claude_session_lists_each_kind_of_child_with_its_metadata() {
    let tmp = Tmp::new("claude");
    let f = Family::at(&claude_session(&tmp), Provider::Claude, SID);
    assert_eq!(f.short.get(), None, "a handle can take every session's id to work out, so nobody pays for one unasked");
    assert_eq!(f.short(), "da50b299");
    assert_eq!(
        kinds(&f),
        [
            ("subagent", "a70cd75ca"),
            ("subagent", "a70cd75cb"),
            ("teammate", "companion-main"),
            ("workflow", "wf_c9ba42b7"),
            ("workflow_agent", "a6563289"),
            ("workflow_agent", "a0000000000000002"),
            ("workflow_agent", "a0000000000000003"),
            ("workflow_agent", "a00000000000000f"),
            ("workflow", "wf_feedbeef"),
            ("workflow_agent", "a1234567"),
        ]
    );
    let skill = f.get("a70cd75ca0f100098").unwrap();
    assert_eq!((skill.name.as_deref(), skill.role.as_deref(), skill.tool_use_id.as_deref()), (Some("code-review"), Some("general-purpose"), Some("toolu_9")));
    assert!(skill.path.ends_with("subagents/agent-a70cd75ca0f100098.jsonl"));
    let nested = f.get("a70cd75cbbbb00001").unwrap();
    assert_eq!(nested.parent_agent.as_deref(), Some("a70cd75ca0f100098"));
    assert_eq!((nested.meta["spawnDepth"].clone(), nested.meta["worktreePath"].clone()), (json!(2), json!("/w")));

    let mate = f.get("acompanion-main-cf8c177509465845").unwrap();
    assert_eq!(mate.role.as_deref(), Some("general-purpose"));
    let keys: Vec<&str> = mate.meta.keys().map(String::as_str).collect();
    assert_eq!(keys.len(), 5);
    assert_eq!((mate.meta["teamName"].clone(), mate.meta["color"].clone()), (json!("session-4493c77f"), json!("blue")));

    let run = f.get(RUN).unwrap();
    assert_eq!((run.name.as_deref(), run.description.as_deref()), (Some("review-pr2155-revision"), Some("2 findings")));
    assert_eq!((run.meta["status"].clone(), run.meta["agentCount"].clone()), (json!("completed"), json!(3)));
    assert_eq!(run.meta["phases"].as_array().unwrap().len(), 2);
    assert!(!run.meta.contains_key("script") && !run.meta.contains_key("workflowProgress"));

    let review = f.get(REVIEW).unwrap();
    assert_eq!((review.workflow.as_deref(), review.description.as_deref()), (Some(RUN), Some("review:topup-logic")));
    assert_eq!((review.meta["call"].clone(), review.meta["phaseTitle"].clone(), review.meta["toolCalls"].clone()), (json!("1.1"), json!("Review"), json!(25)));
    let calls: Vec<Value> = ["a0000000000000002", "a0000000000000003"].iter().map(|id| f.get(id).unwrap().meta["call"].clone()).collect();
    assert_eq!(calls, [json!("2.1"), json!("2.2")]);
    let preview_only = f.get("a0000000000000003").unwrap();
    assert!(!preview_only.path.exists() && preview_only.path.ends_with(format!("{RUN}/agent-a0000000000000003.jsonl")));
    assert_eq!(f.get("a00000000000000ff").unwrap().meta["call"], json!("3.1"), "a file the record does not list is in the (no phase) turn");
    let unrecorded = f.get("wf_feedbeef-001").unwrap();
    assert_eq!((unrecorded.meta["status"].clone(), unrecorded.meta["agentCount"].clone()), (json!("no run record"), json!(1)));
    assert!(unrecorded.path.ends_with("subagents/workflows/wf_feedbeef-001"), "a run with no record is its agents' dir");
    assert_eq!(f.get("a1234567890abcdef").unwrap().meta["call"], json!("1.1"), "its run's document calls it as the record would");
    assert_eq!(f.get("a1234567890abcdef").unwrap().workflow.as_deref(), Some("wf_feedbeef-001"));

    let c = f.counts();
    assert_eq!((c.subagents, c.teammates, c.workflows, c.workflow_agents, c.swarm_workers, c.board_posts), (2, 1, 2, 5, 0, 0));
}

#[test]
fn a_child_is_selected_by_handle_name_or_id_prefix_and_an_ambiguous_one_lists_scoped_addresses() {
    let tmp = Tmp::new("select");
    let f = Family::at(&claude_session(&tmp), Provider::Claude, SID);
    let id = |sel: &str| f.select(sel).map(|c| c.id.clone()).map_err(|e| e.to_string());
    assert_eq!(id("wf_c9ba42b7").unwrap(), RUN);
    assert_eq!(id("WF_C9BA").unwrap(), RUN);
    assert_eq!(id(RUN).unwrap(), RUN);
    assert_eq!(id("a6563289").unwrap(), REVIEW);
    assert_eq!(id("code-review").unwrap(), "a70cd75ca0f100098");
    assert_eq!(id("companion-main").unwrap(), "acompanion-main-cf8c177509465845");
    assert_eq!(id("a70cd75cb").unwrap(), "a70cd75cbbbb00001");
    let ambiguous = id("a70cd").unwrap_err();
    assert!(ambiguous.contains("matches 2 children of da50b299"), "{ambiguous}");
    assert!(ambiguous.contains("da50b299/a70cd75ca (subagent)") && ambiguous.contains("da50b299/a70cd75cb (subagent)"), "{ambiguous}");
    let missing = id("nope").unwrap_err();
    assert!(missing.starts_with("no child 'nope' in da50b299; its children: a70cd75ca, a70cd75cb, companion-main, wf_c9ba42b7"), "{missing}");
    assert!(id("a7").is_err(), "a prefix under 4 characters names nothing");
    assert_eq!(f.addr(f.get(RUN).unwrap()), "da50b299/wf_c9ba42b7");
}

#[test]
fn an_agent_id_that_is_not_hex_is_handled_by_its_name_else_by_a_prefix_that_does_not_end_in_a_dash() {
    let tmp = Tmp::new("nonhex");
    let file = tmp.0.join(format!("{SID}.jsonl"));
    put(&file, "");
    let sub = tmp.0.join(SID).join("subagents");
    for (id, name) in [("aremind-me-what-ff22e66c7add5365", "remind-me-what"), ("abc-def-1111", "x"), ("aqq-zzz-2222", "x")] {
        put_json(&sub.join(format!("agent-{id}.meta.json")), json!({"agentType": "fork", "name": name}));
        put(&sub.join(format!("agent-{id}.jsonl")), "");
    }
    let f = Family::at(&file, Provider::Claude, SID);
    assert_eq!(kinds(&f), [("subagent", "abc-def-1"), ("subagent", "aqq-zzz-2"), ("subagent", "remind-me-what")]);
    for c in &f.children {
        assert_eq!(f.select(&c.short).unwrap().id, c.id, "{} opens its child", c.short);
    }
}

#[test]
fn a_child_with_no_prompt_takes_its_name_then_role_then_description() {
    let mut c = Child::new("x".into(), DocKind::Subagent, PathBuf::new());
    assert_eq!(c.title_fallback(), None);
    c.description = Some("audit".into());
    assert_eq!(c.title_fallback(), Some("audit"));
    c.role = Some("Decision Archaeologist".into());
    assert_eq!(c.title_fallback(), Some("Decision Archaeologist"));
    c.name = Some("stage2-integrator".into());
    assert_eq!(c.title_fallback(), Some("stage2-integrator"));
}

#[test]
fn a_session_with_no_child_files_has_an_empty_family() {
    let tmp = Tmp::new("empty");
    let file = tmp.0.join(format!("{SID}.jsonl"));
    put(&file, "");
    let f = Family::at(&file, Provider::Claude, SID);
    assert!(f.is_empty());
    assert_eq!(f.counts(), Counts::default());
    let err = f.select("board").unwrap_err().to_string();
    assert_eq!(err, "no child 'board': da50b299 has no subagents, teammates, workflows or swarm");
}

const COORD: &str = "0a572bd7-e360-4086-b660-d0cb70f429e5";
const STAGE2: &str = "bc96853b-0000-4000-8000-000000000001";
const SHARD: &str = "bc96853b-0000-4000-8000-000000000002";
const PERSONA: &str = "5c873c79-0000-4000-8000-000000000003";
const PERSONA2: &str = "5c873c79-0000-4000-8000-000000000004";

fn generated(root: &Path, cid: &str) -> PathBuf {
    root.join("brain").join(cid).join(".system_generated")
}

fn db(root: &Path, cid: &str) -> PathBuf {
    root.join("conversations").join(format!("{cid}.db"))
}

/// A swarm run by `owner`, under `cid`'s `brain/` (a fork's copy when they differ).
fn swarm(root: &Path, cid: &str, owner: &str) {
    let dir = generated(root, cid).join("swarm");
    put_json(&dir.join("swarm.json"), json!({"version": 1, "backend": "local", "swarm_id": owner, "created_at": "2026-11-30T19:35:19Z"}));
    let member = |id: &str, role: &str, phase: &str| {
        json!({"conversation_id": id, "role": role, "model": "gemini-4-neon-high", "workspace_mode": "inherit", "phase": phase,
               "wake_mode": "mentions", "last_read_seq": 10, "killed": phase == "KILLED", "last_nudged_seq": 10})
    };
    put_json(
        &dir.join("members.json"),
        json!({"title": "KB Full Audit", "members": {
            "coordinator": member(owner, "coordinator", "RUNNING"),
            "stage2-integrator": member(STAGE2, "worker", "KILLED"),
            "shard-atlas": member(SHARD, "worker", "RUNNING"),
        }}),
    );
    put_json(&dir.join("plan.json"), json!({"goal": {"title": "Audit"}, "tasks": {"shard-atlas": "audit"}, "threads": []}));
    put(&dir.join("board.jsonl"), "{\"seq\":1,\"agent\":\"coordinator\",\"text\":\"@shard-atlas go\",\"kind\":\"brief\"}\n{\"seq\":2,\"agent\":\"shard-atlas\",\"text\":\"done\"}\n");
}

fn manifest(root: &Path, cid: &str, child: &str, type_name: &str, role: &str) {
    put_json(
        &generated(root, cid).join("subagents").join(format!("{child}.json")),
        json!({"conversationId": child, "subagentDescriptor": {"typeName": type_name, "role": role}, "state": "SUBAGENT_STATE_KILLED", "spawnStepIndex": 85}),
    );
}

#[test]
fn an_agy_coordinator_lists_its_workers_subagents_and_board() {
    let tmp = Tmp::new("agy");
    let root = &tmp.0;
    swarm(root, COORD, COORD);
    manifest(root, COORD, STAGE2, "worker", "Swarm Worker (stage2-integrator)");
    manifest(root, COORD, PERSONA, "self", "System Cartographer");
    manifest(root, COORD, PERSONA2, "self", "Decision Archaeologist");
    let f = Family::at(&db(root, COORD), Provider::Agy, COORD);
    assert_eq!(f.inherited_from, None);
    assert_eq!(
        kinds(&f),
        [
            ("swarm_worker", "shard-atlas"),
            ("swarm_worker", "stage2-integrator"),
            ("subagent", "5c873c79-0000-4000-8000-000000000003"),
            ("subagent", "5c873c79-0000-4000-8000-000000000004"),
            ("swarm_board", "board"),
        ]
    );
    let worker = f.select("stage2-integrator").unwrap();
    assert_eq!((worker.id.as_str(), worker.path.clone()), (STAGE2, db(root, STAGE2)));
    assert_eq!(
        (worker.meta["swarm_id"].clone(), worker.meta["phase"].clone(), worker.meta["killed"].clone(), worker.meta["state"].clone()),
        (json!(COORD), json!("KILLED"), json!(true), json!("SUBAGENT_STATE_KILLED"))
    );
    assert!(!worker.meta.contains_key("last_nudged_seq"));
    assert_eq!(worker.meta["role"], json!("worker"));
    let persona = f.select("5c873c79-0000-4000-8000-000000000003").unwrap();
    assert_eq!((persona.role.as_deref(), persona.title_fallback()), (Some("System Cartographer"), Some("System Cartographer")));
    assert_eq!(persona.meta["typeName"], json!("self"));
    let board = f.select("board").unwrap();
    assert!(board.path.ends_with("swarm/board.jsonl"));
    assert_eq!((board.meta["posts"].clone(), board.meta["title"].clone(), board.meta["goal"]["title"].clone()), (json!(2), json!("KB Full Audit"), json!("Audit")));
    assert_eq!(board.meta["members"][0], json!({"name": "coordinator", "conversation_id": COORD, "role": "coordinator", "model": "gemini-4-neon-high", "workspace_mode": "inherit", "phase": "RUNNING", "last_read_seq": 10, "killed": false}));
    let err = f.select("bc96853b").unwrap_err().to_string();
    assert!(err.contains("0a572bd7/shard-atlas") && err.contains("0a572bd7/stage2-integrator"), "{err}");
    let c = f.counts();
    assert_eq!((c.subagents, c.swarm_workers, c.board_posts), (2, 2, 2));
}

#[test]
fn a_fork_s_copied_swarm_is_inherited_and_left_out_of_its_counts() {
    let tmp = Tmp::new("agy-fork");
    let root = &tmp.0;
    let fork = "a9d23263-a867-47d8-935f-e9c454ea6613";
    swarm(root, fork, COORD);
    let f = Family::at(&db(root, fork), Provider::Agy, fork);
    assert_eq!(f.inherited_from.as_deref(), Some(COORD));
    assert!(f.children.iter().all(|c| c.inherited));
    assert_eq!(f.children.len(), 3, "two workers and the board; the coordinator is not a child");
    assert_eq!(f.counts(), Counts::default());
    let board = f.select("board").unwrap();
    assert_eq!((board.meta["swarm_id"].clone(), board.meta["inherited_from"].clone()), (json!(COORD), json!(COORD)));
}

#[test]
fn an_agy_worker_the_roster_does_not_list_is_named_by_its_manifest_role() {
    let tmp = Tmp::new("agy-manifest-worker");
    let root = &tmp.0;
    manifest(root, COORD, STAGE2, "worker", "Swarm Worker (stage2-integrator)");
    let f = Family::at(&db(root, COORD), Provider::Agy, COORD);
    assert_eq!(kinds(&f), [("swarm_worker", "stage2-integrator")]);
    assert!(!f.children[0].meta.contains_key("role"));
}

fn call(k: usize, id: &str, name: &str, result: &str) -> Part {
    Part::Call(Call {
        k,
        id: id.to_string(),
        name: name.to_string(),
        input: json!({}),
        result: Some(CallResult { text: result.to_string(), is_error: false, images: 0 }),
    })
}

fn doc_of(path: PathBuf, provider: Provider, turns: Vec<Vec<Part>>) -> Doc {
    let turns = turns
        .into_iter()
        .enumerate()
        .map(|(i, parts)| Turn { n: i + 1, id: String::new(), uuids: Vec::new(), segment: 1, kind: Kind::Assistant, ts: None, parts, fork: None, reply: None })
        .collect();
    Doc {
        session_id: SID.to_string(),
        provider,
        title: String::new(),
        path,
        cwd: None,
        git_branch: None,
        models: Vec::new(),
        efforts: Vec::new(),
        file_bytes: 0,
        segments: 1,
        abandoned: 0,
        turns,
        origin: Default::default(),
        forked_from: None,
    }
}

#[test]
fn spawn_links_come_from_result_text_then_from_a_meta_call_id() {
    let tmp = Tmp::new("links");
    let file = claude_session(&tmp);
    let doc = doc_of(
        file,
        Provider::Claude,
        vec![
            vec![call(1, "toolu_1", "Read", "agentId: a70cd75cbbbb00001 is only text here")],
            vec![
                call(1, "toolu_2", "Agent", "Spawned.\nagentId: a70cd75cbbbb00001 (internal ID - do not mention)"),
                call(2, "toolu_3", "Workflow", "Task ID: w1\nRun ID: wf_c9ba42b7-7fd\nTranscript dir: …"),
            ],
            vec![call(1, "toolu_9", "Skill", ""), call(2, "toolu_9b", "Agent", "agent_id: acompanion-main-cf8c177509465845")],
            vec![call(1, "toolu_4", "Agent", "agentId: a70cd75cbbbb00001")],
            vec![call(1, "toolu_5", "Agent", "agentId: a99999999999999 is no child of this session")],
        ],
    );
    let f = Family::of(&doc);
    let links = links(&doc, &f);
    assert_eq!(links.get("a70cd75cbbbb00001"), Some(&(1, 1)), "the first spawn call that names it, not a Read");
    assert_eq!(links.get(RUN), Some(&(1, 2)));
    assert_eq!(links.get("acompanion-main-cf8c177509465845"), Some(&(2, 2)));
    assert_eq!(links.get("a70cd75ca0f100098"), None, "a Skill call is no spawn op, so its meta call id links nothing");
    assert_eq!(links.len(), 3);

    let doc = doc_of(doc.path.clone(), Provider::Claude, vec![vec![call(1, "toolu_9", "Task", "Launched.")]]);
    assert_eq!(super::links(&doc, &f).get("a70cd75ca0f100098"), Some(&(0, 1)));
}

#[test]
fn agy_spawn_links_come_from_conversation_ids_in_spawn_and_swarm_results() {
    let tmp = Tmp::new("agy-links");
    let root = &tmp.0;
    swarm(root, COORD, COORD);
    manifest(root, COORD, PERSONA, "self", "System Cartographer");
    manifest(root, COORD, PERSONA2, "self", "Decision Archaeologist");
    let spawned = format!(r#"[{{"conversationId": "{PERSONA}"}}, {{"conversationId": "{PERSONA2}"}}]"#);
    let added = format!(r#"{{"status":"added","name":"stage2-integrator","conversation_id":"{STAGE2}"}}"#);
    let doc = doc_of(
        db(root, COORD),
        Provider::Agy,
        vec![
            vec![call(1, "s1", "invoke_subagent", &spawned)],
            vec![call(1, "s2", "read_board", &added), call(2, "s3", "swarm", &added)],
            vec![call(1, "s4", "swarm_wait", &format!(r#"{{"conversation_id":"{SHARD}"}}"#))],
            vec![call(1, "s5", "swarm", &format!(r#"{{"status":"killed","conversation_id":"{SHARD}"}}"#))],
        ],
    );
    let f = Family::of(&doc);
    let links = links(&doc, &f);
    assert_eq!((links.get(PERSONA), links.get(PERSONA2)), (Some(&(0, 1)), Some(&(0, 1))));
    assert_eq!(links.get(STAGE2), Some(&(1, 2)), "read_board is a message op, not a spawn");
    assert_eq!(links.get(SHARD), None, "only swarm add starts a worker");
}

#[test]
fn a_family_s_sources_are_every_child_file_and_the_files_a_swarm_is_read_from() {
    use crate::session::reader::treekit::{self, Tmp};
    let tmp = Tmp::new("sources");
    let session = treekit::claude(&tmp);
    let names = |paths: Vec<PathBuf>, base: &Path| -> Vec<String> {
        paths.iter().map(|p| p.strip_prefix(base).unwrap().to_string_lossy().into_owned()).collect()
    };
    let dir = session.with_extension("");
    let claude = names(Family::sources(&session, Provider::Claude), &dir);
    let run = format!("subagents/workflows/{}", treekit::RUN);
    for want in [
        format!("subagents/agent-{}.jsonl", treekit::SUB),
        format!("subagents/agent-{}.meta.json", treekit::MATE),
        format!("{run}/journal.jsonl"),
        format!("{run}/agent-{}.jsonl", treekit::REVIEW),
        format!("workflows/{}.json", treekit::RUN),
    ] {
        assert!(claude.contains(&want), "{want} in {claude:?}");
    }
    let mut sorted = claude.clone();
    sorted.sort();
    assert_eq!(claude, sorted, "sorted, so a signature over them does not depend on readdir order");

    let root = treekit::agy(&tmp);
    let db = root.join("conversations").join(format!("{}.db", treekit::COORD));
    let agy = names(Family::sources(&db, Provider::Agy), &root);
    let generated = format!("brain/{}/.system_generated", treekit::COORD);
    for want in [
        format!("{generated}/subagents/{}.json", treekit::WORKER),
        format!("conversations/{}.db", treekit::PERSONA),
        format!("conversations/{}.db-wal", treekit::PERSONA),
        format!("{generated}/swarm/board.jsonl"),
        format!("{generated}/swarm/members.json"),
    ] {
        assert!(agy.contains(&want), "{want} in {agy:?}");
    }
    assert!(Family::sources(&tmp.0.join("none.jsonl"), Provider::Claude).is_empty());
}
