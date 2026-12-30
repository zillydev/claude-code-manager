//! Builds an Agy root the way `agy` 1.5.15–1.5.25 lays one out, for tests: a real SQLite database with
//! protobuf blobs per session, its JSONL export, and `conversation_summaries.db`.

// Fixture builders run only in tests (here and through other crates' `testkit` feature): a bad fixture panics.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value as Json};
use uuid::Uuid;

use super::proto::{encode, encode_timestamp, path_to_uri, uri_to_path, Field, Value};
use super::transcript::system_body;
use super::{
    user_text, SessionFiles, CANCELED, CHECKPOINT, DONE, ERROR, ERROR_MESSAGE, GENERIC, PLANNER_RESPONSE, RUNNING,
    SYSTEM_MESSAGE, USER_INPUT,
};

pub fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("ccm-agy-{tag}-{}-{}", std::process::id(), Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn bytes(number: u32, b: &[u8]) -> Field<'_> {
    Field { number, value: Value::Bytes(b) }
}

fn varint(number: u32, v: u64) -> Field<'static> {
    Field { number, value: Value::Varint(v) }
}

/// A tool call: its id, tool name and arguments.
type Call = (String, String, Json);

pub struct Step {
    pub step_type: i64,
    pub status: i64,
    pub has_subtrajectory: bool,
    /// The exported line; `None` for a step only the database has.
    pub line: Option<Json>,
    /// The call a tool result answers.
    pub call: Option<Call>,
    /// A planner's calls.
    pub calls: Vec<Call>,
    pub error: Option<String>,
    /// The run it belongs to: a prompt starts the next one.
    pub execution: Uuid,
    /// The conversation and step it was first written as; `None` is this one.
    pub origin: Option<(Uuid, u64)>,
    /// A prompt sent into the reply under way.
    pub injected: bool,
    /// The `task_details` of a command, timer or workflow agy runs in the background.
    pub task: Option<Task>,
}

/// What `task_details` holds of a background task.
pub struct Task {
    pub description: String,
    pub title: String,
    pub daemon: bool,
}

pub struct Fixture {
    pub root: PathBuf,
    pub cid: Uuid,
    pub trajectory_id: Uuid,
    pub cwd: String,
    pub git_branch: Option<String>,
    /// `parent_references` rows, oldest first: (parent session, step, reference type).
    pub parents: Vec<(Uuid, u64, u64)>,
    pub steps: Vec<Step>,
    pub start: DateTime<Utc>,
    /// Calls of the newest planner still waiting for their result step.
    pending: std::collections::VecDeque<Call>,
    execution: Uuid,
}

const PREAMBLE: &str = "The following is a <SYSTEM_MESSAGE> not actually sent by the user. It is provided by the system as important information to pay attention to.";

impl Fixture {
    pub fn new(root: &Path, cid: Uuid, cwd: &str) -> Fixture {
        Fixture {
            root: root.to_path_buf(),
            cid,
            trajectory_id: Uuid::new_v4(),
            cwd: cwd.to_string(),
            git_branch: Some("main".to_string()),
            parents: Vec::new(),
            steps: Vec::new(),
            start: "2026-11-24T10:00:00Z".parse().unwrap(),
            pending: Default::default(),
            execution: Uuid::new_v4(),
        }
    }

    pub fn files(&self) -> SessionFiles {
        SessionFiles { root: self.root.clone(), id: self.cid, db: self.root.join("conversations").join(format!("{}.db", self.cid)) }
    }

    /// When step `idx` was created: ten seconds apart, at a fraction of a second the export's
    /// whole seconds leave out, each finishing two seconds in.
    pub fn created_at(&self, idx: u64) -> DateTime<Utc> {
        self.start + Duration::seconds(10 * idx as i64) + Duration::nanoseconds(123_456_789 + idx as i64)
    }

    /// Step `idx`'s creation as its exported line has it: cut to the second.
    pub fn exported_at(&self, idx: u64) -> DateTime<Utc> {
        DateTime::from_timestamp(self.created_at(idx).timestamp(), 0).unwrap()
    }

    /// The index the next step gets.
    pub fn next(&self) -> u64 {
        self.steps.len() as u64
    }

