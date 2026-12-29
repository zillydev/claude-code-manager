//! What the session and its subagents ask: permission requests and forms, as cards. The service says of some that they
//! are gone and of others nothing, so a card also goes with its call, its turn, and whatever read does not list it.

use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::backend::request::{
    Permission, PermissionKind, PermissionOption, Question, QuestionOption, RequestAnswer, RequestBody, RequestCard, RequestSource,
};
use ccm_domain::machines::request::{ANSWER_UNKNOWN, AnswerPayload, FormValue, QUESTION_DISMISSED, payload};
use serde_json::{Map, Value, json};

use super::calls::For;
use super::turn::Owner;
use super::{Out, Translator};
use crate::driver::{DriverError, DriverInput};
use crate::opencode::api::{self, GLOBAL, Request};
use crate::util::str_at;

/// What the user reads of a form that only OpenCode's own window can show.
const ELSEWHERE: &str = "ccm cannot show this question. Answer it in OpenCode, in a terminal, or skip it.";

/// What the model reads for a form nobody here could answer.
const NOT_SHOWN: &str = "This client cannot show this kind of question, so the user has not seen it. Ask in plain text instead.";

#[derive(Debug, Default)]
pub(super) struct Asks {
    open: Vec<Ask>,
    /// The open forms of the folder that name no session, shown while a turn runs here.
    folder: Vec<Value>,
}

#[derive(Debug)]
struct Ask {
    card: RequestCard,
    session: String,
    /// The message and the call that asked.
    call: Option<(String, String)>,
    /// The types of a form's fields, by key; none where no card can take its answer.
    fields: Vec<(String, String)>,
    /// The user sees it; otherwise ccm answered it by itself.
    shown: bool,
    /// An answer is on its way. The card stays the service's until that is answered.
    answering: bool,
    /// The service withdrew it before the answer arrived.
    gone: bool,
}

impl Asks {
    pub fn is_open(&self, id: &str) -> bool {
        self.open.iter().any(|a| a.card.id == id)
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.open.iter().position(|a| a.card.id == id)
    }
}

/// An answer to a card that was answered or withdrawn meanwhile; the host waits for a word on every one it sent.
pub(super) fn too_late(request: String) -> ChatEvent {
    ChatEvent::RequestSettled { request, ok: false, error: Some(ANSWER_UNKNOWN.to_owned()) }
}

fn call_of(source: &Value) -> Option<(String, String)> {
    Some((str_at(source, "messageID")?.to_owned(), str_at(source, "id")?.to_owned()))
}

fn strings(of: &Value) -> Vec<&str> {
    let mut all: Vec<&str> = of.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut seen = std::collections::HashSet::new();
    all.retain(|s| seen.insert(*s));
    all
}

