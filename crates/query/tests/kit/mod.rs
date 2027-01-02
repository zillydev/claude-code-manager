//! Session files written by hand, and a root to put them under.

#![allow(dead_code)]

pub mod twins;

use std::path::PathBuf;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Value};

use claude_code_manager_core::store::opencode::testkit::{self as opencode, done};
use claude_code_manager_core::store::paths::{encode_project_dir, Roots};
use rusqlite::Connection;

use claude_code_manager_query::{sql, Scope, Sessions};

/// uuid whose first group is `tag` repeated, so tests can write ids by hand.
pub fn uid(tag: &str) -> String {
    let hex: String = tag.chars().cycle().take(8).collect();
    format!("{hex}-0000-0000-0000-000000000000")
}

#[derive(Clone)]
pub struct Lines {
    pub lines: Vec<Value>,
    last: Option<String>,
    clock: DateTime<Utc>,
    pub cwd: String,
}

impl Lines {
    /// A session started in `cwd` at 10:00 on 2026-03-01; each line is written a minute after the last.
    pub fn new(cwd: &str) -> Lines {
        Lines { lines: Vec::new(), last: None, clock: "2026-03-01T10:00:00.250Z".parse().unwrap(), cwd: cwd.to_string() }
    }

    pub fn at(&mut self, when: &str) -> &mut Self {
        self.clock = when.parse().unwrap();
        self
    }

    fn stamp(&mut self) -> String {
        let now = self.clock;
        self.clock += Duration::minutes(1);
        now.to_rfc3339_opts(SecondsFormat::Millis, true)
    }

    fn push(&mut self, kind: &str, id: &str, rest: Value) -> &mut Self {
        let mut v = json!({
            "type": kind,
            "uuid": uid(id),
            "parentUuid": self.last,
            "timestamp": self.stamp(),
            "cwd": self.cwd,
            "gitBranch": "main",
            "version": "2.1.300",
        });
        v.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
        self.lines.push(v);
        self.last = Some(uid(id));
        self
    }

    pub fn user(&mut self, id: &str, text: &str) -> &mut Self {
        self.push("user", id, json!({ "promptSource": "typed", "message": { "role": "user", "content": text } }))
    }

    /// A line the harness writes as the user: an interrupt marker, a `!` command, a task notice.
    pub fn harness(&mut self, id: &str, text: &str) -> &mut Self {
        self.push("user", id, json!({ "message": { "role": "user", "content": text } }))
    }

    /// One line of API message `msg`: `text` (when not empty), then one tool_use per `(tool_use_id, name, input)`.
    /// Every line of a message carries the message's whole usage, as Claude Code writes it.
    pub fn assistant(&mut self, id: &str, msg: &str, text: &str, calls: &[(&str, &str, Value)]) -> &mut Self {
        self.assistant_with(id, msg, text, calls, json!({}))
    }

    pub fn assistant_with(&mut self, id: &str, msg: &str, text: &str, calls: &[(&str, &str, Value)], extra: Value) -> &mut Self {
        let mut content: Vec<Value> = Vec::new();
        if !text.is_empty() {
            content.push(json!({ "type": "text", "text": text }));
        }
        for (tid, name, input) in calls {
            content.push(json!({ "type": "tool_use", "id": tid, "name": name, "input": input }));
        }
        let mut rest = json!({ "message": {
            "id": msg, "role": "assistant", "model": "claude-test", "content": content,
            "usage": { "input_tokens": 10, "output_tokens": 100, "cache_creation_input_tokens": 5, "cache_read_input_tokens": 1000 },
        } });
        rest.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.push("assistant", id, rest)
    }

    pub fn result(&mut self, id: &str, tid: &str, text: &str, is_error: bool) -> &mut Self {
        self.result_with(id, tid, text, is_error, Value::Null)
    }