    fn push(&mut self, step_type: i64, kind: &str, source: &str, extra: Json) -> &mut Self {
        if step_type == USER_INPUT {
            self.execution = Uuid::new_v4();
        }
        let idx = self.next();
        let mut line = json!({
            "step_index": idx,
            "source": source,
            "type": kind,
            "status": "DONE",
            "created_at": self.exported_at(idx).format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        });
        line.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.steps.push(Step {
            step_type,
            status: DONE,
            has_subtrajectory: false,
            line: Some(line),
            call: None,
            calls: Vec::new(),
            error: None,
            execution: self.execution,
            origin: None,
            injected: false,
            task: None,
        });
        self
    }

    /// A `tool` call (`run_command`, `schedule`, `run_workflow`) agy still runs in the background: a generic row, running,
    /// with its `task_details`, and no exported line yet.
    pub fn background(&mut self, call_id: &str, tool: &str, task: Task) -> &mut Self {
        self.push(GENERIC, "GENERIC", "MODEL", json!({}));
        let args = json!({ "CommandLine": task.description });
        self.step(|s| {
            s.status = RUNNING;
            s.line = None;
            s.call = Some((call_id.to_string(), tool.to_string(), args));
            s.task = Some(task);
        })
    }

    /// A prompt, in the envelope `agy` stores around one.
    pub fn user(&mut self, text: &str) -> &mut Self {
        let content = format!(
            "<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-11-24T15:30:00+05:30.\n</ADDITIONAL_METADATA>"
        );
        self.user_raw(&content)
    }

    pub fn user_raw(&mut self, content: &str) -> &mut Self {
        self.push(USER_INPUT, "USER_INPUT", "USER_EXPLICIT", json!({ "content": content }))
    }

    /// A model response: `content` (when not empty) and one call per `(tool, args)`.
    pub fn planner(&mut self, content: &str, calls: &[(&str, Json)]) -> &mut Self {
        let idx = self.next();
        let mut extra = json!({
            "model": "gemini-4-neon-high",
            "input_tokens": 1000 + idx,
            "cache_read_tokens": 200,
            "output_tokens": 50,
        });
        if !content.is_empty() {
            extra["content"] = json!(content);
        }
        if !calls.is_empty() {
            extra["tool_calls"] = calls.iter().map(|(name, args)| json!({ "name": name, "args": args })).collect();
        }
        self.push(PLANNER_RESPONSE, "PLANNER_RESPONSE", "MODEL", extra);
        let ids: Vec<Call> = calls
            .iter()
            .enumerate()
            .map(|(k, (name, args))| (format!("call_{idx}_{k}"), name.to_string(), args.clone()))
            .collect();
        self.pending = ids.iter().cloned().collect();
        self.steps.last_mut().unwrap().calls = ids;
        self
    }

    /// The result of the newest planner's next unanswered call, under the header `agy` writes.
    pub fn result(&mut self, text: &str) -> &mut Self {
        let idx = self.next();
        let at = self.created_at(idx).format("%Y-%m-%dT%H:%M:%S+00:00");
        let content = format!("Created At: {at}\nCompleted At: {at}\n{text}");
        self.push(GENERIC, "GENERIC", "MODEL", json!({ "content": content }));
        self.steps.last_mut().unwrap().call = self.pending.pop_front();
        self
    }

    pub fn failed_result(&mut self, error: &str) -> &mut Self {
        self.result(&format!("Encountered error in step execution: {error}"));
        self.status("ERROR").line(|l| l["error"] = json!(error));
        self.step(|s| s.error = Some(error.to_string()))
    }

    /// The next command's result as `agy` 1.5.16 leaves it when the user declines it at the permission prompt.
    pub fn declined_result(&mut self, command: &str) -> &mut Self {
        self.failed_result(&format!("permission check failed for unsandboxed \"{command}\": user denied permission to run command:\n{command}\nDo not attempt to circumvent this denial by rephrasing the command, using alternative tools/scripts (e.g. python, sh, curl), or accessing the same target resource. Proceed without performing this action."))
    }

    /// What a hook injected, as the system step `agy` writes for it.
    pub fn hook_injection(&mut self, event: &str, text: &str) -> &mut Self {
        self.system(&format!("The following system message was injected by a {event} hook:\n{text}")).line(|l| l["source"] = json!("SYSTEM_SDK"))
    }

