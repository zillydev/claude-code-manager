//! The work itself: one session's turn taken one step further, in the order and with the events of the real one.

use serde_json::{Value, json};

use super::{Card, From, Job, Running, Service, Session, Turn, ours, text};

/// What the model answers, or a tool does, next. One that does not fit where the turn is does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A piece of text, opening its block first.
    Text,
    Reason,
    /// A command, which runs until `Finish`.
    Call,
    /// The newest call asks to be allowed; `save`: "always" is offered.
    Ask {
        save: bool,
    },
    /// The newest call asks a question; `drawn`: one that a card can show.
    Question {
        drawn: bool,
    },
    /// An MCP server asks one, for no session in particular.
    FolderQuestion {
        drawn: bool,
    },
    /// The oldest call that waits for nobody ends.
    Finish {
        exit: i64,
    },
    /// The newest command goes on in the background.
    Background,
    /// The newest call is a subagent, whose session starts.
    Subagent,
    /// The reply ends: the next follows when a call ran or a prompt waits, else the turn ends.
    End,
    Fail,
    Retry,
}

impl Session {
    pub(super) fn lose_live_text(&mut self) {
        let Some(row) = self.rows.last_mut().filter(|r| r["type"] == "assistant" && r["time"]["completed"].is_null()) else { return };
        for part in row["content"].as_array_mut().into_iter().flatten().filter(|p| p["type"] != "tool" && p["open"] == true) {
            part["text"] = json!("");
        }
    }

    fn reply(&mut self) -> Option<&mut Value> {
        let at = self.running.as_ref()?.message?;
        self.rows.get_mut(at)
    }

    fn parts(&mut self) -> Vec<Value> {
        self.reply().and_then(|r| r["content"].as_array().cloned()).unwrap_or_default()
    }

    fn waits(&self) -> Vec<Value> {
        self.inbox.clone()
    }
}

/// The parts of a kind before `at`: a text's or a reasoning's `ordinal`.
fn ordinal(parts: &[Value], at: usize) -> usize {
    parts[..at].iter().filter(|p| p["type"] == parts[at]["type"]).count()
}

impl Service {
    /// Starts what waits to run: a turn the last run left, or one an inbox item rang for. Whether it did.
    pub fn wake(&mut self, session: &str) -> bool {
        if self.power != super::Power::On || !self.sessions.contains_key(session) || self.session(session).running.is_some() {
            return false;
        }
        if let Some(at) = self.resuming.iter().position(|r| r == session) {
            self.resuming.remove(at);
            self.resume(session);
            return true;
        }
        // Two turns at once on one session are nobody's doing here but ccm's, which is what is tested.
        if self.private.as_ref().is_some_and(|(s, _)| s == session) {
            return false;
        }
        if !std::mem::take(&mut self.session(session).bell) || self.session(session).inbox.is_empty() {
            return false;
        }
        let started = self.own(session, "execution.started", json!({}));
        self.truth.push(Turn { session: session.to_owned(), items: Vec::new(), steps: 0, outcome: None, started, ended: String::new() });
        let (turn, now) = (self.truth.len() - 1, self.now);
        let s = self.session(session);
        (s.busy, s.claimed, s.turn) = (now, true, turn);
        s.running = Some(Running { head: s.inbox.first().cloned(), ..Running::default() });
        if std::mem::take(&mut self.doomed) {
            self.finish(session, "failed", Some(json!({"type": "unknown", "message": "Agent not found: \"nope\""})));
        } else {
            self.deliver(session);
        }
        true
    }

