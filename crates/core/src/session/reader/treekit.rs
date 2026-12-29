//! Session families on disk for tests: a Claude Code root with a session, its subagent, teammate and two-phase
//! workflow run, and an Antigravity root with a swarm coordinator, a worker, an `invoke_subagent` child and a fork.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use uuid::Uuid;

use super::testkit::Lines;
use crate::store::agy::testkit::Fixture;
use crate::store::paths::Roots;

pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(tag: &str) -> Tmp {
        let dir = std::env::temp_dir().join(format!("ccm-tree-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }

    pub fn roots(&self) -> Roots {
        Roots { claude: Some(self.0.join("claude")), agy: Some(self.0.join("agy")), ..Roots::default() }
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub fn put_json(path: &Path, v: Value) {
    put(path, &v.to_string());
}

pub const SID: &str = "da50b299-0885-4eea-ac7e-13ed71b4c3a9";
/// A second session whose id shares SUB's first characters, so a bare `a70c` prefix is ambiguous.
pub const SID2: &str = "a70c0000-1111-4222-8333-444444444444";
pub const RUN: &str = "wf_c9ba42b7-7fd";
pub const REVIEW: &str = "a65632894a80d0065";
pub const LATE: &str = "a0000000000000003";
pub const FAILING: &str = "a0000000000000002";
pub const STRAY: &str = "a0000000000000004";
pub const EXTRA: &str = "a00000000000000ff";
pub const SUB: &str = "a70cd75ca0f100098";
pub const MATE: &str = "acompanion-main-cf8c177509465845";
pub const REVIEW_TASK: &str = "You are reviewing PR 2155 at head f02f52497.";

pub fn project(tmp: &Tmp) -> PathBuf {
    tmp.0.join("claude").join("projects").join("-work-app")
}

/// A subagent transcript at `path` with `prompts`, then `reply` and one Bash call.
pub fn agent(path: &Path, prompts: &[&str], reply: &str) {
    let mut l = Lines::new();
    l.sidechain = true;
    for (i, p) in prompts.iter().enumerate() {
        l.user(&format!("f{i}"), p);
    }
    l.assistant("e1", reply, &[("t1", "Bash", json!({ "command": "go test ./..." }))]).result("e2", "t1", "ok", false);
    l.write(path);
}

/// The Claude Code session `SID`, whose Workflow call ran `RUN` and whose Agent call spawned `SUB`, with a
/// teammate `MATE` whose transcript opens with a teammate message, and the session `SID2`.
pub fn claude(tmp: &Tmp) -> PathBuf {
    let project = project(tmp);
    let file = project.join(format!("{SID}.jsonl"));
    let mut l = Lines::new();
    l.user("a1", "review the PR")
        .assistant("b1", "", &[("toolu_1", "Workflow", json!({ "script": "x" })), ("toolu_2", "Agent", json!({ "prompt": "y" }))])
        .result("c1", "toolu_1", &format!("Task ID: w1\nRun ID: {RUN}\n"), false)
        .result("c2", "toolu_2", &format!("Spawned.\nagentId: {SUB} (internal ID)"), false)
        .assistant("b2", "Done.", &[]);
    l.write(&file);
    Lines::new().user("d1", "another session").write(&project.join(format!("{SID2}.jsonl")));

    let sub = project.join(SID).join("subagents");
    put_json(&sub.join(format!("agent-{SUB}.meta.json")), json!({"agentType": "general-purpose", "description": "/code-review", "name": "code-review", "spawnDepth": 1}));
    agent(&sub.join(format!("agent-{SUB}.jsonl")), &["Review the diff"], "Reviewed.");
    put_json(
        &sub.join(format!("agent-{MATE}.meta.json")),
        json!({"agentType": "companion-main", "name": "companion-main", "spawnDepth": 0, "taskKind": "in_process_teammate", "teamName": "t", "spawnedAgentType": "general-purpose"}),
    );
    agent(&sub.join(format!("agent-{MATE}.jsonl")), &[r#"<teammate-message teammate_id="team-lead" summary="Track main">Track main</teammate-message>"#], "On it.");
    workflow(&project.join(SID));
    file
}

/// `RUN` under the session dir `dir`: phase 1 holds agents of `index` 1 and 3, phase 2 the failed agent of `index`
/// 2 that left no files, and an agent naming phase 9 and an agent file the record does not list fall in neither.
pub fn workflow(dir: &Path) {
    let agent_item = |index: u64, phase: u64, label: &str, id: &str, state: &str, started: u64| {
        json!({"type": "workflow_agent", "index": index, "phaseIndex": phase, "label": label, "agentId": id,
               "model": "claude-opus-5-5", "state": state, "attempt": 1, "tokens": 1200, "toolCalls": 25,
               "durationMs": 239721, "startedAt": started, "promptPreview": "You are reviewing", "resultPreview": "{\"verdict\":"})
    };
    put_json(
        &dir.join("workflows").join(format!("{RUN}.json")),
        json!({
            "runId": RUN, "taskId": "w1", "workflowName": "review-pr2155", "status": "completed", "durationMs": 900000,
            "defaultModel": "claude-opus-5-5", "agentCount": 5, "totalTokens": 6000, "totalToolCalls": 125,
            "scriptPath": "/elsewhere/x.js", "script": "phase('Review')", "args": {"pr": 2155}, "logs": ["one", "two"],
            "result": {"ok": true}, "error": null, "summary": "2 findings", "startTime": 1791299033620u64,
            "phases": [{"title": "Review", "detail": "one finder per dimension"}, {"title": "Verify"}],
            "workflowProgress": [
                {"type": "workflow_phase", "index": 1, "title": "Review"},
                agent_item(3, 1, "review:late", LATE, "done", 1791299040000),
                agent_item(2, 2, "verify:a", FAILING, "failed", 1791299050000),
                agent_item(1, 1, "review:topup-logic", REVIEW, "done", 1791299033685),
                agent_item(4, 9, "stray", STRAY, "done", 1791299060000),
                {"type": "workflow_phase", "index": 2, "title": "Verify"},
            ],
        }),
    );
    let agents = dir.join("subagents").join("workflows").join(RUN);
    let journal = [
        json!({"type": "launched"}),
        json!({"type": "started", "agentId": REVIEW, "label": "review:topup-logic", "phase": "Review"}),
        json!({"type": "result", "agentId": REVIEW, "result": {"findings": [{"line": 1}]}}),
        json!({"type": "result", "agentId": REVIEW, "result": {"findings": [{"line": 66, "claim": "x".repeat(500)}]}}),
        json!({"type": "result", "agentId": LATE, "result": "plain text"}),
        json!({"type": "started", "agentId": EXTRA, "label": "extra:label", "phase": "Review"}),
    ];
    put(&agents.join("journal.jsonl"), &journal.map(|j| j.to_string()).join("\n"));
    let framed = format!("[Workflow harness — computed task] The task follows:\n  {REVIEW_TASK} {}", "Look closely. ".repeat(40));
    agent(&agents.join(format!("agent-{REVIEW}.jsonl")), &["[Workflow harness — user request] review all new changes", &framed], "");
    put_json(&agents.join(format!("agent-{REVIEW}.meta.json")), json!({"agentType": "workflow-subagent", "description": "review:topup-logic", "workflowPhase": "Review"}));
    let blocks = json!({"type": "user", "uuid": "11111111-0000-0000-0000-000000000000", "isSidechain": true,
                        "message": {"role": "user", "content": [{"type": "text", "text": "Check the late thing"}, {"type": "text", "text": " "}]}});
    put(&agents.join(format!("agent-{LATE}.jsonl")), &format!("{blocks}\n"));
    agent(&agents.join(format!("agent-{STRAY}.jsonl")), &["stray prompt"], "");
    agent(&agents.join(format!("agent-{EXTRA}.jsonl")), &["extra prompt"], "");
}

pub const COORD: &str = "0a572bd7-e360-4086-b660-d0cb70f429e5";
pub const WORKER: &str = "bc96853b-0000-4000-8000-000000000001";
pub const PERSONA: &str = "5c873c79-0000-4000-8000-000000000003";
pub const FORK: &str = "a9d23263-a867-47d8-935f-e9c454ea6613";

pub fn agy_root(tmp: &Tmp) -> PathBuf {
    tmp.0.join("agy")
}

pub fn swarm_dir(root: &Path, cid: &str) -> PathBuf {
    root.join("brain").join(cid).join(".system_generated").join("swarm")
}

/// The coordinator `COORD`, whose swarm runs `WORKER` and whose `invoke_subagent` spawned `PERSONA`, and `FORK`,
/// a fork holding a copy of that swarm. The board's lines are out of order.
pub fn agy(tmp: &Tmp) -> PathBuf {
    let root = agy_root(tmp);
    let id = |s: &str| Uuid::parse_str(s).unwrap();
    let spawned = format!(r#"{{"conversationId": "{PERSONA}"}}"#);
    let added = format!(r#"{{"status":"added","name":"stage2-integrator","conversation_id":"{WORKER}"}}"#);
    let coord = Fixture::new(&root, id(COORD), "/work/kb")
        .user("audit the KB")
        .planner("", &[("invoke_subagent", json!({ "Role": "System Cartographer" })), ("swarm", json!({ "Action": "add" }))])
        .result(&spawned)
        .result(&added)
        .write();
    Fixture::new(&root, id(WORKER), "/work/kb").planner("Integrating.", &[]).write();
    Fixture::new(&root, id(PERSONA), "/work/kb").planner("Mapped the system.", &[]).write();
    Fixture::new(&root, id(FORK), "/work/kb").user("what did the swarm find").write();
    for cid in [COORD, FORK] {
        let dir = swarm_dir(&root, cid);
        put_json(&dir.join("swarm.json"), json!({"version": 1, "backend": "local", "swarm_id": COORD, "created_at": "2026-11-30T19:35:19Z"}));
        put_json(
            &dir.join("members.json"),
            json!({"title": "KB Full Audit", "members": {
                "coordinator": {"conversation_id": COORD, "role": "coordinator", "model": "gemini-4-neon-high", "phase": "RUNNING"},
                "stage2-integrator": {"conversation_id": WORKER, "role": "worker", "model": "gemini-4-neon-high", "workspace_mode": "inherit",
                                      "phase": "KILLED", "last_read_seq": 2, "killed": true, "wake_mode": "mentions"},
            }}),
        );
        put_json(&dir.join("plan.json"), json!({"goal": {"title": "Audit the KB"}, "tasks": {"stage2-integrator": "integrate"}, "threads": []}));
        let lines = [
            json!({"seq": 2, "agent": "stage2-integrator", "text": "done", "time": "2026-12-01 01:09:00", "request_id": "BEEF0002-0000-4000-8000-000000000000"}),
            json!({"seq": 1, "agent": "coordinator", "text": "@stage2-integrator go", "time": "2026-12-01 01:07:51", "kind": "brief", "request_id": "beef0001-0000-4000-8000-000000000000"}),
        ];
        put(&dir.join("board.jsonl"), &lines.map(|l| l.to_string()).join("\n"));
    }
    let subagents = coord.subagents_dir();
    put_json(&subagents.join(format!("{WORKER}.json")), json!({"conversationId": WORKER, "subagentDescriptor": {"typeName": "worker", "role": "Swarm Worker (stage2-integrator)"}, "spawnStepIndex": 1}));
    put_json(&subagents.join(format!("{PERSONA}.json")), json!({"conversationId": PERSONA, "subagentDescriptor": {"typeName": "self", "role": "System Cartographer"}, "spawnStepIndex": 1}));
    root
}

/// Unbudgeted options whose hints name the document `session`.
pub fn opts(session: &str) -> super::view::Opts {
    use super::view::{Detail, Opts, Zone, DEFAULT_CAP};
    Opts { detail: Detail::Calls, cap: DEFAULT_CAP, budget: None, zone: Zone::Utc, cmd: "ccm session".into(), session: session.into() }
}

/// The top-level document at `path`, marked from its family as `read` shows it.
pub fn marked(path: &Path) -> super::Doc {
    let mut doc = super::Doc::open(path).unwrap();
    let kin = super::about::Kin::new(&doc, None);
    super::marks::mark(&mut doc, &kin);
    doc
}
