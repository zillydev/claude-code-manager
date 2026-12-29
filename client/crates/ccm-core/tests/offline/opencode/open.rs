//! Opening a session: what is asked for in which order, what is given to it, and why it may not open.

use ccm_core::driver::{DriverInput, DriverSpec, Permissions, Placement};
use ccm_core::http::Method;
use ccm_core::opencode::GONE;
use ccm_core::opencode::translate::{Setup, Translator};
use ccm_core::service_driver::{Call, Heard, Say};
use ccm_core::wire::{Output, Wire};
use ccm_domain::backend::chat::{Applied, ChatEvent, HostPhase, PromptId, SendMode};
use serde_json::{Value, json};

use super::model::Service;
use super::rig::{RESUMED, Rig, setup, spec};

fn calls(rig: &Rig) -> Vec<&Call> {
    rig.said.iter().filter_map(|s| if let Say::Call(call) = s { Some(call) } else { None }).collect()
}

/// Each call that does something, as `METHOD path-after-the-session body`.
fn acts(rig: &Rig) -> Vec<(Method, String, Value)> {
    let acts = calls(rig).into_iter().filter(|c| c.method != Method::Get);
    let short = |c: &Call| {
        c.path.trim_start_matches("/api/session").trim_start_matches('/').split_once('/').map_or(String::new(), |(_, p)| p.to_owned())
    };
    acts.map(|c| (c.method, short(c), c.body.clone().unwrap_or(Value::Null))).collect()
}

fn asking(resume: bool) -> DriverSpec {
    DriverSpec { resume, permissions: Permissions { auto_approve: false, sandbox: false }, ..spec(false) }
}

fn rule(action: &str, resource: &str, effect: &str) -> Value {
    json!({"action": action, "resource": resource, "effect": effect})
}

/// ccm's rules over the model service's agents, which deny `rm *`.
fn ask_rules() -> Value {
    json!([rule("shell", "*", "ask"), rule("edit", "*", "ask"), rule("external_directory", "*", "ask"), rule("shell", "rm *", "deny")])
}

fn resumed_on(permissions: Value, spec: DriverSpec) -> Rig {
    let mut service = Service::new();
    service.add_session(RESUMED, None);
    service.session(RESUMED).permissions = permissions.as_array().cloned().unwrap();
    let mut rig = Rig::on(service, DriverSpec { session: crate::sid(RESUMED), resume: true, ..spec });
    rig.quiet();
    rig
}

#[test]
fn a_new_session_is_made_once_the_folder_has_loaded_and_takes_what_waited() {
    let mut service = Service::new();
    service.loading = 4;
    let mut rig = Rig::on(
        service,
        DriverSpec { model: Some("stub/wide".into()), effort: Some("max".into()), mode: Some("plan".into()), ..asking(false) },
    );
    rig.send("hello", SendMode::Steer);
    rig.quiet();
    let paths = |rig: &Rig| calls(rig).iter().map(|c| c.path.split('?').next().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(paths(&rig), ["/api/plugin"], "it lists none yet, so its rules and models are not there either");
    let started = rig.service.now;
    rig.flow(3);
    assert_eq!(rig.service.now - started, 150, "three more looks, 50 ms apart");
    let lists = ["agent", "model", "provider", "model/default", "command", "skill"].map(|l| format!("/api/{l}"));
    assert_eq!(paths(&rig)[4..10], lists);
    let id = rig.root();
    assert!(id.starts_with("ses_d4") && id.len() == 30, "{id} is not in OpenCode's own form");
    let create = json!({"id": id, "location": {"directory": "/w"}, "agent": "plan", "permissions": ask_rules(),
        "model": {"providerID": "stub", "id": "wide", "variant": "max"}});
    let environment = json!({"variables": {"PATH": "/bin", "CCM_SESSION_ID": id}});
    let acts = acts(&rig);
    assert_eq!(acts[0], (Method::Post, String::new(), create));
    assert_eq!(acts[1], (Method::Put, "environment".into(), environment));
    assert_eq!((acts.len(), acts[2].1.as_str(), &acts[2].2["text"]), (3, "prompt", &json!("hello 1")));
    let opened: Vec<&ChatEvent> = rig.events.iter().take(4).collect();
    let [
        ChatEvent::Phase { phase: HostPhase::Starting },
        ChatEvent::Info { info },
        ChatEvent::Settings(settings),
        ChatEvent::Phase { phase: HostPhase::Live },
    ] = opened[..]
    else {
        panic!("{opened:?}")
    };
    assert_eq!(info.session.as_ref().map(|s| s.as_str()), Some(id.as_str()), "the client's own id gives way to it");
    assert_eq!((info.version.as_deref(), info.modes.as_slice()), (Some("2.6.7"), &["build".to_owned(), "plan".into()][..]));
    let models: Vec<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(models, ["stub/m", "stub/wide", "stub/plain"], "not the one that is switched off");
    let commands: Vec<&str> = info.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(commands, ["compact", "hello", "quiet", "sub", "grüß"], "a skill of a command's name is the command");
    assert_eq!(
        *settings,
        Applied { model: Some("stub/wide".into()), effort: Some("max".into()), mode: Some("plan".into()), ..Applied::default() }
    );
}

/// Opened before, it would run on another model than the one picked, and under rules that lack the user's own.
#[test]
fn a_folder_that_is_slow_to_load_is_waited_for_and_one_that_never_does_is_not_opened() {
    let sent = |looks: u32| {
        let mut service = Service::new();
        service.loading = looks;
        let mut rig = Rig::on(service, DriverSpec { model: Some("stub/wide".into()), ..asking(false) });
        rig.send("hello", SendMode::Steer);
        let started = rig.service.now;
        while !rig.is_live() && !rig.failed {
            rig.flow(1);
        }
        let took = rig.service.now - started;
        (rig, took)
    };
    let (rig, took) = sent(161);
    assert_eq!((rig.is_live(), took), (true, 8000));
    let (_, _, create) = &acts(&rig)[0];
    assert_eq!((&create["model"]["id"], &create["permissions"]), (&json!("wide"), &ask_rules()));
    let (rig, took) = sent(u32::MAX);
    assert_eq!((rig.failed, rig.is_live(), took), (true, false, 30_000));
    assert_eq!(acts(&rig), []);
    let why = rig.events.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.message.as_str()) } else { None });
    assert_eq!(why, Some("OpenCode is still loading the plugins of /w; try again in a moment."));
}