    fn resume(&mut self, session: &str) {
        if self.open_turn(session).is_none() {
            // Another program's, killed in the middle of it.
            self.truth.push(Turn {
                session: session.to_owned(),
                items: vec![From::Foreign],
                steps: 0,
                outcome: None,
                started: String::new(),
                ended: String::new(),
            });
            self.session(session).turn = self.truth.len() - 1;
        }
        let id = self.id();
        let started = self.own(session, "execution.started", json!({}));
        let now = self.now;
        let turn = self.session(session).turn;
        if let Some(turn) = self.truth.get_mut(turn) {
            (turn.started, turn.steps) = (started, 0);
        }
        let s = self.session(session);
        s.busy = now;
        if let Some(row) = s.rows.last_mut().filter(|r| r["type"] == "assistant" && r["time"]["completed"].is_null()) {
            row["time"]["completed"] = json!(now);
            row["error"] = json!({"type": "aborted", "message": "Step interrupted"});
            for part in row["content"].as_array_mut().into_iter().flatten().filter(|p| p["state"]["status"] == "running") {
                part["state"] = json!({"status": "error", "input": part["state"]["input"], "error": {"type": "aborted", "message": "Tool execution interrupted"}});
            }
        }
        let metadata = json!({"notice": "restart"});
        s.rows
            .push(json!({"id": format!("msg_{id}"), "type": "synthetic", "text": "go on", "metadata": metadata, "time": {"created": now}}));
        s.running = Some(Running { due: true, head: s.inbox.first().cloned(), ..Running::default() });
    }

    /// Takes everything that waits into the turn, oldest first.
    fn deliver(&mut self, session: &str) {
        for item in std::mem::take(&mut self.session(session).inbox) {
            let (id, now) = (text(&item, "id"), self.now);
            self.own(session, "inbox.delivered", json!({"inboxID": id}));
            let payload = &item["payload"];
            let from = match item["type"].as_str() {
                Some("synthetic") => From::Job(text(&payload["metadata"], "shellID") + &text(&payload["metadata"], "childID")),
                _ if self.unsigned.contains(&id) => From::Ours(String::new()),
                _ => ours(payload).map_or(From::Foreign, From::Ours),
            };
            let turn = self.session(session).turn;
            self.truth[turn].items.push(from);
            let kind = text(&item, "type");
            let mut row = json!({"id": id, "type": kind, "time": {"created": now}});
            if kind == "compaction" {
                self.own(session, "compaction.started", json!({"reason": "manual", "inputID": id}));
                row["reason"] = json!("manual");
                let rows = &self.session(session).rows;
                if rows.iter().rev().take_while(|r| r["type"] != "compaction").any(|r| r["type"] == "assistant") {
                    self.own(session, "compaction.ended", json!({"reason": "manual", "text": "summary"}));
                    (row["status"], row["summary"]) = (json!("completed"), json!("summary"));
                } else {
                    let error = json!({"type": "compaction.unavailable", "message": "Nothing to compact yet"});
                    self.own(session, "compaction.failed", json!({"reason": "manual", "inputID": id, "error": error}));
                    (row["status"], row["error"]) = (json!("failed"), error);
                }
            } else {
                row["text"] = payload["text"].clone();
                if !payload["metadata"].is_null() {
                    row["metadata"] = payload["metadata"].clone();
                }
            }
            let s = self.session(session);
            s.bell = false;
            s.rows.push(row);
            if let Some(running) = &mut s.running {
                running.due |= kind != "compaction";
            }
        }
    }

    fn blocked(&self, session: &str) -> bool {
        self.cards.iter().any(|c| c.session == session)
    }

