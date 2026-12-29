//! Conversations no recording holds, written row by row under the shapes OpenCode 2.6.7 stores.

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use super::Store;
use crate::store::opencode::Locator;

/// Milliseconds from one row to the next.
const STEP: i64 = 1000;

/// The state of a call that returned `text`.
pub fn done(text: &str, metadata: Value) -> Value {
    json!({ "status": "completed", "content": [{ "type": "text", "text": text }], "metadata": metadata })
}

/// The state of a call that ended in an error of type `kind`.
pub fn failed(kind: &str, message: &str) -> Value {
    json!({ "status": "error", "error": { "type": kind, "message": message } })
}

fn snapshot() -> Value {
    json!({ "start": "4b825dc6", "end": "4b825dc6", "files": [] })
}

/// A session being written, each row a second after the last.
pub struct Talk<'a> {
    store: &'a Store,
    pub session: Locator,
    /// Epoch milliseconds of its next row.
    pub clock: i64,
    seq: i64,
    /// A fork's first prompt follows a notice for the model.
    forked: bool,
}

impl Store {
    /// A new session in `directory`, made at `at` (epoch milliseconds).
    pub fn begin(&self, id: &str, directory: &str, at: i64) -> Talk<'_> {
        self.made(id, directory, at, None)
    }

    /// The session `id`, to go on with.
    pub fn talk(&self, id: &str) -> Talk<'_> {
        let last = "select e.seq, max(s.time_created, coalesce((select max(time_created) from session_message m where m.session_id = s.id), 0))
            from session_v2 s join event_sequence e on e.aggregate_id = s.id where s.id = ?1";
        let (seq, at): (i64, i64) = self.writer.query_row(last, [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        Talk { store: self, session: self.session(id), clock: at + STEP, seq, forked: false }
    }

    fn made(&self, id: &str, directory: &str, at: i64, parent: Option<&str>) -> Talk<'_> {
        let project = "insert or ignore into project (id, worktree, vcs, time_created, time_updated, sandboxes) values (?1, ?1, 'git', ?2, ?2, '[]')";
        self.writer.execute(project, params![directory, at]).unwrap();
        let session = "insert into session_v2 (id, project_id, parent_id, slug, directory, path, version, time_created, time_updated)
            values (?1, ?2, ?3, ?1, ?2, '', '2.6.7', ?4, ?4)";
        self.writer.execute(session, params![id, directory, parent, at]).unwrap();
        self.writer.execute("insert into event_sequence (aggregate_id, seq) values (?1, 0)", [id]).unwrap();
        Talk { store: self, session: self.session(id), clock: at + STEP, seq: 0, forked: false }
    }
}

impl<'a> Talk<'a> {
    fn update(&self, set: &str, value: impl rusqlite::ToSql) {
        let sql = format!("update session_v2 set {set}, time_updated = ?2 where id = ?3");
        assert_eq!(self.store.writer.execute(&sql, params![value, self.clock, self.session.id]).unwrap(), 1, "{set}");
    }

    /// Every stored change moves the session's number.
    fn moved(&mut self) {
        self.seq += 1;
        self.store.writer.execute("update event_sequence set seq = ?1 where aggregate_id = ?2", params![self.seq, self.session.id]).unwrap();
    }

    fn message(&mut self, kind: &str, data: Value) -> String {
        self.moved();
        let tail = &self.session.id[self.session.id.len() - 8..];
        let id = format!("msg_{:012x}{tail}{:06}", self.clock << 12 & 0xffff_ffff_ffff, self.seq);
        self.message_as(&id, kind, data);
        self.clock += STEP;
        id
    }

    fn message_as(&self, id: &str, kind: &str, mut data: Value) {
        let mut time = json!({ "created": self.clock });
        if let Some(Value::Object(more)) = data.get_mut("time").map(Value::take) {
            time.as_object_mut().unwrap().extend(more);
        }
        data["time"] = time;
        let row = "insert into session_message (id, session_id, type, seq, time_created, time_updated, data) values (?1, ?2, ?3, ?4, ?5, ?5, ?6)";
        self.store.writer.execute(row, params![id, self.session.id, kind, self.seq, self.clock, data.to_string()]).unwrap();
    }