    /// A tool result with Claude Code's structured copy of it.
    pub fn result_with(&mut self, id: &str, tid: &str, text: &str, is_error: bool, structured: Value) -> &mut Self {
        let mut rest = json!({ "message": { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": tid, "content": text, "is_error": is_error }
        ] } });
        if !structured.is_null() {
            rest["toolUseResult"] = structured;
        }
        self.push("user", id, rest)
    }

    pub fn system(&mut self, id: &str, fields: Value) -> &mut Self {
        self.push("system", id, fields)
    }

    pub fn attachment(&mut self, id: &str, attachment: Value) -> &mut Self {
        self.push("attachment", id, json!({ "attachment": attachment }))
    }

    /// Start a new tree the way a compaction does: a null-parent boundary line, then the recap.
    pub fn compact(&mut self, id: &str, recap: &str) -> &mut Self {
        let logical = self.last.clone();
        self.push("system", &format!("{id}0"), json!({
            "subtype": "compact_boundary", "content": "Conversation compacted", "logicalParentUuid": logical,
            "compactMetadata": { "trigger": "auto", "preTokens": 956000, "postTokens": 30000 },
        }));
        self.lines.last_mut().unwrap()["parentUuid"] = Value::Null;
        self.push("user", id, json!({ "isCompactSummary": true, "message": { "role": "user", "content": recap } }))
    }

    /// A line with no place in the tree, such as `pr-link`.
    pub fn bare(&mut self, mut value: Value) -> &mut Self {
        value["timestamp"] = json!(self.stamp());
        self.lines.push(value);
        self
    }

    /// The first `upto` lines as a fork holds them: the same timestamps and text, and when asked
    /// a `forkedFrom` stamp naming `parent` and message ids of its own.
    pub fn fork(&self, upto: usize, stamp: Option<&str>, rewrite_ids: bool) -> Lines {
        let swap = |v: &Value| match v.as_str() {
            Some(u) if rewrite_ids => json!(format!("f{}", &u[1..])),
            _ => v.clone(),
        };
        let mut lines: Vec<Value> = Vec::new();
        for line in &self.lines[..upto] {
            let mut copy = line.clone();
            if line.get("uuid").is_some() {
                copy["uuid"] = swap(&line["uuid"]);
                copy["parentUuid"] = swap(&line["parentUuid"]);
                if let Some(parent) = stamp {
                    copy["forkedFrom"] = json!({ "sessionId": parent, "messageUuid": line["uuid"] });
                }
            }
            lines.push(copy);
        }
        let last = lines.iter().rev().find_map(|l| l.get("uuid")?.as_str().map(str::to_string));
        Lines { lines, last, clock: self.clock + Duration::hours(1), cwd: self.cwd.clone() }
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.to_string() + "\n").collect()
    }
}

/// A Claude root in the temp directory, an Antigravity root at `agy/` and OpenCode's home at `opencode/` inside it, and
/// their store; removed when dropped.
pub struct Root {
    pub dir: PathBuf,
}

