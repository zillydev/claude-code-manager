//! The driver over a loopback service: what its session's commands run with, and a start that was refused.

use std::sync::mpsc;

use ccm_core::driver::{ChatDriver, DriverFactory, DriverSpec};
use ccm_core::hosts::{Clis, wall_clock};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, HostPhase};
use serde_json::{Value, json};

use super::place::{Place, info};
use super::played::{fixture, lists};
use crate::NEVER;
use crate::http::{Asked, Server};

fn start(spec: DriverSpec) -> (Box<dyn ChatDriver>, mpsc::Receiver<ChatEvent>) {
    let (tx, events) = mpsc::channel();
    let sink = std::sync::Arc::new(move |event| drop(tx.send(event)));
    (Clis { clock: wall_clock() }.start(Provider::OpenCode, spec, sink).unwrap(), events)
}

/// Every event until `last`, that one included.
fn until(events: &mpsc::Receiver<ChatEvent>, last: impl Fn(&ChatEvent) -> bool) -> Vec<ChatEvent> {
    let mut seen = Vec::new();
    loop {
        seen.push(events.recv_timeout(NEVER).unwrap_or_else(|e| panic!("{e}: {seen:#?}")));
        if last(&seen[seen.len() - 1]) {
            return seen;
        }
    }
}

/// Answers a host that opens a new session until it sent the session's environment, which comes back. `make` is given the
/// new session's id.
fn opening(server: &Server, make: impl Fn(&str)) -> (Vec<Asked>, Value) {
    let lists = lists(&fixture("open"));
    let mut streams = Vec::new();
    loop {
        let asked = server.next();
        let line = asked.line().split('?').next().unwrap().to_owned();
        let body: Value = serde_json::from_str(&asked.body).unwrap_or_default();
        match line.as_str() {
            "GET /api/info" => asked.answer(200, &info(std::process::id(), "2.6.7").1),
            "GET /api/event" => {
                let stream = asked.stream();
                stream.event(r#"{"type":"server.connected"}"#);
                streams.push(stream);
            }
            "POST /api/session" => {
                make(body["id"].as_str().unwrap());
                asked.answer(200, &json!({"data": {"id": body["id"], "time": {"created": 1000}}}).to_string());
            }
            line if line.ends_with("/environment") => {
                asked.answer(204, "");
                return (streams, body["variables"].clone());
            }
            line => asked.answer(200, &lists[line.trim_start_matches("GET ")].to_string()),
        }
    }
}

#[test]
fn a_new_sessions_commands_know_who_started_it() {
    let (place, server) = (Place::new(), Server::new());
    place.register(server.url(), std::process::id(), "2.6.7");
    let own = ["CCM_PARENT_SESSION_ID", "ANTHROPIC_API_KEY", "OPENCODE_CONFIG_CONTENT", "AI_AGENT"];
    let mut spec = place.spec();
    spec.env.extend(own.map(|key| (key.to_owned(), "own".to_owned())));
    let (driver, events) = start(spec);
    let (_streams, environment) = opening(&server, |id| drop(place.db.begin(id, "/w", 1000)));
    let seen = until(&events, |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let id = seen.iter().find_map(|e| if let ChatEvent::Info { info } = e { info.session.clone() } else { None }).unwrap();
    assert_eq!(environment["CCM_SESSION_ID"], id.as_str());
    let has = |key: &str| environment.get(key).is_some();
    assert_eq!(own.map(has), [true, true, false, false], "nor what another opencode told this process");
    assert!(environment["HOME"] == place.root.join("home").display().to_string().as_str() && has("PATH"), "it replaces them all");
    assert_eq!(driver.pgid(), None, "the service is the user's");
    driver.close();
    let last = until(&events, |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(last.last(), Some(ChatEvent::Exit { exit }) if exit.closed && !exit.at_start), "{last:#?}");
}

#[test]
fn a_session_made_in_another_database_than_ccm_reads_is_not_gone_on_with() {
    let (place, server) = (Place::new(), Server::new());
    place.register(server.url(), std::process::id(), "2.6.7");
    let (_driver, events) = start(place.spec());
    let _streams = opening(&server, |_| ());
    let seen = until(&events, |e| matches!(e, ChatEvent::Exit { .. }));
    let why = seen.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.message.as_str()) } else { None });
    assert!(why.is_some_and(|why| why.ends_with(&format!("({}); check OPENCODE_DB.", place.db.home.db.display()))), "{why:?}");
}

#[test]
fn a_service_that_must_not_be_started_ends_the_host_with_the_reason() {
    let place = Place::new();
    std::fs::write(place.db.home.config.join("service.json"), r#"{"disabled": true}"#).unwrap();
    let (_driver, events) = start(place.spec());
    let seen = until(&events, |e| matches!(e, ChatEvent::Exit { .. }));
    let Some(ChatEvent::Exit { exit }) = seen.last() else { panic!("{seen:#?}") };
    assert!(exit.at_start && exit.stderr_tail.len() == 1, "{exit:?}");
    assert!(exit.stderr_tail[0].starts_with("OpenCode's background service is switched off"), "{exit:?}");
}