#[test]
fn a_resumed_session_is_told_only_what_differs() {
    let same =
        Rig::resumed(DriverSpec { model: Some("stub/m".into()), effort: Some("default".into()), mode: Some("build".into()), ..spec(true) });
    assert_eq!(acts(&same).iter().map(|(_, path, _)| path.as_str()).collect::<Vec<_>>(), ["environment"]);
    let moved =
        DriverSpec { moved: true, model: Some("stub/wide".into()), effort: Some("high".into()), mode: Some("plan".into()), ..asking(true) };
    let rig = Rig::resumed(moved);
    let expected = [
        (Method::Post, "move", json!({"directory": "/w"})),
        (Method::Post, "model", json!({"model": {"providerID": "stub", "id": "wide", "variant": "high"}})),
        (Method::Post, "agent", json!({"agent": "plan"})),
        (Method::Patch, "", json!({"permissions": ask_rules()})),
    ];
    assert_eq!(acts(&rig)[..4], expected.map(|(method, path, body)| (method, path.to_owned(), body)));
    assert_eq!(acts(&rig)[4].1, "environment", "the last, so that nothing of it is left to come");
    let first = rig.events.iter().find_map(|e| if let ChatEvent::Settings(applied) = e { Some(applied.mode.clone()) } else { None });
    assert_eq!(first, Some(Some("plan".into())), "its tab opens on the one that was chosen");
}