impl Root {
    pub fn new() -> Root {
        let dir = std::env::temp_dir().join(format!("ccm-query-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("projects")).unwrap();
        Root { dir }
    }

    pub fn path(&self, cwd: &str, session: &str) -> PathBuf {
        self.dir.join("projects").join(encode_project_dir(cwd)).join(format!("{session}.jsonl"))
    }

    /// Write `lines` as session `session` (a full uuid) of the project they were started in.
    pub fn write(&self, session: &str, lines: &Lines) -> PathBuf {
        let path = self.path(&lines.cwd, session);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, lines.text()).unwrap();
        path
    }

    pub fn cache(&self) -> PathBuf {
        self.dir.join("cache")
    }

    pub fn agy(&self) -> PathBuf {
        self.dir.join("agy")
    }

    /// OpenCode's home, whose one database holds every session; made on first use.
    pub fn opencode(&self) -> opencode::Store {
        opencode::Store::at(&self.dir.join("opencode"))
    }

    pub fn roots(&self) -> Roots {
        let opencode = opencode::home(&self.dir.join("opencode"));
        Roots { claude: Some(self.dir.clone()), agy: Some(self.agy()), opencode: Some(opencode), ..Roots::default() }
    }

    pub fn open(&self, scope: Scope) -> Sessions {
        Sessions::open(&self.roots(), &self.cache(), scope).unwrap()
    }

    /// Open with `(worker, the session that spawned it)` pairs, as `spawn-parents.json` records them.
    pub fn open_spawned(&self, scope: Scope, pairs: &[(&str, &str)]) -> Sessions {
        self.open_marked(scope, pairs, &Default::default())
    }

    pub fn open_marked(&self, scope: Scope, pairs: &[(&str, &str)], marks: &claude_code_manager_core::store::session_meta::Marks) -> Sessions {
        let parents = pairs.iter().map(|(child, parent)| (child.to_string(), parent.to_string())).collect();
        Sessions::open_with(&self.roots(), &self.cache(), scope, &Default::default(), &parents, marks).unwrap()
    }

    pub fn all(&self) -> Sessions {
        self.open(Scope::default())
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

pub const A: &str = "aaaaaaaa-0000-0000-0000-000000000001";
pub const B: &str = "bbbbbbbb-0000-0000-0000-000000000002";
pub const C: &str = "cccccccc-0000-0000-0000-000000000003";

/// Session A: a fix, a declined commit, a question with two parts, and the harness lines around them.
pub fn session_a() -> Lines {
    let mut l = Lines::new("/work/app");
    l.attachment("01", json!({ "type": "hook_success", "hookName": "SessionStart:startup", "hookEvent": "SessionStart", "command": "hooks/start.sh", "exitCode": 0, "stdout": "ready", "stderr": "", "durationMs": 12 }))
        .user("a1", "fix the failing test")
        .assistant("b1", "msg_1", "Looking at the test first.", &[("t1", "Read", json!({ "file_path": "/work/app/src/lib.rs" }))])
        .result("c1", "t1", "fn add(a: i32, b: i32) -> i32 { a - b }", false)
        .assistant("b2", "msg_1", "", &[("t2", "Bash", json!({ "command": "cd /work/app && cargo test 2>&1 | tail -5" }))])
        .result_with("c2", "t2", "Exit code 101\nrunning 1 test\ntest add ... FAILED\nassertion failed: add(2, 2) == 4", true, json!({ "interrupted": false, "stdout": "", "stderr": "" }))
        .assistant("b3", "msg_2", "The operator is wrong.", &[("t3", "Edit", json!({ "file_path": "/work/app/src/lib.rs", "old_string": "a - b", "new_string": "a + b" }))])
        .result_with("c3", "t3", "The file has been updated.", false, json!({ "userModified": false, "filePath": "/work/app/src/lib.rs" }))
        .assistant("b4", "msg_3", "Fixed: `add` subtracted instead of adding.", &[])
        .system("51", json!({ "subtype": "stop_hook_summary", "hookCount": 1, "hookInfos": [{ "command": "hooks/stop.sh", "durationMs": 40 }], "hookErrors": [], "preventedContinuation": false, "stopReason": "" }))
        .system("52", json!({ "subtype": "turn_duration", "durationMs": 425000, "messageCount": 8 }))
        .user("a2", "thanks, now commit it")
        .assistant("b5", "msg_4", "", &[("t4", "Bash", json!({ "command": "git -C /work/app commit -am 'fix add'" }))])
        .result("c4", "t4", "The user doesn't want to proceed with this tool use. The tool use was rejected. To tell you how to proceed, the user said:\nrun the whole suite first", true)
        .harness("91", "[Request interrupted by user for tool use]")
        .user("a3", "run the whole suite first, then ask me how to commit")
        .assistant("b6", "msg_5", "", &[("t5", "Bash", json!({ "command": "timeout 60 cargo test --workspace" }))])
        .result("c5", "t5", "Exit code 127\n(eval):1: command not found: timeout", true)
        .assistant(
            "b7",
            "msg_6",
            "The suite passes without the wrapper. Two things to settle.",
            &[("t6", "AskUserQuestion", json!({ "questions": [
                { "header": "Commit", "question": "Commit now?", "options": [{ "label": "Yes" }, { "label": "No" }] },
                { "header": "Scope", "question": "Which files?", "options": [{ "label": "All" }, { "label": "Only lib.rs" }] },
            ] }))],
        )
        .result_with("c6", "t6", "Your questions have been answered.", false, json!({ "answers": { "Commit now?": "Yes", "Which files?": "Only lib.rs" } }))
        .assistant("b8", "msg_7", "Committed as abc1234.", &[])
        .system("53", json!({ "subtype": "turn_duration", "durationMs": 120000, "messageCount": 6 }))
        .bare(json!({ "type": "pr-link", "prNumber": 7, "prUrl": "https://example.test/app/pull/7", "prRepository": "work/app" }))
        .bare(json!({ "type": "pr-link", "prNumber": 7, "prUrl": "https://example.test/app/pull/7", "prRepository": "work/app" }));
    l
}

/// Session B: a fork of A after its first reply, with its own ids, that goes on under a skill.
pub fn session_b(a: &Lines) -> Lines {
    let mut l = a.fork(11, Some(A), true);
    l.user("d1", "merge")
        .assistant_with("e1", "msg_8", "", &[("u1", "Read", json!({ "file_path": "/work/app/README.md" }))], json!({ "attributionSkill": "kb" }))
        .result("c7", "u1", "# app", false)
        .assistant_with("e2", "msg_9", "", &[("u2", "Read", json!({ "file_path": "/work/app/README.md" }))], json!({ "attributionSkill": "kb" }))
        .result("c8", "u2", "# app", false)
        .assistant_with("e3", "msg_10", "Merged into main.", &[], json!({ "attributionSkill": "kb" }));
    l
}

/// Session C, in another project: repeated prompts, a hook that blocks, a `!` command, a task
/// notice, a prompt queued mid-reply, a compaction, a refusal, and an interrupt nothing follows.
pub fn session_c() -> Lines {
    let mut l = Lines::new("/work/site");
    l.at("2026-03-05T09:00:00.500Z")
        .user("a1", "merge")
        .assistant("b1", "msg_20", "", &[("t1", "Bash", json!({ "command": "echo \"== status\"; git -C /work/site status --short" }))])
        .result("c1", "t1", "PreToolUse:Bash hook error: [python3 /hooks/guard.py]: blocked: use the worktree", true)
        .assistant("b2", "msg_21", "Merged.", &[])
        .harness("71", "<bash-input>ls dist</bash-input>")
        .harness("72", "<bash-stdout>index.html</bash-stdout><bash-stderr></bash-stderr>")
        .user("a2", "merge")
        .assistant("b3", "msg_22", "", &[("t2", "Agent", json!({ "description": "check links", "prompt": "check every link" }))])
        .result_with("c2", "t2", "Launched.", false, json!({ "isAsync": true, "agentId": "ag1", "status": "async_launched" }))
        .attachment("81", json!({ "type": "queued_command", "prompt": "also update the changelog" }))
        .assistant("b4", "msg_23", "Changelog updated; waiting on the link check.", &[])
        .harness("61", "<task-notification>\n<task-id>ag1</task-id>\n<status>completed</status>\n<summary>Agent \"check links\" completed</summary>\n<result>2 broken links</result>\n</task-notification>")
        .assistant("b5", "msg_24", "Two links are broken; fixed both.", &[])
        .system("51", json!({ "subtype": "turn_duration", "durationMs": 30000, "messageCount": 2 }))
        .compact("d1", "This session is being continued from a previous conversation.")
        .user("a3", "merge")
        .system("41", json!({ "subtype": "model_refusal_fallback", "content": "flagged", "originalModel": "claude-big", "fallbackModel": "claude-small", "apiRefusalCategory": "cyber" }))
        .assistant("b6", "msg_25", "Nothing left to merge.", &[])
        .attachment("31", json!({ "type": "plan_mode_exit", "planFilePath": "/plans/x.md", "planExists": false }))
        .attachment("21", json!({ "type": "edited_text_file", "filename": "/work/site/index.html", "snippet": "" }))
        .assistant("b7", "msg_26", "", &[("t3", "Bash", json!({ "command": "sleep 600" }))])
        .harness("92", "[Request interrupted by user]");
    l
}

/// A, its fork B, and C written under a fresh root.
pub fn corpus() -> Root {
    let root = Root::new();
    let a = session_a();
    root.write(A, &a);
    root.write(B, &session_b(&a));
    root.write(C, &session_c());
    root
}

/// The corpus, and an Antigravity and an OpenCode session in A's project and span of time.
pub fn mixed_corpus() -> Root {
    let root = corpus();
    let id = uuid::Uuid::parse_str("dddddddd-0000-0000-0000-000000000004").unwrap();
    let mut f = claude_code_manager_core::store::agy::testkit::Fixture::new(&root.agy(), id, "/work/app");
    f.start = "2026-03-01T10:03:00Z".parse().unwrap();
    f.user("merge")
        .planner("", &[("run_command", json!({ "CommandLine": "git merge main" }))])
        .failed_result("merge conflict in lib.rs")
        .planner("Conflict in lib.rs.", &[])
        .user("take theirs")
        .planner("", &[("ask_question", json!({ "questions": [{ "question": "Which side?", "options": ["Theirs", "Ours"] }] }))])
        .result("A1: Theirs")
        .planner("Took theirs.", &[("send_message", json!({ "Message": "merged" }))])
        .result("sent");
    f.write();
    let store = root.opencode();
    let sides = json!({ "questions": [{ "question": "Which side?", "header": "Side", "options": [{ "label": "Theirs" }, { "label": "Ours" }] }] });
    let mut talk = store.begin(twins::OPENCODE, "/work/app", twins::TEN + 5 * 60_000 - 4000);
    talk.user("merge")
        .reply("", &[("shell", json!({ "command": "git merge main" }), done("conflict in lib.rs\nExit code: 1", json!({ "exit": 1 })))])
        .reply("Conflict in lib.rs.", &[])
        .idle("succeeded")
        .user("take theirs")
        .reply("", &[("question", sides, done("User has answered your questions: \"Which side?\"=\"Theirs\".", json!({ "answers": [["Theirs"]] })))])
        .compaction("auto", "A merge with a conflict.");
    talk.spawn("ses_0d43eb1c0ffeQqQqQqQqQqQqQq", "check the merge").reply("It builds.", &[]).idle("succeeded");
    talk.reply("Took theirs.", &[]).idle("succeeded");
    root
}

pub const E: &str = "eeeeeeee-0000-0000-0000-000000000005";
pub const RUN: &str = "wf_c9ba42b7-7fd";
pub const SUB: &str = "a70cd75ca0f100098";
pub const NESTED: &str = "a1111111111111111";
pub const MATE: &str = "acompanion-main-cf8c177509465845";
pub const REVIEW: &str = "a65632894a80d0065";
pub const FAILING: &str = "a0000000000000002";
pub const COORD: &str = "0a572bd7-e360-4086-b660-d0cb70f429e5";
pub const WORKER: &str = "bc96853b-0000-4000-8000-000000000001";
pub const PERSONA: &str = "5c873c79-0000-4000-8000-000000000003";
pub const FORK: &str = "a9d23263-a867-47d8-935f-e9c454ea6613";

pub fn put(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// An agent's transcript: its prompt, a reply whose `go test` failed, and a closing message.
pub fn agent_lines(prompt: &str) -> Lines {
    let mut l = Lines::new("/work/fam");
    l.at("2026-03-02T10:00:00Z")
        .user("f1", prompt)
        .assistant("f2", "msg_f1", "Testing.", &[("ft1", "Bash", json!({ "command": "go test ./..." }))])
        .result("f3", "ft1", "FAIL", true)
        .assistant("f4", "msg_f2", "Done.", &[]);
    l
}

/// Session E, whose Workflow call ran `RUN` and whose Agent call spawned `SUB` (which spawned `NESTED`), with the
/// teammate `MATE`; and the Antigravity coordinator `COORD`, whose swarm runs `WORKER` and whose `invoke_subagent`
/// spawned `PERSONA`, and its fork `FORK`, which holds a copy of the swarm.
pub fn family_corpus() -> Root {
    let root = Root::new();
    let mut l = Lines::new("/work/fam");
    l.at("2026-03-02T09:00:00Z")
        .user("a1", "review the PR")
        .assistant("b1", "msg_e1", "", &[("t1", "Workflow", json!({ "script": "x" })), ("t2", "Agent", json!({ "prompt": "y" }))])
        .result("c1", "t1", &format!("Task ID: w1\nRun ID: {RUN}\n"), false)
        .result("c2", "t2", &format!("Spawned.\nagentId: {SUB} (internal ID)"), false)
        .assistant("b2", "msg_e2", "Done.", &[]);
    let path = root.write(E, &l);
    let dir = path.with_extension("");
    let sub = dir.join("subagents");
    put(&sub.join(format!("agent-{SUB}.meta.json")), &json!({"agentType": "general-purpose", "description": "check the diff", "spawnDepth": 1}).to_string());
    put(&sub.join(format!("agent-{SUB}.jsonl")), &agent_lines("Review the diff").text());
    put(&sub.join(format!("agent-{NESTED}.meta.json")), &json!({"agentType": "Explore", "description": "find callers", "parentAgentId": SUB, "spawnDepth": 2}).to_string());
    put(&sub.join(format!("agent-{NESTED}.jsonl")), &agent_lines("Find the callers").text());
    put(
        &sub.join(format!("agent-{MATE}.meta.json")),
        &json!({"agentType": "companion-main", "name": "companion-main", "spawnDepth": 0, "taskKind": "in_process_teammate", "model": "fable", "spawnedAgentType": "general-purpose"}).to_string(),
    );
    put(&sub.join(format!("agent-{MATE}.jsonl")), &agent_lines(r#"<teammate-message teammate_id="team-lead">Track main</teammate-message>"#).text());
    let item = |index: u64, label: &str, id: &str, state: &str| {
        json!({"type": "workflow_agent", "index": index, "phaseIndex": 1, "label": label, "agentId": id, "model": "claude-opus-5-5",
               "state": state, "tokens": 1200, "toolCalls": 25, "durationMs": 239721})
    };
    put(
        &dir.join("workflows").join(format!("{RUN}.json")),
        &json!({
            "runId": RUN, "workflowName": "review-pr", "status": "completed", "durationMs": 900000, "defaultModel": "claude-opus-5-5",
            "agentCount": 2, "totalTokens": 6000, "totalToolCalls": 50, "script": "phase('Review')", "result": {"ok": true},
            "error": null, "summary": "2 findings", "phases": [{"title": "Review"}],
            "workflowProgress": [item(1, "review:logic", REVIEW, "done"), item(2, "review:style", FAILING, "failed")],
        })
        .to_string(),
    );
    let agents = sub.join("workflows").join(RUN);
    put(&agents.join("journal.jsonl"), &[json!({"type": "launched"}), json!({"type": "result", "agentId": REVIEW, "result": "ok"})].map(|j| j.to_string()).join("\n"));
    put(&agents.join(format!("agent-{REVIEW}.jsonl")), &agent_lines("You are reviewing").text());
    put(&agents.join(format!("agent-{REVIEW}.meta.json")), &json!({"agentType": "workflow-subagent", "workflowPhase": "Review"}).to_string());

    let agy = root.agy();
    let id = |s: &str| uuid::Uuid::parse_str(s).unwrap();
    let fixture = |cid: &str| {
        let mut f = claude_code_manager_core::store::agy::testkit::Fixture::new(&agy, id(cid), "/work/kb");
        f.start = "2026-03-02T11:00:00Z".parse().unwrap();
        f
    };
    let spawned = format!(r#"{{"conversationId": "{PERSONA}"}}"#);
    let added = format!(r#"{{"status":"added","name":"stage2-integrator","conversation_id":"{WORKER}"}}"#);
    let coord = fixture(COORD)
        .user("audit the KB")
        .planner("", &[("invoke_subagent", json!({ "Role": "System Cartographer" })), ("swarm", json!({ "Action": "add" }))])
        .result(&spawned)
        .result(&added)
        .write();
    fixture(WORKER).planner("Integrating.", &[("run_command", json!({ "CommandLine": "make check" }))]).failed_result("exit 2").write();
    fixture(PERSONA).planner("Mapped the system.", &[]).write();
    let mut fork = fixture(FORK);
    fork.start = "2026-03-02T12:00:00Z".parse().unwrap();
    fork.user("what did the swarm find").write();
    for cid in [COORD, FORK] {
        let swarm = agy.join("brain").join(cid).join(".system_generated").join("swarm");
        put(&swarm.join("swarm.json"), &json!({"version": 1, "backend": "local", "swarm_id": COORD, "created_at": "2026-03-02T11:00:00Z"}).to_string());
        let members = json!({"title": "KB Audit", "members": {
            "coordinator": {"conversation_id": COORD, "role": "coordinator", "phase": "RUNNING"},
            "stage2-integrator": {"conversation_id": WORKER, "role": "worker", "model": "gemini-4-neon-high", "phase": "KILLED", "killed": true},
        }});
        put(&swarm.join("members.json"), &members.to_string());
        put(&swarm.join("plan.json"), &json!({"goal": {"title": "Audit the KB"}}).to_string());
        let lines = [
            json!({"seq": 2, "agent": "stage2-integrator", "text": "done, @coordinator (cc me@example.com)", "time": "2026-03-02T11:09:00Z"}),
            json!({"seq": 1, "agent": "coordinator", "text": "@stage2-integrator go; @stage2-integrator report", "time": "2026-03-02T11:07:51Z", "kind": "brief"}),
        ];
        put(&swarm.join("board.jsonl"), &lines.map(|l| l.to_string()).join("\n"));
    }
    let manifest = |cid: &str, type_name: &str, role: &str| json!({"conversationId": cid, "subagentDescriptor": {"typeName": type_name, "role": role}, "spawnStepIndex": 1, "state": "SUBAGENT_STATE_ALIVE"}).to_string();
    put(&coord.subagents_dir().join(format!("{WORKER}.json")), &manifest(WORKER, "worker", "Swarm Worker (stage2-integrator)"));
    put(&coord.subagents_dir().join(format!("{PERSONA}.json")), &manifest(PERSONA, "self", "System Cartographer"));
    root
}

pub fn q(s: &Sessions, query: &str) -> String {
    sql::query(s.conn(), query, sql::TIME_LIMIT).unwrap().text(80, None)
}

pub fn one(s: &Sessions, query: &str) -> i64 {
    s.conn().query_row(query, [], |r| r.get::<_, Option<i64>>(0)).unwrap().unwrap_or(0)
}

/// Every stored row, by session id, without what differs from one machine or run to the next.
pub fn dump(conn: &Connection) -> String {
    let mut out = String::new();
    let sessions = "select id, dir, cwd, branch, title, started, ended, turns, prompts, calls, failed, compactions, abandoned,
                    subagents, workflows, in_tok, out_tok, cache_write, cache_read, read_chars, stamp, versions, error
                    from s_sessions order by id";
    let child = |table: &str, order: &str| format!("select s.id, t.* from {table} t join s_sessions s on s.key = t.session order by s.id, {order}");
    let tables = [
        ("s_sessions", sessions.to_string(), None),
        ("s_turns", child("s_turns", "t.n"), Some(1)),
        ("s_calls", child("s_calls", "t.n, t.k"), Some(1)),
        ("s_replies", child("s_replies", "t.n"), Some(1)),
        ("s_questions", child("s_questions", "t.n, t.k, t.q"), Some(1)),
        ("s_events", child("s_events", "t.ts, t.type, t.data"), Some(1)),
        ("s_children", child("s_children", "t.child"), Some(1)),
        ("s_child_keys", child("s_child_keys", "t.key"), Some(1)),
        ("s_workflows", child("s_workflows", "t.wf"), Some(1)),
        ("s_swarms", child("s_swarms", "t.swarm_id, t.inherited"), Some(1)),
        ("s_board", child("s_board", "t.seq"), Some(1)),
    ];
    for (name, query, skip) in tables {
        out.push_str(&format!("== {name}\n"));
        let mut stmt = conn.prepare(&query).unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let cells: Vec<String> =
                (0..columns).filter(|i| Some(*i) != skip).map(|i| format!("{:?}", row.get::<_, rusqlite::types::Value>(i).unwrap())).collect();
            out.push_str(&cells.join("|"));
            out.push('\n');
        }
    }
    out
}