    /// Takes the turn of `session` one step further; whether anything happened.
    pub fn step(&mut self, session: &str, step: Step) -> bool {
        if self.power != super::Power::On {
            return false;
        }
        if self.wake(session) {
            return true;
        }
        let Some(running) = self.sessions.get(session).and_then(|s| s.running.as_ref()) else { return false };
        if running.interrupted {
            self.finish(session, "interrupted", None);
            return true;
        }
        let writing = running.message.is_some();
        if writing
            && self.streamed(session)
            && !matches!(
                step,
                Step::Ask { .. }
                    | Step::Question { .. }
                    | Step::FolderQuestion { .. }
                    | Step::Finish { .. }
                    | Step::Background
                    | Step::Subagent
                    | Step::End
            )
        {
            return false;
        }
        match step {
            Step::Text => self.say(session, "text"),
            Step::Reason => self.say(session, "reasoning"),
            Step::Call => self.call(session, "shell"),
            Step::Ask { save } => return self.ask(session, save),
            Step::Question { drawn } => return self.question(session, false, drawn),
            Step::FolderQuestion { drawn } => return self.question(session, true, drawn),
            Step::Finish { exit } => return self.finish_call(session, exit),
            Step::Background => return self.background(session),
            Step::Subagent => return self.subagent(session),
            Step::End => return self.end(session),
            Step::Fail => {
                if self.blocked(session) || writing && self.calls_run(session) {
                    return false;
                }
                let error = json!({"type": "provider.invalid-request", "message": "refused", "status": 400});
                self.finish(session, "failed", Some(error));
            }
            Step::Retry => {
                let message = self.message(session);
                let error = json!({"type": "provider.internal", "message": "down"});
                let data = json!({"assistantMessageID": message, "attempt": 2, "at": self.now + 2000, "error": error});
                self.own(session, "retry.scheduled", data);
            }
        }
        true
    }

    /// The reply's calls run, so the model has said all of it.
    fn streamed(&mut self, session: &str) -> bool {
        self.session(session).parts().iter().any(|p| p["type"] == "tool" && p["state"]["status"] != "streaming")
    }

    fn calls_run(&mut self, session: &str) -> bool {
        self.session(session).parts().iter().any(|p| p["state"]["status"] == "running")
    }

    /// The reply being written, begun first when none is. Its id.
    fn message(&mut self, session: &str) -> String {
        if let Some(row) = self.session(session).reply() {
            return text(row, "id");
        }
        let id = format!("msg_{}", self.id());
        let model = self.session(session).model.clone().unwrap_or_else(|| json!({"providerID": "stub", "id": "m"}));
        let now = self.now;
        let s = self.session(session);
        s.rows.push(json!({"id": id, "type": "assistant", "agent": "build", "model": model, "content": [], "time": {"created": now}}));
        let at = s.rows.len() - 1;
        let turn = s.turn;
        if let Some(running) = &mut s.running {
            (running.message, running.due) = (Some(at), false);
        }
        self.truth[turn].steps += 1;
        self.own(session, "step.started", json!({"assistantMessageID": id, "agent": "build", "model": model, "started": now}));
        id
    }

    fn say(&mut self, session: &str, kind: &str) {
        let message = self.message(session);
        let open = self.session(session).parts().iter().position(|p| p["type"] == kind && p["open"] == true);
        let at = open.unwrap_or_else(|| {
            let row = self.session(session).reply().unwrap_or_else(|| panic!("a reply"));
            row["content"].as_array_mut().into_iter().for_each(|c| c.push(json!({"type": kind, "text": "", "open": true})));
            let parts = self.session(session).parts();
            let at = parts.len() - 1;
            self.own(session, &format!("{kind}.started"), json!({"assistantMessageID": message, "ordinal": ordinal(&parts, at)}));
            at
        });
        // Unique, as `resync` joins by overlap and repeated text would fool it.
        self.pieces += 1;
        let piece = format!("w{} ", self.pieces);
        let parts = self.session(session).parts();
        if let Some(row) = self.session(session).reply() {
            row["content"][at]["text"] = json!(text(&parts[at], "text") + &piece);
        }
        let data = json!({"assistantMessageID": message, "ordinal": ordinal(&parts, at), "delta": piece});
        self.own(session, &format!("{kind}.delta"), data);
    }

    fn close_texts(&mut self, session: &str) {
        let Some(message) = self.session(session).reply().map(|r| text(r, "id")) else { return };
        let parts = self.session(session).parts();
        for (at, part) in parts.iter().enumerate().filter(|(_, p)| p["open"] == true) {
            if let Some(row) = self.session(session).reply() {
                row["content"][at]["open"] = json!(false);
            }
            let kind = text(part, "type");
            let data = json!({"assistantMessageID": message, "ordinal": ordinal(&parts, at), "text": part["text"]});
            self.own(session, &format!("{kind}.ended"), data);
        }
    }