/// The card of a permission request. `input`: the call's, where it is known; `shared`: another client is in the turn.
fn permission(request: &Value, input: Option<&str>, agent: Option<String>, shared: bool) -> RequestCard {
    let id = str_at(request, "id").unwrap_or_default();
    let action = str_at(request, "action").unwrap_or_default();
    let (metadata, resources) = (&request["metadata"], strings(&request["resources"]));
    let mut shown: Map<String, Value> = input.and_then(|i| serde_json::from_str(i).ok()).unwrap_or_default();
    shown.extend(metadata.as_object().into_iter().flatten().filter(|(k, _)| *k != "required").map(|(k, v)| (k.clone(), v.clone())));
    if shown.is_empty() {
        shown.insert("resources".to_owned(), json!(resources));
    }
    let summary = ["command", "path", "url"].iter().find_map(|k| shown.get(*k).and_then(Value::as_str)).map(str::to_owned);
    let mut options = vec![PermissionOption { id: "once".into(), label: "Allow".into(), kind: PermissionKind::AllowOnce, warning: None }];
    let save = strings(&request["save"]);
    if !save.is_empty() {
        // A `*` is all of this action's, though it reads as everything.
        let only = if save.contains(&"*") { String::new() } else { format!(" for {}", save.join(", ")) };
        let label = format!("Always allow {action}{only} in this project, in the terminal too");
        options.push(PermissionOption { id: "always".into(), label, kind: PermissionKind::AllowAlways, warning: None });
    }
    options.push(PermissionOption { id: "reject".into(), label: "Deny".into(), kind: PermissionKind::RejectOnce, warning: None });
    let why = str_at(request, "message").or_else(|| str_at(metadata, "reason")).map(str::to_owned);
    let elsewhere = shared.then(|| "Another OpenCode window has a prompt in this turn.".to_owned());
    let reason: Vec<String> = why.into_iter().chain(elsewhere).collect();
    let body = Permission {
        tool: action.to_owned(),
        summary: summary.unwrap_or_else(|| resources.join(", ")),
        input_json: Value::Object(shown).to_string(),
        reason: (!reason.is_empty()).then(|| reason.join(" ")),
        default_deny: metadata["required"] == true,
        options,
    };
    let detached = agent.is_some();
    RequestCard { detached, ..RequestCard::new(id, RequestSource::OpenCodePermission, RequestBody::Permission(body), agent) }
}

/// The card of a form, and its fields' types; `None` when it has a field no card can take an answer for.
fn questions(form: &Value, agent: Option<String>) -> Option<(RequestCard, Vec<(String, String)>)> {
    let title = str_at(form, "title").unwrap_or_default();
    // An MCP server says what it wants of all the fields at once.
    let asked = str_at(&form["metadata"], "message");
    let mut types = Vec::new();
    let mut questions = Vec::new();
    for field in form["fields"].as_array().into_iter().flatten() {
        let (key, kind) = (str_at(field, "key")?.to_owned(), str_at(field, "type")?);
        let drawn = matches!(kind, "string" | "multiselect" | "boolean" | "integer" | "number");
        if !drawn || !field["when"].is_null() || field["hidden"] == true {
            return None;
        }
        let option = |value: &str, label: &str, about: Option<&str>| QuestionOption {
            value: value.to_owned(),
            label: label.to_owned(),
            description: about.filter(|a| !a.is_empty()).map(str::to_owned),
            preview: None,
        };
        let options: Vec<QuestionOption> = if kind == "boolean" {
            vec![option("true", "Yes", None), option("false", "No", None)]
        } else {
            let listed = field["options"].as_array().into_iter().flatten();
            listed.filter_map(|o| Some(option(str_at(o, "value")?, str_at(o, "label")?, str_at(o, "description")))).collect()
        };
        let name = str_at(field, "title").unwrap_or(title);
        let text = str_at(field, "description").or(asked).unwrap_or(name);
        questions.push(Question {
            header: Some(name).filter(|n| !n.is_empty() && *n != text).map(str::to_owned),
            text: text.to_owned(),
            other: (field["custom"] == true || options.is_empty()).then(|| key.clone()),
            multi_select: kind == "multiselect",
            options,
            secret: false,
            key: key.clone(),
        });
        types.push((key, kind.to_owned()));
    }
    let id = str_at(form, "id")?;
    let detached = agent.is_some();
    let card = RequestCard::new(id, RequestSource::OpenCodeForm, RequestBody::Questions { questions }, agent);
    (!types.is_empty()).then_some((RequestCard { detached, ..card }, types))
}