    /// A message a background task or subagent sends: a system step that starts a run of its own.
    pub fn notice(&mut self, sender: &str, body: &str) -> &mut Self {
        self.execution = Uuid::new_v4();
        let at = self.exported_at(self.next()).format("%Y-%m-%dT%H:%M:%SZ");
        self.system(&format!("[Message] timestamp={at} sender={sender} priority=MESSAGE_PRIORITY_HIGH content={body}"))
    }

    /// The next call's result as Esc leaves it: canceled in the database, absent from the export.
    pub fn canceled_result(&mut self) -> &mut Self {
        self.result("");
        self.step(|s| {
            s.status = CANCELED;
            s.line = None;
        })
    }

    /// A system message, inside the wrapper `agy` writes around its body.
    pub fn system(&mut self, body: &str) -> &mut Self {
        let content = format!("{PREAMBLE}\n\n<SYSTEM_MESSAGE>\n{body}\n</SYSTEM_MESSAGE>");
        self.push(SYSTEM_MESSAGE, "SYSTEM_MESSAGE", "SYSTEM", json!({ "content": content }))
    }

    /// An API error as `agy` 1.5.31 leaves it: done, its text in the payload alone and as the exported line's `error`.
    pub fn api_error(&mut self, text: &str) -> &mut Self {
        self.push(ERROR_MESSAGE, "ERROR_MESSAGE", "SYSTEM", json!({ "error": text }))
    }

    pub fn checkpoint(&mut self, summary: &str) -> &mut Self {
        let extra = json!({ "content": summary, "input_tokens": 5000, "cache_read_tokens": 0, "output_tokens": 400 });
        self.push(CHECKPOINT, "CHECKPOINT", "SYSTEM", extra)
    }

    /// Settle the newest step as `status` (`ERROR` or `CANCELED`), in its line and its row alike.
    pub fn status(&mut self, status: &str) -> &mut Self {
        let row = match status {
            "ERROR" => ERROR,
            "CANCELED" => CANCELED,
            other => panic!("no row status for {other}"),
        };
        self.line(|l| l["status"] = json!(status));
        self.step(|s| s.status = row)
    }

    /// Leave the newest planner step as agy 1.5.25 writes it mid-reply: generating (row status 8), with no usage yet.
    pub fn generating(&mut self) -> &mut Self {
        self.line(|l| {
            l["status"] = json!("GENERATING");
            let fields = l.as_object_mut().unwrap();
            for usage in ["input_tokens", "cache_read_tokens", "output_tokens"] {
                fields.remove(usage);
            }
        });
        self.step(|s| s.status = 8)
    }

    /// Change the newest step's exported line.
    pub fn line(&mut self, f: impl FnOnce(&mut Json)) -> &mut Self {
        f(self.steps.last_mut().unwrap().line.as_mut().expect("the newest step has a line"));
        self
    }

    /// Change the newest step's database row.
    pub fn step(&mut self, f: impl FnOnce(&mut Step)) -> &mut Self {
        f(self.steps.last_mut().unwrap());
        self
    }

    fn metadata(&self, idx: u64, step: &Step) -> Vec<u8> {
        let created = encode_timestamp(self.created_at(idx));
        let completed = encode_timestamp(self.created_at(idx) + Duration::seconds(2));
        let (from, from_idx) = step.origin.unwrap_or((self.cid, idx));
        let (trajectory, cascade, execution) = (self.trajectory_id.to_string(), from.to_string(), step.execution.to_string());
        let provenance = encode(&[bytes(1, trajectory.as_bytes()), varint(2, from_idx), bytes(4, cascade.as_bytes())]);
        let call = step.call.as_ref().map(encode_call);
        let by_hook = step.line.as_ref().is_some_and(|l| l["source"] == "SYSTEM_SDK");
        let source = match step.step_type {
            _ if by_hook => 6,
            USER_INPUT => 4,
            SYSTEM_MESSAGE | CHECKPOINT | ERROR_MESSAGE => 5,
            _ => 2,
        };
        let tokens = |key: &str| step.line.as_ref().and_then(|l| l.get(key)).and_then(Json::as_u64);
        let usage = tokens("input_tokens").map(|input| {
            let (output, cache_read) = (tokens("output_tokens").unwrap_or(0), tokens("cache_read_tokens").unwrap_or(0));
            encode(&[varint(2, input), varint(3, output), varint(5, cache_read)])
        });
        let mut fields = vec![bytes(1, &created), varint(3, source)];
        if let Some(call) = &call {
            fields.push(bytes(4, call));
        }
        if matches!(step.status, DONE | ERROR | CANCELED) {
            fields.push(bytes(8, &completed));
        }
        if let Some(usage) = &usage {
            fields.push(bytes(9, usage));
        }
        fields.push(bytes(12, execution.as_bytes()));
        fields.push(bytes(20, &provenance));
        if step.injected {
            fields.push(varint(33, 1));
        }
        encode(&fields)
    }