    fn call(&mut self, session: &str, name: &str) {
        let message = self.message(session);
        self.close_texts(session);
        // The provider counts from none again in every message.
        let calls = self.session(session).parts().iter().filter(|p| p["type"] == "tool").count();
        let (id, input) = (format!("call_{calls}"), json!({"command": "echo hi"}));
        let part = json!({"type": "tool", "id": id, "name": name, "state": {"status": "running", "input": input, "metadata": {}}});
        if let Some(row) = self.session(session).reply() {
            row["content"].as_array_mut().into_iter().for_each(|c| c.push(part.clone()));
        }
        self.own(session, "tool.input.started", json!({"assistantMessageID": message, "id": id, "name": name}));
        self.own(session, "tool.input.ended", json!({"assistantMessageID": message, "id": id, "text": input.to_string()}));
        self.own(session, "tool.called", json!({"assistantMessageID": message, "id": id, "input": input, "executed": false}));
    }

    /// The reply's id and its calls that run and wait for nobody.
    fn free_calls(&mut self, session: &str) -> (String, Vec<(usize, String)>) {
        let Some(message) = self.session(session).reply().map(|r| text(r, "id")) else { return Default::default() };
        let parts = self.session(session).parts();
        let asked =
            |id: &str| self.cards.iter().any(|c| text(source(&c.body), "id") == id && text(source(&c.body), "messageID") == message);
        let running = parts.iter().enumerate().filter(|(_, p)| p["state"]["status"] == "running").map(|(at, p)| (at, text(p, "id")));
        (message.clone(), running.filter(|(_, id)| !asked(id)).collect())
    }

    fn ask(&mut self, session: &str, save: bool) -> bool {
        let (message, calls) = self.free_calls(session);
        let Some((_, call)) = calls.last() else { return false };
        let id = format!("per_{}", self.id());
        let source = json!({"type": "tool", "messageID": message, "id": call});
        let mut body = json!({"id": id, "sessionID": session, "action": "shell", "resources": ["echo hi"], "source": source});
        if save {
            body["save"] = json!(["echo *"]);
        } else {
            body["metadata"] = json!({"required": true});
        }
        self.publish("permission.asked", body.clone());
        self.cards.push(Card { id, session: session.to_owned(), body, form: false });
        true
    }

    fn question(&mut self, session: &str, folder: bool, drawn: bool) -> bool {
        let (message, calls) = self.free_calls(session);
        let Some((_, call)) = calls.last() else { return false };
        let id = format!("frm_{}", self.id());
        let of = if folder { "global" } else { session };
        let mut field = json!({"key": "q0", "title": "Pick", "description": "Which?", "type": "string", "options": [{"value": "A", "label": "A"}], "custom": true});
        if !drawn {
            field = json!({"key": "url", "type": "external", "url": "https://x"});
        }
        let metadata = if folder {
            json!({"kind": "mcp-elicitation", "server": "tiny", "message": "Which?"})
        } else {
            json!({"kind": "question", "tool": {"messageID": message, "id": call}})
        };
        let body = json!({"id": id, "sessionID": of, "title": "Questions", "metadata": metadata, "fields": [field]});
        self.publish("form.created", json!({"form": body}));
        self.cards.push(Card { id, session: of.to_owned(), body, form: true });
        true
    }

    fn finish_call(&mut self, session: &str, exit: i64) -> bool {
        let (message, calls) = self.free_calls(session);
        let Some((at, call)) = calls.first().cloned() else { return false };
        let metadata = json!({"status": "completed", "exit": exit});
        self.succeed(session, &message, at, &call, metadata);
        true
    }

