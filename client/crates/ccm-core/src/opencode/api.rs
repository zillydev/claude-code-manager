//! The calls ccm makes to the service, as data.

use serde_json::{Map, Value, json};

use crate::http::{Method, encode};
use crate::util::str_at;

/// A call before it has an id to be answered by.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Request {
    pub method: Method,
    pub path: String,
    pub body: Option<Value>,
}

/// A model of one of the service's vendors, and the effort it runs at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ModelRef {
    pub vendor: String,
    pub id: String,
    pub variant: Option<String>,
}

/// The effort of a model none was picked for, which the service has no word for.
pub(super) const DEFAULT_EFFORT: &str = "default";

/// Whose forms name no session: an MCP server's.
pub(super) const GLOBAL: &str = "global";

/// How many messages one look reads at once.
const PAGE: usize = 50;

impl ModelRef {
    /// `{providerID, id, variant}`.
    pub fn read(model: &Value) -> Option<ModelRef> {
        let variant = str_at(model, "variant").filter(|v| *v != DEFAULT_EFFORT).map(str::to_owned);
        Some(ModelRef { vendor: str_at(model, "providerID")?.to_owned(), id: str_at(model, "id")?.to_owned(), variant })
    }

    /// `<vendor>/<model>`, as `name` writes it.
    pub fn parse(name: &str, effort: Option<&str>) -> Option<ModelRef> {
        let (vendor, id) = name.split_once('/')?;
        let variant = effort.filter(|e| *e != DEFAULT_EFFORT).map(str::to_owned);
        Some(ModelRef { vendor: vendor.to_owned(), id: id.to_owned(), variant })
    }

    pub fn name(&self) -> String {
        format!("{}/{}", self.vendor, self.id)
    }

    fn body(&self) -> Value {
        let mut body = json!({"providerID": self.vendor, "id": self.id});
        if let Some(variant) = &self.variant {
            body["variant"] = json!(variant);
        }
        body
    }
}

fn get(path: String) -> Request {
    Request { method: Method::Get, path, body: None }
}

fn send(method: Method, path: String, body: Value) -> Request {
    Request { method, path, body: Some(body) }
}

fn bare(method: Method, path: String) -> Request {
    Request { method, path, body: None }
}

fn of(session: &str, rest: &str) -> String {
    format!("/api/session/{}{rest}", encode(session))
}

fn in_folder(what: &str, folder: &str) -> Request {
    get(format!("/api/{what}?{}", location(folder)))
}

fn location(folder: &str) -> String {
    format!("location[directory]={}", encode(folder))
}

/// One of the folder's lists: `plugin`, `agent`, `model`, `provider`, `model/default`, `command`, `skill`.
pub(super) fn list(what: &str, folder: &str) -> Request {
    in_folder(what, folder)
}

pub(super) fn create(session: &str, folder: &str, model: Option<&ModelRef>, agent: Option<&str>, permissions: &[Value]) -> Request {
    let mut body = json!({"id": session, "location": {"directory": folder}});
    if let Some(model) = model {
        body["model"] = model.body();
    }
    if let Some(agent) = agent {
        body["agent"] = json!(agent);
    }
    if !permissions.is_empty() {
        body["permissions"] = json!(permissions);
    }
    send(Method::Post, "/api/session".to_owned(), body)
}

pub(super) fn session(session: &str) -> Request {
    get(of(session, ""))
}

/// A copy up to the message `before`, or a whole one.
pub(super) fn fork(session: &str, before: Option<&str>) -> Request {
    send(Method::Post, of(session, "/fork"), before.map_or_else(|| json!({}), |before| json!({"before": before})))
}

pub(super) fn archive(session: &str) -> Request {
    send(Method::Patch, of(session, ""), json!({"archived": true}))
}

/// The limits of the account the folder is signed in to.
pub(super) fn limits(folder: &str) -> Request {
    in_folder("experimental/usage/limits", folder)
}

/// The folders the service has open now, as a list with no `data` around it.
pub(super) fn open_folders() -> Request {
    get("/api/debug/location".to_owned())
}

pub(super) fn move_to(session: &str, folder: &str) -> Request {
    send(Method::Post, of(session, "/move"), json!({"directory": folder}))
}

pub(super) fn set_model(session: &str, model: &ModelRef) -> Request {
    send(Method::Post, of(session, "/model"), json!({"model": model.body()}))
}

pub(super) fn set_agent(session: &str, agent: &str) -> Request {
    send(Method::Post, of(session, "/agent"), json!({"agent": agent}))
}

pub(super) fn set_permissions(session: &str, rules: &[Value]) -> Request {
    send(Method::Patch, of(session, ""), json!({"permissions": rules}))
}

/// Replaces the whole environment of the session's commands.
pub(super) fn environment(session: &str, variables: &Map<String, Value>) -> Request {
    send(Method::Put, of(session, "/environment"), json!({"variables": variables}))
}

pub(super) fn inbox(session: &str) -> Request {
    get(of(session, "/inbox"))
}