    /// The whole step, as `agy` stores it beside its exported line: each kind's text where the export copies it from.
    fn payload(&self, step: &Step, metadata: &[u8]) -> Vec<u8> {
        let text = |key: &str| step.line.as_ref().and_then(|l| l.get(key)).and_then(Json::as_str).unwrap_or_default().to_string();
        let content = text("content");
        // agy keeps a copy of each image a line names in the row: `{1: media type, 2: bytes}`.
        let media = step.line.as_ref().and_then(|l| l.get("media")).and_then(Json::as_array).cloned().unwrap_or_default();
        let images: Vec<Vec<u8>> = media
            .iter()
            .filter_map(Json::as_str)
            .filter_map(|m| std::fs::read(uri_to_path(m).unwrap_or_else(|| m.to_string())).ok())
            .map(|b| encode(&[bytes(1, b"image/png"), bytes(2, &b)]))
            .collect();
        let body = match step.step_type {
            PLANNER_RESPONSE => {
                let calls: Vec<Vec<u8>> = step.calls.iter().map(encode_call).collect();
                let thinking = text("thinking");
                let mut fields = vec![bytes(1, content.as_bytes()), bytes(3, thinking.as_bytes())];
                fields.extend(calls.iter().map(|c| bytes(7, c)));
                Some((20, encode(&fields)))
            }
            USER_INPUT => Some((19, with_images(vec![bytes(2, user_text(&content).as_bytes())], &images, 9))),
            // A failed step's output stays empty: the export's text comes from its `error_details`.
            GENERIC if step.error.is_some() => Some((140, Vec::new())),
            GENERIC => Some((140, encode(&[bytes(2, &with_images(vec![bytes(1, content.as_bytes())], &images, 4))]))),
            SYSTEM_MESSAGE => Some((114, encode(&[bytes(1, system_body(&content).as_bytes())]))),
            CHECKPOINT => Some((30, encode(&[bytes(5, content.as_bytes())]))),
            ERROR_MESSAGE => Some((24, encode(&[bytes(3, &encode(&[bytes(2, text("error").as_bytes())]))]))),
            _ => None,
        };
        let mut fields = vec![varint(1, step.step_type as u64), varint(4, step.status as u64), bytes(5, metadata)];
        if let Some((number, body)) = &body {
            fields.push(bytes(*number, body));
        }
        encode(&fields)
    }

    /// `task_details` as agy 1.5.31 writes it: 1 `<trajectory>/task-<idx>`, 2 its log, 4 the description, 6 daemon, 7 the
    /// title, 8 when it moved to the background (a second after the step began).
    fn task_details(&self, idx: u64, task: &Task) -> Vec<u8> {
        let (id, log) = (format!("{}/task-{idx}", self.trajectory_id), format!("file:///tmp/task-{idx}.log"));
        let moved = encode_timestamp(self.created_at(idx) + Duration::seconds(1));
        let mut fields = vec![bytes(1, id.as_bytes()), bytes(2, log.as_bytes()), bytes(4, task.description.as_bytes())];
        if task.daemon {
            fields.push(varint(6, 1));
        }
        fields.extend([bytes(7, task.title.as_bytes()), bytes(8, &moved)]);
        encode(&fields)
    }

    /// The manifest agy writes under this session's brain for subagent `child`, spawned at step `spawned`.
    pub fn subagent(&self, child: Uuid, type_name: &str, role: &str, spawned: u64) {
        let dir = self.files().subagents_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = json!({
            "conversationId": child.to_string(),
            "subagentDescriptor": { "typeName": type_name, "role": role },
            "state": "SUBAGENT_STATE_ALIVE",
            "spawnStepIndex": spawned,
        });
        std::fs::write(dir.join(format!("{child}.json")), manifest.to_string()).unwrap();
    }

