//! What the service answers to each call ccm makes. A call it does not know fails the test.

use ccm_core::http::Method;
use serde_json::{Value, json};

use super::{FOLDER, Service, text};

const NONE: (u16, Value) = (204, Value::Null);

/// The models the service lists, and the efforts of each.
pub const MODELS: [(&str, &[&str]); 3] = [("m", &["low", "high"]), ("wide", &["high", "max"]), ("plain", &[])];
pub const AGENTS: [&str; 2] = ["build", "plan"];

fn data(value: Value) -> (u16, Value) {
    (200, json!({"location": {"directory": FOLDER}, "data": value}))
}

fn missing(tag: &str) -> (u16, Value) {
    (404, json!({"_tag": tag, "message": format!("{tag}: not found")}))
}

fn model(id: &str, efforts: &[&str]) -> Value {
    let variants: Vec<Value> = efforts.iter().map(|e| json!({"id": e})).collect();
    json!({"id": id, "providerID": "stub", "name": id.to_uppercase(), "variants": variants, "enabled": true})
}

impl Service {
    pub(super) fn see_to(&mut self, method: Method, path: &str, body: &Value) -> (u16, Value) {
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let parts: Vec<&str> = route.trim_start_matches("/api/").split('/').collect();
        match (method, parts.as_slice()) {
            (Method::Get, ["plugin"]) => {
                self.loading = self.loading.saturating_sub(1);
                data(if self.loading > 0 { json!([]) } else { json!([{"id": "opencode.agent"}]) })
            }
            (Method::Get, ["agent"]) => {
                let mut rules = vec![json!({"action": "*", "resource": "*", "effect": "allow"})];
                if self.loading == 0 {
                    rules.push(json!({"action": "shell", "resource": "rm *", "effect": "deny"}));
                }
                let agent = |id: &str, mode: &str| json!({"id": id, "name": id, "mode": mode, "hidden": false, "permissions": rules});
                let mut own = agent("title", "primary");
                own["hidden"] = json!(true);
                data(json!([agent("build", "primary"), agent("plan", "primary"), agent("general", "subagent"), own]))
            }
            (Method::Get, ["model"]) if self.loading > 0 => data(json!([])),
            (Method::Get, ["model"]) => {
                let mut off = model("off", &[]);
                off["enabled"] = json!(false);
                data(MODELS.iter().map(|(id, efforts)| model(id, efforts)).chain([off]).collect())
            }
            (Method::Get, ["model", "default"]) => data(model(MODELS[0].0, MODELS[0].1)),
            (Method::Get, ["provider"]) => data(json!([{"id": "stub", "name": "Stub"}])),
            (Method::Get, ["command"]) => data(json!([{"name": "hello", "description": "Says hello"}, {"name": "quiet"}, {"name": "sub"}])),
            (Method::Get, ["skill"]) => {
                data(json!([{"id": "greet", "name": "grüß", "description": "Greets"}, {"id": "hello", "name": "hello"}]))
            }
            (Method::Get, ["form"]) => data(self.cards.iter().filter(|c| c.form).map(|c| c.body.clone()).collect()),
            (Method::Get, ["experimental", "job"]) => data(self.jobs.iter().map(|j| j.info.clone()).collect()),
            (Method::Get, ["session", "active"]) => {
                let running = self.sessions.iter().filter(|(_, s)| s.running.is_some());
                data(running.map(|(id, _)| (id.clone(), json!({"type": "running"}))).collect::<serde_json::Map<_, _>>().into())
            }
            (Method::Get, ["shell", _, "output"]) => data(json!({"output": "", "cursor": 0, "size": 0, "truncated": false})),
            (Method::Post, ["experimental", "job", id, "cancel"]) => {
                let child = self.jobs.iter().any(|j| j.id == *id && j.info["kind"] == "subagent");
                if child {
                    self.interrupt(id);
                    if self.is_idle(id) {
                        self.end_job(id, "cancelled", false);
                    }
                } else {
                    self.end_job(id, "cancelled", query.contains("quiet=true"));
                }
                NONE
            }
            (Method::Post, ["session"]) => {
                let id = text(body, "id");
                if !self.sessions.contains_key(&id) {
                    self.add_session(&id, None);
                    let s = self.session(&id);
                    s.model = body.get("model").cloned();
                    s.agent = body["agent"].as_str().map(str::to_owned);
                    s.permissions = body["permissions"].as_array().cloned().unwrap_or_default();
                }
                (200, json!({"data": self.shown(&id)}))
            }
            (_, ["session", id, rest @ ..]) if *id == "global" => self.card(method, "global", rest, query, body),
            (_, ["session", id, rest @ ..]) => {
                if !self.sessions.contains_key(*id) {
                    return missing("SessionNotFoundError");
                }
                self.of_session(method, id, rest, query, body)
            }
            _ => panic!("the service has no {method:?} {path}"),
        }
    }