#[test]
fn only_ccms_own_rules_come_and_go() {
    let patched = |rig: &Rig| {
        acts(rig).into_iter().filter(|(m, ..)| *m == Method::Patch).map(|(_, _, body)| body["permissions"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(patched(&resumed_on(ask_rules(), spec(true))), [json!([])], "auto-approve is on now");
    assert_eq!(patched(&resumed_on(ask_rules(), asking(true))), Vec::<Value>::new());
    let theirs = json!([rule("shell", "*", "ask")]);
    for spec in [spec(true), asking(true)] {
        let mut rig = resumed_on(theirs.clone(), spec);
        rig.close();
        rig.quiet();
        assert_eq!(patched(&rig), Vec::<Value>::new(), "the user's own list is not ccm's to change");
    }
    let mut rig = resumed_on(json!([]), asking(true));
    assert!(rig.try_input(DriverInput::SetMode { mode: "plan".into() }));
    rig.quiet();
    rig.close();
    rig.quiet();
    assert_eq!(patched(&rig), [ask_rules(), json!([])], "the same for both agents, and taken off as the chat closes");
}

/// Why a start that was given `spec` failed, before it made or changed anything; what can be picked instead is told first.
fn refused(spec: DriverSpec) -> String {
    let mut service = Service::new();
    service.add_session(RESUMED, None);
    let resume = spec.resume;
    let mut rig = Rig::on(service, DriverSpec { session: crate::sid(if resume { RESUMED } else { "minted-by-the-client" }), ..spec });
    rig.send("hello", SendMode::Steer);
    rig.quiet();
    assert_eq!((rig.failed, rig.is_live(), acts(&rig)), (true, false, vec![]));
    let [.., ChatEvent::Info { info }, ChatEvent::Failure { failure }] = rig.events.as_slice() else { panic!("{:?}", rig.events) };
    let listed: Vec<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!((listed, info.session.as_ref()), (vec!["stub/m", "stub/wide", "stub/plain"], None));
    failure.message.clone()
}

/// Else the prompt would run on a model that nobody named, its tools included.
#[test]
fn a_start_that_names_what_the_folder_does_not_list_does_nothing_and_says_why() {
    let named = |model: Option<&str>, effort: Option<&str>, mode: Option<&str>| {
        let text = |s: Option<&str>| s.map(str::to_owned);
        let start = |resume| {
            refused(DriverSpec { resume, moved: resume, model: text(model), effort: text(effort), mode: text(mode), ..spec(true) })
        };
        let (new, resumed) = (start(false), start(true));
        assert_eq!(new, resumed);
        new
    };
    assert_eq!(named(Some("stub/typo"), None, None), "model stub/typo is not one this CLI lists: stub/m, stub/wide, stub/plain");
    assert_eq!(named(Some("stub/plain"), Some("low"), None), "effort low is not one stub/plain takes: none");
    // The listed half of what was named is not given either.
    assert_eq!(named(Some("stub/wide"), Some("huge"), None), "effort huge is not one stub/wide takes: default, high, max");
    assert_eq!(named(None, Some("max"), None), "effort max is not one stub/m takes: default, low, high", "it runs on the default model");
    assert_eq!(named(Some("stub/wide"), None, Some("general")), "OpenCode lists no agent general here");
}

#[test]
fn a_model_asked_for_as_the_stream_broke_is_asked_for_again() {
    for seen in [false, true] {
        let mut service = Service::new();
        service.add_session(RESUMED, None);
        let mut rig =
            Rig::on(service, DriverSpec { session: crate::sid(RESUMED), resume: true, model: Some("stub/wide".into()), ..spec(true) });
        let asked = |rig: &Rig| acts(rig).iter().filter(|(_, path, _)| path == "model").count();
        while asked(&rig) == 0 && (rig.connect() || rig.serve() || rig.reply()) {}
        while rig.lose_next(seen).is_some_and(|call| !call.path.ends_with("/model")) {}
        rig.drop_stream();
        rig.quiet();
        assert!(rig.is_live(), "{:?}", rig.said);
        assert_eq!(
            rig.service.sessions[RESUMED].model.as_ref().map(|m| m["id"].clone()),
            Some(json!("wide")),
            "the service had it: {seen}"
        );
    }
}

type Answers<'a> = &'a dyn Fn(&Call) -> (u16, Value);

/// Hears of a stream and is given `answers` in the order it asks.
fn opened_by(setup: Setup, answers: Answers) -> (Translator, Vec<ChatEvent>, bool) {
    let mut wire = Translator::new(setup);
    let mut said: Vec<Say> = Vec::new();
    let (mut events, mut failed) = (Vec::new(), false);
    let mut take = |out: Output<Say>, said: &mut Vec<Say>| {
        said.extend(out.lines);
        events.extend(out.events);
        failed |= out.fail_start;
    };
    take(wire.start(), &mut said);
    take(wire.hear(&Heard::Up { instance: "1".into(), version: "2.6.7".into() }, 1), &mut said);
    let mut at = 0;
    while let Some(said_now) = said.get(at).cloned() {
        at += 1;
        if let Say::Call(call) = said_now {
            let (status, body) = answers(&call);
            take(wire.hear(&Heard::Reply { id: call.id, status, body }, 1), &mut said);
        }
    }
    (wire, events, failed)
}

#[test]
fn a_session_that_cannot_be_opened_says_why_and_ends_the_host() {
    let resume = || DriverSpec { session: crate::sid(RESUMED), resume: true, ..spec(true) };
    let folder = |call: &Call| (200, if call.path.contains("plugin") { json!({"data": [{"id": "a"}]}) } else { json!({"data": []}) });
    let missing = |call: &Call| {
        if call.path.contains("/session/") { (404, json!({"_tag": "SessionNotFoundError", "message": "no"})) } else { folder(call) }
    };
    let archived = |call: &Call| {
        if call.path.contains("/session/") { (200, json!({"data": {"id": RESUMED, "time": {"archived": 5}}})) } else { folder(call) }
    };
    let there = |call: &Call| {
        if call.path.ends_with("/environment") {
            (204, Value::Null)
        } else if call.path.contains("/session/") {
            (200, json!({"data": {"id": RESUMED, "time": {}}}))
        } else {
            folder(call)
        }
    };
    let no_folder = |_: &Call| (404, json!({"_tag": "LocationNotFoundError", "message": "Location not found: /w"}));
    let unlisted = || Setup { listed: |_| false, ..setup(resume()) };
    let other = "OpenCode's service keeps its sessions in another database than the one ccm reads (/d/opencode.db); check OPENCODE_DB.";
    let cases: [(Setup, Answers, &str); 5] = [
        (unlisted(), &missing, GONE),
        (setup(resume()), &missing, other),
        (setup(resume()), &archived, GONE),
        (unlisted(), &there, other),
        (setup(resume()), &no_folder, "Location not found: /w"),
    ];
    for (setup, answers, why) in cases {
        let (wire, events, failed) = opened_by(setup, answers);
        let said = events.iter().find_map(|e| {
            if let ChatEvent::Failure { failure } = e { Some((failure.kind.as_str(), failure.message.as_str())) } else { None }
        });
        assert_eq!((said, failed, wire.live()), (Some(("session_start", why)), true, false));
    }
}

#[test]
fn a_stream_lost_while_opening_makes_no_second_session() {
    for lost_after in 0..12 {
        let mut rig = Rig::new(spec(true));
        while rig.served < lost_after && (rig.connect() || rig.serve() || rig.reply()) {}
        // An answer lost while the stream was open, and then the stream.
        rig.lose(false);
        rig.drop_stream();
        rig.send("hello", SendMode::Steer);
        rig.quiet();
        assert!(rig.is_live(), "lost after {lost_after} answers: {:?}", rig.said);
        assert_eq!(rig.service.sessions.len(), 1, "lost after {lost_after} answers");
        assert_eq!(rig.events.iter().filter(|e| matches!(e, ChatEvent::Info { .. })).count(), 1);
        assert_eq!(rig.waiting(), ["p1"]);
    }
}

#[test]
fn a_list_whose_answer_was_lost_is_waited_for() {
    let mut rig = Rig::new(spec(true));
    while rig.served < 2 && (rig.connect() || rig.serve() || rig.reply()) {}
    assert_eq!(rig.lose_next(false).map(|c| c.path.starts_with("/api/model?")), Some(true));
    rig.quiet();
    assert!(!rig.is_live());
    rig.flow(1);
    let info = rig.events.iter().find_map(|e| if let ChatEvent::Info { info } = e { Some(info.clone()) } else { None }).unwrap();
    assert_eq!(info.models.len(), 3);
}

#[test]
fn a_list_that_changes_as_it_is_read_is_read_again() {
    let mut rig = Rig::new(spec(true));
    while rig.served < 4 && (rig.connect() || rig.serve() || rig.reply()) {}
    rig.service.changed("command.updated", "/w");
    rig.service.changed("skill.updated", "/elsewhere");
    assert!(rig.listen() && rig.listen(), "both are heard before the session is open");
    rig.quiet();
    let read = |what: &str| calls(&rig).iter().filter(|c| c.path.starts_with(&format!("/api/{what}?"))).count();
    assert_eq!((read("command"), read("skill"), read("agent")), (2, 1, 1));
}

#[test]
fn nothing_goes_out_before_the_session_is_open_and_a_stop_takes_it_back() {
    let mut wire = Translator::new(setup(spec(true)));
    wire.start();
    let prompt =
        |n: u32| DriverInput::Prompt { prompt: PromptId(format!("p{n}")), text: "x".into(), images: Vec::new(), place: Placement::Turn };
    assert_eq!(wire.input(prompt(1), 1), Ok(Output::default()));
    let out = wire.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }, 1).unwrap();
    assert_eq!(out.lines, []);
    assert!(out.events.iter().any(|e| matches!(e, ChatEvent::Prompt { stage: ccm_domain::backend::chat::PromptStage::Cancelled, .. })));
    assert!(out.events.iter().any(|e| matches!(e, ChatEvent::Run { run: ccm_domain::backend::chat::RunState::Idle })));
}