/// The card of a form that no card can take an answer for and that is not ccm's to send back.
fn elsewhere(form: &Value, agent: Option<String>) -> RequestCard {
    let title = str_at(form, "title").unwrap_or_default();
    let asked = str_at(&form["metadata"], "message").unwrap_or(title);
    let places = form["fields"].as_array().into_iter().flatten().filter_map(|f| str_at(f, "url"));
    let said: Vec<&str> = [asked].into_iter().chain(places).chain([ELSEWHERE]).filter(|s| !s.is_empty()).collect();
    let skip = QuestionOption { value: "skip".into(), label: "Skip this question".into(), description: None, preview: None };
    let question = Question {
        key: "skip".into(),
        header: Some(title).filter(|t| !t.is_empty() && *t != asked).map(str::to_owned),
        text: said.join("\n"),
        options: vec![skip],
        multi_select: false,
        other: None,
        secret: false,
    };
    let detached = agent.is_some();
    let body = RequestBody::Questions { questions: vec![question] };
    RequestCard { detached, ..RequestCard::new(str_at(form, "id").unwrap_or_default(), RequestSource::OpenCodeForm, body, agent) }
}

/// `value` as the field's type has it; one that is no number goes as it is, for the service to say so.
fn typed(value: FormValue, kind: &str) -> Value {
    match (value, kind) {
        (FormValue::List(all), _) => json!(all),
        (FormValue::Text(text), "boolean") => json!(text == "true"),
        (FormValue::Text(text), "integer" | "number") => {
            serde_json::from_str::<serde_json::Number>(text.trim()).map_or(json!(text), Value::Number)
        }
        (FormValue::Text(text), _) => json!(text),
    }
}

impl Translator {
    /// `permission.asked`, or one a read lists.
    pub(super) fn asked(&mut self, out: &mut Out, request: &Value) {
        let (Some(id), Some(session)) = (str_at(request, "id"), str_at(request, "sessionID")) else { return };
        let own = session == self.session;
        if self.asks.is_open(id) || !(own || self.family.has(session)) || (own && self.asks_nothing()) {
            return;
        }
        let call = call_of(&request["source"]);
        let input = call.as_ref().and_then(|(message, call)| self.stream.input(message, call));
        let shared = self.session_owner(session) == Owner::Shared;
        let card = permission(request, input, (!own).then(|| session.to_owned()), shared);
        // What ccm says by itself is only what "always" would have said.
        let sure = request["save"].is_array() && request["metadata"]["required"] != true;
        let answers = self.spec.permissions.auto_approve && sure && self.speaks_for(session);
        let ask = Ask { card, session: session.to_owned(), call, fields: Vec::new(), shown: !answers, answering: answers, gone: false };
        if answers {
            self.call(out, api::reply(session, id, "once", None), For::Answer(id.to_owned()));
            self.asks.open.push(ask);
        } else {
            self.show(out, ask);
        }
    }

    /// Whether ccm may answer by itself what `session` asks: only in a turn nobody else is in. Whose the turn is that a
    /// folder's form is of, nobody says.
    fn speaks_for(&self, session: &str) -> bool {
        session != GLOBAL && self.session_owner(session) == Owner::Ours && !self.closing
    }

    /// The session's own requests end with its turn: one read before the turn's end is void, and one of a turn that is being
    /// stopped not worth asking the user.
    fn asks_nothing(&self) -> bool {
        self.turn.is_none() || self.stop.as_ref().is_some_and(|s| s.met)
    }

    fn show(&mut self, out: &mut Out, ask: Ask) {
        out.events.push(ChatEvent::Request { card: ask.card.clone() });
        self.asks.open.push(ask);
        if self.turn.is_some() {
            out.events.push(ChatEvent::Run { run: RunState::RequiresAction });
        }
    }

    pub(super) fn form_created(&mut self, out: &mut Out, event: &Value) {
        let form = &event["data"]["form"];
        if str_at(form, "sessionID") != Some(GLOBAL) {
            return self.form(out, form);
        }
        if str_at(&event["location"], "directory") == Some(&self.folder) {
            self.asks.folder.push(form.clone());
            self.show_folder_forms(out);
        }
    }