    /// Tokens a request used, on the session's own count too.
    fn used(&self, input: i64, output: i64, reasoning: i64, cached: i64) -> Value {
        let sum = "update session_v2 set tokens_input = tokens_input + ?1, tokens_output = tokens_output + ?2,
            tokens_reasoning = tokens_reasoning + ?3, tokens_cache_read = tokens_cache_read + ?4 where id = ?5";
        self.store.writer.execute(sum, params![input, output, reasoning, cached, self.session.id]).unwrap();
        json!({ "input": input, "output": output, "reasoning": reasoning, "cache": { "read": cached, "write": 0 } })
    }

    pub fn user(&mut self, text: &str) -> &mut Self {
        self.update("time_busy = iif(coalesce(time_busy, 0) > coalesce(time_idle, 0), time_busy, ?1)", self.clock);
        if std::mem::take(&mut self.forked) {
            self.moved();
            let notice = json!({ "text": "<fork-notice>\nThis conversation is a fork.\n</fork-notice>", "description": "Forked" });
            self.message_as(&format!("msg_fork_notice_{}", self.session.id), "synthetic", notice);
        }
        self.message("user", json!({ "text": text }));
        self
    }

    /// The user picks a skill, which begins no turn by itself.
    pub fn skill(&mut self, name: &str) -> &mut Self {
        self.message("skill", json!({ "skill": name, "name": name, "text": "Do it.\n" }));
        self
    }

    /// One request to the model: what it said, then the calls it made, each a tool, its input and how it ended.
    pub fn reply(&mut self, text: &str, calls: &[(&str, Value, Value)]) -> &mut Self {
        let at = self.clock;
        let finish = if calls.is_empty() { "stop" } else { "tool-calls" };
        let id = self.message("assistant", json!({
            "time": { "firstToken": at + 10, "streamed": at + 20, "completed": at + 900 },
            "agent": "build", "model": { "id": "m", "providerID": "stub", "variant": "high" }, "content": [], "snapshot": snapshot(),
            "finish": finish, "rawFinish": finish, "cost": 0.0, "tokens": self.used(100, 10, 5, 40),
        }));
        let part = "insert into session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";
        let row = |ordinal: usize, call: Option<&str>, done: i64, data: Value| {
            let kind = data["type"].as_str().unwrap().to_owned();
            self.store.writer.execute(part, params![id, self.session.id, ordinal, kind, call, at + 10, done, data.to_string()]).unwrap();
        };
        let said = usize::from(!text.is_empty());
        if said > 0 {
            row(0, None, at + 20, json!({ "type": "text", "text": text }));
        }
        for (k, (tool, input, state)) in calls.iter().enumerate() {
            let call = format!("call_{}_{k}", self.seq);
            let mut state = state.clone();
            state["input"] = input.clone();
            let time = json!({ "created": at + 10, "ran": at + 100, "completed": at + 600 });
            row(said + k, Some(&call), at + 600, json!({ "type": "tool", "id": call, "name": tool, "executed": false, "state": state, "time": time }));
        }
        self
    }

    /// The turn's end.
    pub fn idle(&mut self, outcome: &str) -> &mut Self {
        self.update("time_idle = ?1", self.clock);
        self.message("idle", json!({ "outcome": outcome }));
        self
    }

    /// The user's Stop, before the model said anything.
    pub fn stop(&mut self) -> &mut Self {
        self.message("assistant", json!({
            "time": { "completed": self.clock + 100 }, "agent": "build", "model": { "id": "m", "providerID": "stub", "variant": "high" },
            "content": [], "snapshot": snapshot(), "finish": "error", "error": { "type": "aborted", "message": "Step interrupted" },
        }));
        self.idle("interrupted")
    }