    fn succeed(&mut self, session: &str, message: &str, at: usize, call: &str, metadata: Value) {
        let content = json!([{"type": "text", "text": "hi\n"}]);
        if let Some(row) = self.session(session).reply() {
            let input = row["content"][at]["state"]["input"].clone();
            row["content"][at]["state"] = json!({"status": "completed", "input": input, "content": content, "metadata": metadata});
        }
        self.own(
            session,
            "tool.success",
            json!({"assistantMessageID": message, "id": call, "content": content, "metadata": metadata, "executed": false}),
        );
    }

    fn background(&mut self, session: &str) -> bool {
        let (message, calls) = self.free_calls(session);
        let Some((at, call)) = calls.last().cloned() else { return false };
        let shell = format!("sh_{}", self.id());
        let progress = json!({"assistantMessageID": message, "id": call, "metadata": {"shellID": shell}});
        self.own(session, "tool.progress", progress);
        self.succeed(session, &message, at, &call, json!({"status": "running", "shellID": shell}));
        let info = json!({"kind": "shell", "id": shell, "sessionID": session, "status": "running", "title": "echo hi", "time": {"started": self.now}, "shellID": shell, "command": "echo hi"});
        self.publish("experimental.job.updated", json!({"info": info}));
        let turn = self.session(session).turn;
        self.job_turns.push((shell.clone(), Some(turn)));
        self.jobs.push(Job { id: shell, session: session.to_owned(), info });
        true
    }

    fn subagent(&mut self, session: &str) -> bool {
        // One generation is enough to tell a child's from its parent's.
        if self.session(session).parent.is_some() {
            return false;
        }
        let (message, calls) = self.free_calls(session);
        let Some((at, call)) = calls.last().cloned() else { return false };
        let child = self.add_child(session);
        let progress = json!({"assistantMessageID": message, "id": call, "metadata": {"sessionID": child, "status": "running"}});
        self.own(session, "tool.progress", progress);
        self.succeed(session, &message, at, &call, json!({"status": "running", "sessionID": child}));
        let turn = self.session(session).turn;
        self.run_child(session, &child, Some(turn));
        true
    }

    /// A subagent's session, of a call or a command.
    pub(super) fn add_child(&mut self, session: &str) -> String {
        let child = format!("ses_{}", self.id());
        self.add_session(&child, Some(session));
        child
    }

    /// Sets the subagent `child` of `session` to work.
    pub(super) fn run_child(&mut self, session: &str, child: &str, starter: Option<usize>) {
        let info = json!({"kind": "subagent", "id": child, "sessionID": session, "childSessionID": child, "status": "running", "title": "count", "agent": "General", "description": "count", "time": {"started": self.now}});
        self.publish("experimental.job.updated", json!({"info": info}));
        self.jobs.push(Job { id: child.to_owned(), session: session.to_owned(), info });
        self.starters.push((child.to_owned(), starter));
        self.job_turns.push((child.to_owned(), starter));
        let id = format!("msg_{}", self.id());
        self.enqueue(child, &id, "user", json!({"text": "count files"}));
    }

    /// Ends a background job and tells its session, which wakes it unless `quiet`.
    pub fn end_job(&mut self, id: &str, state: &str, quiet: bool) {
        let Some(at) = self.jobs.iter().position(|j| j.id == id) else { return };
        let mut job = self.jobs.remove(at);
        job.info["status"] = json!(state);
        let key = if job.info["kind"] == "shell" { "shellID" } else { "childID" };
        if !quiet {
            let item = format!("msg_{}", self.id());
            let metadata = json!({"source": job.info["kind"], key: job.id, "state": state});
            self.enqueue(&job.session, &item, "synthetic", json!({"text": "result", "metadata": metadata}));
        }
        self.publish("experimental.job.updated", json!({"info": job.info}));
    }