    fn form(&mut self, out: &mut Out, form: &Value) {
        let (Some(id), Some(session)) = (str_at(form, "id"), str_at(form, "sessionID")) else { return };
        let own = session == self.session || session == GLOBAL;
        if self.asks.is_open(id) || !(own || self.family.has(session)) || (own && self.asks_nothing()) {
            return;
        }
        let call = call_of(&form["metadata"]["tool"]);
        let agent = (!own).then(|| session.to_owned());
        let drawn = questions(form, agent.clone());
        let shown = drawn.is_some() || !self.speaks_for(session);
        let (card, fields) = drawn.unwrap_or_else(|| (elsewhere(form, agent), Vec::new()));
        let ask = Ask { card, session: session.to_owned(), call, fields, shown, answering: !shown, gone: false };
        if shown {
            self.show(out, ask);
        } else {
            self.call(out, api::cancel_form(session, id, &self.folder, Some(NOT_SHOWN)), For::Answer(id.to_owned()));
            self.asks.open.push(ask);
        }
    }

    /// An MCP server's form says neither its session nor its call: it is shown wherever a turn runs in its folder.
    pub(super) fn show_folder_forms(&mut self, out: &mut Out) {
        if self.turn.is_some() {
            for form in self.asks.folder.clone() {
                self.form(out, &form);
            }
        }
    }

    pub(super) fn answer(&mut self, out: &mut Out, card: &RequestCard, answer: &RequestAnswer) -> Result<(), DriverError> {
        let open = self.asks.at(&card.id).filter(|at| self.asks.open[*at].shown && !self.asks.open[*at].answering);
        let ask = open.map(|at| &mut self.asks.open[at]).ok_or_else(|| DriverError::Unsupported(format!("no open request {}", card.id)))?;
        let said = payload(&ask.card, answer).map_err(|e| DriverError::Unsupported(e.to_string()))?;
        let (session, id) = (ask.session.as_str(), ask.card.id.as_str());
        let request: Request = match said {
            AnswerPayload::OpenCodeReply { decision, message } => api::reply(session, id, &decision, message.as_deref()),
            AnswerPayload::OpenCodeForm { .. } if ask.fields.is_empty() => {
                api::cancel_form(session, id, &self.folder, Some(QUESTION_DISMISSED))
            }
            AnswerPayload::OpenCodeForm { answer } => {
                let kind = |key: &str| ask.fields.iter().find(|(k, _)| k == key).map_or("string", |(_, kind)| kind.as_str());
                let answer = answer.into_iter().map(|(key, value)| (key.clone(), typed(value, kind(&key)))).collect();
                api::answer_form(session, id, &self.folder, answer)
            }
            AnswerPayload::OpenCodeFormCancel { message } => api::cancel_form(session, id, &self.folder, message.as_deref()),
            other => return Err(DriverError::Unsupported(format!("{other:?} is no answer OpenCode takes"))),
        };
        ask.answering = true;
        self.call(out, request, For::Answer(card.id.clone()));
        Ok(())
    }

    /// The service's word on the answer to request `id`.
    pub(super) fn answered(&mut self, out: &mut Out, id: &str, status: u16, body: &Value) {
        let Some(at) = self.asks.at(id) else { return };
        let settled = |ok: bool, error: Option<String>| ChatEvent::RequestSettled { request: id.to_owned(), ok, error };
        if (200..300).contains(&status) {
            let ask = self.asks.open.remove(at);
            self.asks.folder.retain(|f| str_at(f, "id") != Some(id));
            if ask.shown {
                out.events.push(settled(true, None));
            }
            return self.after_cards(out, ask.shown && !ask.gone);
        }
        let ask = &mut self.asks.open[at];
        ask.answering = false;
        if ask.gone || matches!(status, 404 | 409) {
            // Somebody else was first, or its turn ended.
            let ask = self.asks.open.remove(at);
            self.asks.folder.retain(|f| str_at(f, "id") != Some(id));
            return self.closed(out, &ask, true);
        }
        if ask.shown {
            let why = str_at(body, "message").unwrap_or("OpenCode refused the answer").to_owned();
            out.events.push(settled(false, Some(why)));
        } else {
            // ccm could not answer it, so the user does.
            ask.shown = true;
            out.events.push(ChatEvent::Request { card: ask.card.clone() });
        }
    }