    /// A compaction OpenCode started by itself (`auto`) or the user's `/compact` (`manual`).
    pub fn compaction(&mut self, reason: &str, summary: &str) -> &mut Self {
        let tokens = self.used(900, 90, 0, 0);
        self.message("compaction", json!({
            "status": "completed", "reason": reason, "model": { "id": "m", "providerID": "stub" }, "summary": summary, "cost": 0.0, "tokens": tokens,
        }));
        self
    }

    pub fn rename(&mut self, title: &str) -> &mut Self {
        self.update("title = ?1", title);
        self.moved();
        self
    }

    pub fn archive(&mut self) -> &mut Self {
        self.update("time_archived = ?1", self.clock);
        self.moved();
        self
    }

    /// A reply whose one call spawns the subagent `id` with `prompt`, and the subagent's own session, not yet answered.
    pub fn spawn(&mut self, id: &str, prompt: &str) -> Talk<'a> {
        let at = self.clock;
        let input = json!({ "agent": "general", "description": prompt, "prompt": prompt });
        let answer = format!("The subagent is working in the background (sessionID: {id}).");
        self.reply("", &[("subagent", input, done(&answer, json!({ "sessionID": id, "status": "running", "truncated": false })))]);
        let mut child = self.store.made(id, &self.directory(), at, Some(&self.session.id));
        child.update("agent = 'general', title = ?1", prompt);
        child.user(&format!("You are a subagent spawned by another session.\n{prompt}"));
        child
    }

    /// The id of its newest message of `kind`, if any.
    pub fn try_newest(&self, kind: &str) -> Option<String> {
        let newest = "select id from session_message where session_id = ?1 and type = ?2 order by seq desc limit 1";
        self.store.writer.query_row(newest, [&self.session.id, kind], |r| r.get(0)).optional().unwrap()
    }

    /// The id of its newest message of `kind`.
    pub fn newest(&self, kind: &str) -> String {
        self.try_newest(kind).unwrap()
    }

    fn directory(&self) -> String {
        self.store.writer.query_row("select directory from session_v2 where id = ?1", [&self.session.id], |r| r.get(0)).unwrap()
    }

    /// A fork of it, `id`, holding a copy of every row before `before`, or of all of them.
    pub fn fork(&self, id: &str, before: Option<&str>) -> Talk<'a> {
        let db = &self.store.writer;
        let cut = before.and_then(|m| db.query_row("select seq from session_message where id = ?1", [m], |r| r.get::<_, i64>(0)).optional().unwrap());
        let mut fork = self.store.made(id, &self.directory(), self.clock, None);
        let boundary = json!({ "type": if before.is_some() { "before" } else { "through" }, "messageID": before });
        let title = "update session_v2 set fork_session_id = ?1, fork_boundary = ?2,
            title = (select p.title || ' (fork #1)' from session_v2 p where p.id = ?1) where id = ?3";
        db.execute(title, params![self.session.id, boundary.to_string(), id]).unwrap();
        // A copy is told by its id, which ends in the `seq` it keeps.
        let event = format!("msg_{:012x}{}", self.clock << 12 & 0xffff_ffff_ffff, &id[id.len() - 14..]);
        let params = params![event, id, self.session.id, cut.unwrap_or(i64::MAX)];
        for copy in [
            "insert into session_message (id, session_id, type, seq, time_created, time_updated, data)
                select ?1 || '_' || seq, ?2, type, seq, time_created, time_updated, data from session_message where session_id = ?3 and seq < ?4",
            "insert into session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                select ?1 || '_' || m.seq, ?2, p.ordinal, p.type, p.call_id, p.time_created, p.time_updated, p.data
                from session_part p join session_message m on m.id = p.message_id where m.session_id = ?3 and m.seq < ?4",
        ] {
            db.execute(copy, params).unwrap();
        }
        fork.seq = self.seq;
        fork.moved();
        fork.forked = true;
        fork
    }
}