    fn end(&mut self, session: &str) -> bool {
        if self.blocked(session) || self.calls_run(session) {
            return false;
        }
        let called = self.streamed(session);
        if self.session(session).running.as_ref().is_some_and(|r| r.message.is_none() && r.due) {
            self.say(session, "text");
        }
        self.close_reply(session, None);
        let more = !self.session(session).waits().is_empty();
        self.deliver(session);
        let due = called || more && self.session(session).running.as_ref().is_some_and(|r| r.due);
        if due {
            if let Some(running) = &mut self.session(session).running {
                running.due = true;
            }
        } else {
            self.finish(session, "succeeded", None);
        }
        true
    }

    fn close_reply(&mut self, session: &str, error: Option<&Value>) {
        self.close_texts(session);
        let now = self.now;
        let Some(row) = self.session(session).reply() else { return };
        let message = text(row, "id");
        row["time"]["completed"] = json!(now);
        if let Some(error) = error {
            row["error"] = error.clone();
        }
        if let Some(running) = &mut self.session(session).running {
            running.message = None;
        }
        match error {
            Some(error) => self.own(session, "step.failed", json!({"assistantMessageID": message, "error": error})),
            None => self.own(session, "step.ended", json!({"assistantMessageID": message, "finish": "stop", "tokens": {"input": 9, "output": 3, "reasoning": 1, "cache": {"read": 0, "write": 0}}})),
        };
    }

    fn finish(&mut self, session: &str, outcome: &'static str, error: Option<Value>) {
        let aborted = json!({"type": "aborted", "message": "Step interrupted"});
        for card in self.cards.extract_if(.., |c| c.session == session).collect::<Vec<_>>() {
            // Nothing says that a permission request is gone.
            if card.form {
                self.publish("form.cancelled", json!({"id": card.id, "sessionID": session}));
            }
        }
        let (message, running) = match self.session(session).reply().map(|r| text(r, "id")) {
            Some(id) => (id, self.session(session).parts()),
            None => Default::default(),
        };
        for (at, part) in running.iter().enumerate().filter(|(_, p)| p["state"]["status"] == "running") {
            let error = json!({"type": "aborted", "message": "Tool execution interrupted"});
            if let Some(row) = self.session(session).reply() {
                row["content"][at]["state"] = json!({"status": "error", "input": part["state"]["input"], "error": error});
            }
            self.own(session, "tool.failed", json!({"assistantMessageID": message, "id": part["id"], "error": error, "executed": false}));
        }
        self.close_reply(session, (outcome != "succeeded").then(|| error.as_ref().unwrap_or(&aborted)));
        let data = match (outcome, &error) {
            ("interrupted", _) => json!({"reason": "user"}),
            ("failed", Some(error)) => json!({"error": error}),
            _ => json!({}),
        };
        let (turn, is_child) = (self.session(session).turn, self.session(session).parent.is_some());
        // One that asked the model nothing may be over within the millisecond it began in.
        self.now += i64::from(self.truth[turn].steps > 0);
        let id = self.own(session, &format!("execution.{outcome}"), data);
        let now = self.now;
        let mut row = json!({"id": format!("msg_{id}"), "type": "idle", "outcome": outcome, "time": {"created": now}});
        if let Some(error) = error {
            row["error"] = error;
        }
        let s = self.session(session);
        s.rows.push(row);
        let head = s.running.take().and_then(|r| r.head);
        (s.idle, s.claimed) = (now, false);
        // A failed turn starts what waits by itself, unless that is what it failed over.
        s.bell |= !s.inbox.is_empty() && outcome != "interrupted" && s.inbox.first() != head.as_ref();
        (self.truth[turn].outcome, self.truth[turn].ended) = (Some(outcome), id);
        if is_child {
            let state = if outcome == "succeeded" { "completed" } else { "cancelled" };
            self.end_job(session, state, false);
        }
    }
}

/// The call a request or a form was asked by.
pub fn source(body: &Value) -> &Value {
    if body["source"].is_null() { &body["metadata"]["tool"] } else { &body["source"] }
}