    /// Tells that `ask` is gone, if that was not told. `answered`: an answer to it failed, which must be told of too.
    fn closed(&mut self, out: &mut Out, ask: &Ask, answered: bool) {
        if !ask.shown {
            return;
        }
        let request = ask.card.id.clone();
        if !ask.gone {
            out.events.push(ChatEvent::RequestCancelled { request: request.clone() });
        }
        if answered {
            out.events.push(too_late(request));
        }
        self.after_cards(out, true);
    }

    fn after_cards(&self, out: &mut Out, closed: bool) {
        if closed && self.turn.is_some() && !self.asks.open.iter().any(|a| a.shown && !a.gone) {
            out.events.push(ChatEvent::Run { run: RunState::Running });
        }
    }

    /// The service has these asks no more. One being answered waits for the answer to its answer.
    fn close(&mut self, out: &mut Out, which: impl Fn(&str, Option<&(String, String)>, &str) -> bool) {
        let mut at = 0;
        while let Some(ask) = self.asks.open.get_mut(at) {
            if ask.gone || !which(&ask.session, ask.call.as_ref(), &ask.card.id) {
                at += 1;
            } else if ask.answering {
                (ask.gone, at) = (true, at + 1);
                if ask.shown {
                    out.events.push(ChatEvent::RequestCancelled { request: ask.card.id.clone() });
                    self.after_cards(out, true);
                }
            } else {
                let ask = self.asks.open.remove(at);
                self.closed(out, &ask, false);
            }
        }
    }

    /// `permission.replied`, `form.replied` or `form.cancelled`. While our own answer is on its way, what comes back to
    /// it says whether it was ours.
    pub(super) fn card_gone(&mut self, out: &mut Out, id: &str) {
        self.asks.folder.retain(|f| str_at(f, "id") != Some(id));
        if self.asks.at(id).is_some_and(|at| !self.asks.open[at].answering) {
            self.close(out, |_, _, open| open == id);
        }
    }

    pub(super) fn close_call_cards(&mut self, out: &mut Out, message: &str, call: &str) {
        self.close(out, |_, of, _| of.is_some_and(|(m, c)| m == message && c == call));
    }

    pub(super) fn close_session_cards(&mut self, out: &mut Out, session: &str) {
        self.close(out, |of, _, _| of == session);
    }

    /// The end of a turn takes its cards: never a subagent's, nor one that a read showed of a later turn. Ids sort by time.
    pub(super) fn close_turn_cards(&mut self, out: &mut Out) {
        let (own, end) = (self.session.clone(), self.ended.1.clone());
        let later = |id: &str| id.split_once('_').is_some_and(|(_, id)| id > end.as_str());
        self.close(out, |of, _, id| (of == own && !later(id)) || of == GLOBAL);
    }

    /// The service is gone for good, so no answer to an answer will come either.
    pub(super) fn close_all_cards(&mut self, out: &mut Out) {
        self.held.retain(|input| match input {
            DriverInput::Answer { card, .. } => {
                out.events.push(too_late(card.id.clone()));
                false
            }
            _ => true,
        });
        self.asks.folder.clear();
        while !self.asks.open.is_empty() {
            let ask = self.asks.open.remove(0);
            self.closed(out, &ask, ask.answering);
        }
    }