    fn metadata_blob(&self) -> Vec<u8> {
        let uri = path_to_uri(&self.cwd);
        let mut workspace = vec![bytes(1, uri.as_bytes()), bytes(2, uri.as_bytes())];
        if let Some(branch) = &self.git_branch {
            workspace.push(bytes(4, branch.as_bytes()));
        }
        let workspace = encode(&workspace);
        let created = encode_timestamp(self.start);
        let (meta_id, cascade) = (Uuid::new_v4().to_string(), self.cid.to_string());
        encode(&[
            bytes(1, &workspace),
            bytes(2, &created),
            bytes(3, meta_id.as_bytes()),
            bytes(6, cascade.as_bytes()),
            bytes(7, uri.as_bytes()),
            bytes(15, &[0xc6, 0xd0, 0x68, 0xcd]),
            bytes(18, b"default-cli-project"),
        ])
    }

    /// Write the session: its database, its export (when any step has a line) and its lock file.
    pub fn write(&mut self) -> SessionFiles {
        let files = self.files();
        std::fs::create_dir_all(files.db.parent().unwrap()).unwrap();
        std::fs::create_dir_all(files.presence_lock().parent().unwrap()).unwrap();
        std::fs::write(files.presence_lock(), "").unwrap();
        let _ = std::fs::remove_file(&files.db);

        let conn = Connection::open(&files.db).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO trajectory_meta VALUES (?1, ?2, 4, 17)",
            params![self.trajectory_id.to_string(), self.cid.to_string()],
        )
        .unwrap();
        conn.execute("INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)", params![self.metadata_blob()]).unwrap();
        for (idx, (parent, step, kind)) in self.parents.iter().enumerate() {
            let (trajectory, cascade) = (Uuid::new_v4().to_string(), parent.to_string());
            let data = encode(&[
                bytes(1, trajectory.as_bytes()),
                varint(2, *step),
                varint(3, 4),
                varint(4, PLANNER_RESPONSE as u64),
                varint(5, *kind),
                bytes(6, cascade.as_bytes()),
            ]);
            conn.execute("INSERT INTO parent_references VALUES (?1, ?2)", params![idx as i64, data]).unwrap();
        }
        for (idx, step) in self.steps.iter().enumerate() {
            let metadata = self.metadata(idx as u64, step);
            let error = step.error.as_ref().map(|e| encode(&[bytes(2, e.as_bytes()), bytes(3, e.as_bytes())]));
            let task = step.task.as_ref().map(|t| self.task_details(idx as u64, t));
            conn.execute(
                "INSERT INTO steps (idx, step_type, status, has_subtrajectory, metadata, error_details, step_payload, task_details) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    idx as i64,
                    step.step_type,
                    step.status,
                    step.has_subtrajectory,
                    metadata,
                    error,
                    self.payload(step, &metadata),
                    task
                ],
            )
            .unwrap();
        }
        drop(conn);

        let lines: Vec<String> = self.steps.iter().filter_map(|s| s.line.as_ref()).map(Json::to_string).collect();
        let transcript = files.transcript();
        if lines.is_empty() {
            let _ = std::fs::remove_file(&transcript);
        } else {
            std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
            std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();
        }
        files
    }
}

/// `fields`, then each image as field `number`.
fn with_images<'a>(mut fields: Vec<Field<'a>>, images: &'a [Vec<u8>], number: u32) -> Vec<u8> {
    fields.extend(images.iter().map(|i| bytes(number, i)));
    encode(&fields)
}

fn encode_call((id, name, args): &Call) -> Vec<u8> {
    let args = args.to_string();
    encode(&[bytes(1, id.as_bytes()), bytes(2, name.as_bytes()), bytes(3, args.as_bytes())])
}