    fn shown(&self, id: &str) -> Value {
        let Some(s) = self.sessions.get(id) else { return Value::Null };
        let mut time = json!({"created": 1, "updated": self.now});
        if s.busy > 0 {
            time["busy"] = json!(s.busy);
        }
        if s.idle > 0 {
            time["idle"] = json!(s.idle);
        }
        let mut shown = json!({"id": id, "time": time, "permissions": s.permissions, "location": {"directory": FOLDER}});
        if let Some(model) = &s.model {
            shown["model"] = model.clone();
        }
        if let Some(agent) = &s.agent {
            shown["agent"] = json!(agent);
        }
        if !s.title.is_empty() {
            shown["title"] = json!(s.title);
        }
        shown
    }

    fn of_session(&mut self, method: Method, id: &str, rest: &[&str], query: &str, body: &Value) -> (u16, Value) {
        match (method, rest) {
            (Method::Get, []) => (200, json!({"data": self.shown(id)})),
            (Method::Patch, []) => {
                let rules = body["permissions"].as_array().cloned().unwrap_or_else(|| panic!("ccm changes only permissions: {body}"));
                self.session(id).permissions.clone_from(&rules);
                self.own(id, "permissions", json!({"permissions": rules}));
                NONE
            }
            (Method::Put, ["environment"]) => {
                let run = self.run;
                self.session(id).environment = Some(run);
                NONE
            }
            (Method::Get, ["inbox"]) => (200, json!({"data": self.session(id).inbox})),
            (Method::Get, ["message"]) => self.page(id, query),
            (Method::Get, ["permission"]) => (200, json!({"data": self.open_cards(id, false)})),
            (Method::Get, ["form"]) => (200, json!({"data": self.open_cards(id, true)})),
            (_, ["permission" | "form", ..]) => self.card(method, id, rest, query, body),
            (Method::Post, ["prompt"]) => {
                let item = text(body, "id");
                let s = self.session(id);
                let known = s.inbox.iter().chain(&s.rows).any(|i| i["id"] == item);
                if !known {
                    let mut payload = json!({"text": body["text"]});
                    if !body["metadata"].is_null() {
                        payload["metadata"] = body["metadata"].clone();
                    }
                    self.enqueue(id, &item, "user", payload);
                }
                (200, json!({"data": {"id": item, "sessionID": id, "type": "user"}}))
            }
            (Method::Post, ["compact"]) => {
                let item = text(body, "id");
                let s = self.session(id);
                if s.rows.iter().any(|r| r["id"] == item) {
                    return (409, json!({"_tag": "ConflictError", "message": "conflicts with an existing record"}));
                }
                let waiting = s.inbox.iter().find(|i| i["type"] == "compaction").map(|i| text(i, "id"));
                let bound = waiting.unwrap_or_else(|| {
                    self.unsigned.extend(self.by_ccm.then(|| item.clone()));
                    self.enqueue(id, &item, "compaction", json!({}));
                    item
                });
                self.session(id).bell = true;
                (200, json!({"data": {"id": bound, "sessionID": id, "type": "compaction"}}))
            }
            (Method::Post, ["command"]) => {
                match text(body, "name").as_str() {
                    "quiet" => {}
                    "sub" => {
                        let child = self.add_child(id);
                        self.run_child(id, &child, None);
                    }
                    _ => {
                        let item = format!("msg_{}", self.id());
                        self.unsigned.extend(self.by_ccm.then(|| item.clone()));
                        self.enqueue(id, &item, "user", json!({"text": format!("expanded {}", text(body, "text"))}));
                    }
                }
                NONE
            }
            (Method::Delete, ["inbox", item]) => {
                self.withdraw(id, item);
                NONE
            }
            (Method::Post, ["interrupt"]) => (200, json!({"interrupted": self.interrupt(id)})),
            (Method::Post, ["move"]) => {
                self.own(id, "moved", json!({"location": body}));
                NONE
            }
            (Method::Post, ["model"]) => {
                let previous = self.session(id).model.replace(body["model"].clone());
                if previous.as_ref() != Some(&body["model"]) {
                    self.own(id, "model.selected", json!({"model": body["model"]}));
                }
                NONE
            }
            (Method::Post, ["agent"]) => {
                let agent = text(body, "agent");
                if self.session(id).agent.replace(agent.clone()).as_ref() != Some(&agent) {
                    self.own(id, "agent.selected", json!({"agent": agent}));
                }
                NONE
            }
            _ => panic!("no {method:?} {rest:?} of a session"),
        }
    }