    /// The open cards are exactly what a read lists.
    pub(super) fn cards_are(&mut self, out: &mut Out, permissions: &[Value], forms: &[Value]) {
        let listed = |id: &str| permissions.iter().chain(forms).any(|r| str_at(r, "id") == Some(id));
        self.close(out, |_, _, id| !listed(id));
        self.asks.folder = forms.iter().filter(|f| str_at(f, "sessionID") == Some(GLOBAL)).cloned().collect();
        for request in permissions {
            self.asked(out, request);
        }
        for form in forms.iter().filter(|f| str_at(f, "sessionID") != Some(GLOBAL)) {
            self.form(out, form);
        }
        self.show_folder_forms(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_offers_always_only_where_the_service_would_save_it_and_says_how_far_it_reaches() {
        let mut request = json!({"id": "per_1", "sessionID": "ses_1", "action": "shell", "resources": ["git status"], "save": ["git status *", "git status *"]});
        let card = permission(&request, Some(r#"{"command": "git status --short"}"#), None, false);
        let RequestBody::Permission(p) = &card.body else { panic!("{card:?}") };
        let options: Vec<(&str, &str)> = p.options.iter().map(|o| (o.id.as_str(), o.label.as_str())).collect();
        assert_eq!(
            options,
            [("once", "Allow"), ("always", "Always allow shell for git status * in this project, in the terminal too"), ("reject", "Deny")]
        );
        assert_eq!(
            (p.tool.as_str(), p.summary.as_str(), p.default_deny, p.reason.as_deref()),
            ("shell", "git status --short", false, None)
        );
        (request["action"], request["save"]) = (json!("tiny_add_note"), json!(["*"]));
        let card = permission(&request, None, None, false);
        let RequestBody::Permission(p) = &card.body else { panic!("{card:?}") };
        assert_eq!(p.options[1].label, "Always allow tiny_add_note in this project, in the terminal too");
        request["save"] = Value::Null;
        request["metadata"] = json!({"required": true, "reason": "dynamic-execution"});
        let card = permission(&request, None, Some("ses_child".into()), true);
        let RequestBody::Permission(p) = &card.body else { panic!("{card:?}") };
        assert_eq!(p.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["once", "reject"]);
        assert_eq!((p.summary.as_str(), p.default_deny), ("git status", true));
        assert_eq!(p.reason.as_deref(), Some("dynamic-execution Another OpenCode window has a prompt in this turn."));
        assert_eq!((card.agent.as_deref(), card.detached), (Some("ses_child"), true));
    }

    /// As an MCP server asked in `extras.jsonl`.
    #[test]
    fn a_form_of_an_mcp_server_is_asked_and_answered_in_its_fields_types() {
        let form = json!({"id": "frm_1", "sessionID": "global", "title": "tiny is requesting input", "metadata": {"message": "Which env?"}, "fields": [
            {"key": "env", "title": "Environment", "type": "string", "options": [{"value": "dev", "label": "dev"}], "custom": false},
            {"key": "count", "title": "Count", "type": "integer", "minimum": 1},
            {"key": "sure", "title": "Sure?", "type": "boolean"}]});
        let (card, fields) = questions(&form, None).unwrap();
        let RequestBody::Questions { questions: asked } = &card.body else { panic!("{card:?}") };
        let drawn: Vec<(&str, &str, usize, bool)> =
            asked.iter().map(|q| (q.header.as_deref().unwrap_or(""), q.text.as_str(), q.options.len(), q.other.is_some())).collect();
        assert_eq!(drawn, [("Environment", "Which env?", 1, false), ("Count", "Which env?", 0, true), ("Sure?", "Which env?", 2, false)]);
        let value = |key: &str, text: &str| typed(FormValue::Text(text.into()), &fields.iter().find(|(k, _)| k == key).unwrap().1);
        assert_eq!((value("env", "dev"), value("count", " 2 "), value("sure", "true")), (json!("dev"), json!(2), json!(true)));
        assert_eq!((value("count", "two"), value("sure", "false")), (json!("two"), json!(false)), "the service says why it takes no word");
        let external = json!({"id": "frm_2", "fields": [{"key": "a", "type": "external", "url": "https://x"}]});
        assert_eq!(questions(&external, None), None);
        let depends = json!({"id": "frm_3", "fields": [{"key": "a", "type": "string", "when": [{"key": "b", "op": "eq", "value": "x"}]}]});
        assert_eq!(questions(&depends, None), None, "a field that may not be answered");
    }
}