/// The newest messages, newest first, or those before `cursor`, which carries the order.
pub(super) fn messages(session: &str, cursor: Option<&str>) -> Request {
    let from = cursor.map_or_else(|| "order=desc".to_owned(), |c| format!("cursor={}", encode(c)));
    get(of(session, &format!("/message?{from}&limit={PAGE}")))
}

pub(super) fn permissions(session: &str) -> Request {
    get(of(session, "/permission"))
}

pub(super) fn forms(session: &str) -> Request {
    get(of(session, "/form"))
}

/// Every form of the folder's sessions, and those that name none.
pub(super) fn folder_forms(folder: &str) -> Request {
    in_folder("form", folder)
}

pub(super) fn jobs(session: &str) -> Request {
    get(format!("/api/experimental/job?sessionID={}&descendants=true", encode(session)))
}

/// Quiet: the model is not woken with the news. A subagent's end wakes it all the same.
pub(super) fn cancel_job(job: &str, quiet: bool) -> Request {
    let quiet = if quiet { "?quiet=true" } else { "" };
    bare(Method::Post, format!("/api/experimental/job/{}/cancel{quiet}", encode(job)))
}

pub(super) fn active() -> Request {
    get("/api/session/active".to_owned())
}

pub(super) fn prompt(session: &str, body: Value) -> Request {
    send(Method::Post, of(session, "/prompt"), body)
}

pub(super) fn command(session: &str, body: Value) -> Request {
    send(Method::Post, of(session, "/command"), body)
}

pub(super) fn compact(session: &str, message: &str) -> Request {
    send(Method::Post, of(session, "/compact"), json!({"id": message}))
}

pub(super) fn withdraw(session: &str, message: &str) -> Request {
    bare(Method::Delete, of(session, &format!("/inbox/{}", encode(message))))
}

pub(super) fn interrupt(session: &str) -> Request {
    bare(Method::Post, of(session, "/interrupt"))
}

pub(super) fn reply(session: &str, request: &str, decision: &str, message: Option<&str>) -> Request {
    let mut body = json!({"decision": decision});
    if let Some(message) = message {
        body["message"] = json!(message);
    }
    send(Method::Post, of(session, &format!("/permission/{}/reply", encode(request))), body)
}

pub(super) fn answer_form(session: &str, form: &str, folder: &str, answer: Map<String, Value>) -> Request {
    let query = if session == GLOBAL { format!("?{}", location(folder)) } else { String::new() };
    send(Method::Post, of(session, &format!("/form/{}/reply{query}", encode(form))), json!({"answer": answer}))
}

/// Without a `message` the whole turn ends.
pub(super) fn cancel_form(session: &str, form: &str, folder: &str, message: Option<&str>) -> Request {
    let folder = (session == GLOBAL).then(|| location(folder));
    let message = message.map(|m| format!("message={}", encode(m)));
    let query: Vec<String> = folder.into_iter().chain(message).collect();
    let query = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
    bare(Method::Delete, of(session, &format!("/form/{}{query}", encode(form))))
}

pub(super) fn output(shell: &str, cursor: u64, folder: &str) -> Request {
    get(format!("/api/shell/{}/output?cursor={cursor}&{}", encode(shell), location(folder)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_named_by_its_vendor_and_the_default_effort_is_no_variant() {
        let deep = ModelRef::parse("openrouter/deepseek/v4", Some("high")).unwrap();
        assert_eq!((deep.vendor.as_str(), deep.id.as_str()), ("openrouter", "deepseek/v4"), "a model's own id may hold a slash");
        assert_eq!(deep.name(), "openrouter/deepseek/v4");
        assert_eq!(
            set_model("ses_1", &deep).body,
            Some(json!({"model": {"providerID": "openrouter", "id": "deepseek/v4", "variant": "high"}}))
        );
        let plain = ModelRef::parse("stub/m", Some("default")).unwrap();
        assert_eq!(set_model("ses_1", &plain).body, Some(json!({"model": {"providerID": "stub", "id": "m"}})));
        let named = json!({"providerID": "stub", "id": "m", "variant": "default"});
        assert_eq!(ModelRef::read(&named), Some(plain), "the service names it `default` once one was left");
        assert_eq!(ModelRef::parse("opus", None), None);
    }

    #[test]
    fn a_folders_form_is_answered_by_its_folder_and_every_value_is_encoded() {
        let answer = answer_form(GLOBAL, "frm_1", "/a b", Map::new());
        assert_eq!(answer.path, "/api/session/global/form/frm_1/reply?location[directory]=%2Fa%20b");
        assert_eq!(answer_form("ses_1", "frm_1", "/a b", Map::new()).path, "/api/session/ses_1/form/frm_1/reply");
        let cancel = cancel_form(GLOBAL, "frm_1", "/w", Some("no & no"));
        assert_eq!(cancel.path, "/api/session/global/form/frm_1?location[directory]=%2Fw&message=no%20%26%20no");
        assert_eq!(cancel_form("ses_1", "frm_1", "/w", None).path, "/api/session/ses_1/form/frm_1");
        assert_eq!(messages("ses_1", None).path, "/api/session/ses_1/message?order=desc&limit=50");
        assert_eq!(messages("ses_1", Some("a+b")).path, "/api/session/ses_1/message?cursor=a%2Bb&limit=50");
    }
}