    pub fn open_cards(&self, session: &str, form: bool) -> Vec<Value> {
        self.cards.iter().filter(|c| c.session == session && c.form == form).map(|c| c.body.clone()).collect()
    }

    fn page(&mut self, id: &str, query: &str) -> (u16, Value) {
        const LIMIT: usize = 5;
        assert!(query.contains("limit="), "{query}");
        let cursor = query.split('&').find_map(|q| q.strip_prefix("cursor="));
        let rows = &self.session(id).rows;
        let end = cursor.map_or(rows.len(), |c| c.parse().unwrap_or_else(|e| panic!("{c}: {e}")));
        let start = end.saturating_sub(LIMIT);
        let page: Vec<Value> = rows[start..end].iter().rev().cloned().collect();
        let next = if page.is_empty() { Value::Null } else { json!(start.to_string()) };
        (200, json!({"data": page, "cursor": {"previous": null, "next": next}}))
    }

    fn card(&mut self, method: Method, session: &str, rest: &[&str], query: &str, body: &Value) -> (u16, Value) {
        if session == "global" {
            assert!(query.contains("location[directory]="), "a folder's form is found by its folder: {query}");
        }
        let (kind, id) = match rest {
            [kind, id, "reply"] | [kind @ "form", id] => (*kind, *id),
            _ => panic!("no {method:?} {rest:?} of a card"),
        };
        if !self.cards.iter().any(|c| c.id == id && c.session == session && c.form == (kind == "form")) {
            return missing(if kind == "form" { "FormNotFoundError" } else { "PermissionNotFoundError" });
        }
        let (decision, message) = match (method, kind) {
            (Method::Delete, _) => ("reject", query.contains("message=")),
            (_, "form") if self.cards.iter().any(|c| c.id == id && c.body["fields"][0]["type"] == "external") => {
                return (400, json!({"_tag": "FormInvalidAnswerError", "message": "External form field must be acknowledged: url"}));
            }
            (_, "form") if body["answer"]["q0"] == "bad" => {
                return (400, json!({"_tag": "FormInvalidAnswerError", "message": "Not one of the options"}));
            }
            (_, "form") => ("once", true),
            _ => (body["decision"].as_str().unwrap_or_default(), body["message"].is_string()),
        };
        assert!(["once", "always", "reject"].contains(&decision), "{body}");
        self.settle_card(id, decision, message);
        NONE
    }
}