/// The tables of a `conversations/<uuid>.db`, as `agy` creates them.
const SCHEMA: &str = r#"
CREATE TABLE `trajectory_meta` (`trajectory_id` text,`cascade_id` text,`trajectory_type` integer,`source` integer,PRIMARY KEY (`trajectory_id`));
CREATE TABLE `steps` (`idx` integer,`step_type` integer NOT NULL DEFAULT 0,`status` integer NOT NULL DEFAULT 0,`has_subtrajectory` numeric NOT NULL DEFAULT false,`metadata` blob,`error_details` blob,`permissions` blob,`task_details` blob,`render_info` blob,`step_payload` blob,`step_format` integer NOT NULL DEFAULT 0,PRIMARY KEY (`idx`));
CREATE INDEX `idx_steps_status` ON `steps`(`status`);
CREATE INDEX `idx_steps_step_type` ON `steps`(`step_type`);
CREATE TABLE `gen_metadata` (`idx` integer,`data` blob,`size` integer NOT NULL DEFAULT 0,PRIMARY KEY (`idx`));
CREATE TABLE `executor_metadata` (`idx` integer,`data` blob,PRIMARY KEY (`idx`));
CREATE TABLE `parent_references` (`idx` integer,`data` blob,PRIMARY KEY (`idx`));
CREATE TABLE `trajectory_metadata_blob` (`id` text DEFAULT "main",`data` blob,PRIMARY KEY (`id`));
CREATE TABLE `battle_mode_infos` (`idx` integer,`data` blob,PRIMARY KEY (`idx`));
"#;

/// One row of `conversation_summaries`.
pub struct SummaryFixture<'a> {
    pub id: Uuid,
    pub title: &'a str,
    pub workspace: &'a str,
    pub status: &'a str,
    pub app_data_dir: &'a str,
    pub parent: Option<Uuid>,
    pub nesting_depth: i64,
    pub killed: bool,
    pub not_fully_idle: bool,
}

impl Default for SummaryFixture<'_> {
    fn default() -> Self {
        SummaryFixture {
            id: Uuid::nil(),
            title: "",
            workspace: "/work/app",
            status: "CASCADE_RUN_STATUS_IDLE",
            app_data_dir: "antigravity-cli",
            parent: None,
            nesting_depth: 0,
            killed: false,
            not_fully_idle: false,
        }
    }
}

/// Write `<root>/conversation_summaries.db` holding exactly `rows`.
pub fn write_summaries(root: &Path, rows: &[SummaryFixture<'_>]) {
    let _ = std::fs::remove_file(root.join("conversation_summaries.db"));
    add_summaries(root, rows);
}

/// Add `rows` to `<root>/conversation_summaries.db`, creating it when missing.
pub fn add_summaries(root: &Path, rows: &[SummaryFixture<'_>]) {
    std::fs::create_dir_all(root).unwrap();
    let conn = Connection::open(root.join("conversation_summaries.db")).unwrap();
    conn.execute_batch(
        r#"CREATE TABLE IF NOT EXISTS `conversation_summaries` (`conversation_id` text,`title` text NOT NULL DEFAULT "",`preview` text NOT NULL DEFAULT "",`step_count` integer NOT NULL DEFAULT 0,`last_modified_time` datetime NOT NULL,`workspace_uris` text NOT NULL,`status` text NOT NULL DEFAULT "",`source` text NOT NULL DEFAULT "",`project_id` text NOT NULL DEFAULT "",`agent_name` text NOT NULL DEFAULT "",`parent_conversation_id` text NOT NULL DEFAULT "",`nesting_depth` integer NOT NULL DEFAULT 0,`battle_id` text NOT NULL DEFAULT "",`winning_conversation_id` text NOT NULL DEFAULT "",`not_fully_idle` numeric NOT NULL DEFAULT false,`killed` numeric NOT NULL DEFAULT false,`last_user_input_time` datetime NOT NULL,`last_user_input_step_index` integer NOT NULL DEFAULT -1,`app_data_dir` text NOT NULL DEFAULT "",`raw_summary` blob,`group_id` text NOT NULL DEFAULT "",PRIMARY KEY (`conversation_id`));"#,
    )
    .unwrap();
    for r in rows {
        conn.execute(
            "INSERT INTO conversation_summaries \
             (conversation_id, title, last_modified_time, workspace_uris, status, parent_conversation_id, nesting_depth, killed, last_user_input_time, app_data_dir, not_fully_idle) \
             VALUES (?1, ?2, '2026-11-24 10:30:35.121913+00:00', ?3, ?4, ?5, ?6, ?7, '0001-01-01 00:00:00+00:00', ?8, ?9)",
            params![
                r.id.to_string(),
                r.title,
                json!([path_to_uri(r.workspace)]).to_string(),
                r.status,
                r.parent.map(|p| p.to_string()).unwrap_or_default(),
                r.nesting_depth,
                r.killed,
                r.app_data_dir,
                r.not_fully_idle,
            ],
        )
        .unwrap();
    }
}
