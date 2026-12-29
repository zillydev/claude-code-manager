//! What each input of the host's becomes, and what single answers and events come to.

use std::time::Duration;

use ccm_core::driver::{DriverError, DriverInput, Placement};
use ccm_core::http::Method;
use ccm_core::service_driver::{Call, Heard, Say};
use ccm_core::timing;
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::{Applied, ChatEvent, ImageAttachment, PromptId, PromptStage, RunState, STOP_TASK, SendMode};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody};
use serde_json::{Value, json};

use super::model::Step;
use super::played::{Played, fixture, play_all};
use super::rig::{Rig, spec};

fn last_call(rig: &Rig, of: &str) -> Call {
    let calls = rig.said.iter().rev().filter_map(|s| if let Say::Call(call) = s { Some(call) } else { None });
    calls.into_iter().find(|c| c.path.contains(of)).cloned().unwrap_or_else(|| panic!("no call of {of}"))
}

fn give(rig: &mut Rig, text: &str, images: Vec<ImageAttachment>) {
    let prompt = PromptId("p".into());
    assert!(rig.try_input(DriverInput::Prompt { prompt, text: text.into(), images, place: Placement::Turn }));
    rig.quiet();
}

fn since(rig: &Rig, at: usize) -> Vec<&ChatEvent> {
    rig.events[at..].iter().filter(|e| !matches!(e, ChatEvent::Activity { .. })).collect()
}

#[test]
fn a_prompt_goes_signed_with_its_pictures_and_a_slash_word_as_what_it_names() {
    let png = || ImageAttachment { media_type: "image/png".into(), base64: "AAAA".into() };
    let sent = |text: &str, images: Vec<ImageAttachment>| {
        let mut rig = Rig::opened(spec(true));
        give(&mut rig, text, images);
        let call = rig
            .said
            .iter()
            .rev()
            .find_map(|s| if let Say::Call(c) = s { (c.method == Method::Post).then(|| c.clone()) } else { None })
            .unwrap();
        (call.path.rsplit('/').next().unwrap().to_owned(), call.body.unwrap())
    };
    let signed = json!({"ccm": {"prompt": "p"}});
    let (path, body) = sent("look", vec![png()]);
    assert_eq!((path.as_str(), &body["metadata"], &body["files"]), ("prompt", &signed, &json!([{"uri": "data:image/png;base64,AAAA"}])));
    let id = body["id"].as_str().unwrap();
    assert!(id.starts_with("msg_2b") && id.len() == 30, "{id} is not in OpenCode's own form");
    let (path, body) = sent("/hello  there\nyou", Vec::new());
    assert_eq!((path.as_str(), body), ("command", json!({"name": "hello", "text": "there\nyou"})));
    let (path, body) = sent("/hello look", vec![png()]);
    assert_eq!((path.as_str(), &body["files"]), ("command", &json!([{"uri": "data:image/png;base64,AAAA"}])));
    let (path, body) = sent("/grüß Ann", Vec::new());
    let skill = json!([{"id": "greet", "mention": {"start": 0, "end": 5, "text": "/grüß"}}]);
    assert_eq!((path.as_str(), &body["text"], &body["skills"]), ("prompt", &json!("/grüß Ann"), &skill), "counted in letters, not bytes");
    let (path, body) = sent("/compact", Vec::new());
    assert_eq!((path.as_str(), body.as_object().unwrap().len()), ("compact", 1), "an id and nothing else: {body}");
    let (path, body) = sent("/nothing here", Vec::new());
    assert_eq!((path.as_str(), &body["text"], body.get("skills")), ("prompt", &json!("/nothing here"), None), "any other is text");
}

#[test]
fn a_command_that_starts_no_turn_ends_as_a_local_one_after_a_second() {
    let mut rig = Rig::opened(spec(true));
    rig.send("/quiet", SendMode::Steer);
    rig.quiet();
    let (at, sent) = (rig.events.len(), rig.service.now);
    rig.flow(1);
    assert_eq!(rig.service.now - sent, 1000);
    let prompt = PromptId("p1".into());
    let expected = [
        ChatEvent::TurnEnded { ok: true, interrupted: false, local: true, text: None },
        ChatEvent::Prompt { prompt, stage: PromptStage::Completed },
        ChatEvent::Run { run: RunState::Idle },
    ];
    assert_eq!(since(&rig, at), expected.iter().collect::<Vec<_>>());
}

#[test]
fn a_model_and_its_effort_picked_one_after_the_other_go_out_together() {
    let mut rig = Rig::opened(spec(true));
    let set = |rig: &mut Rig, input| assert!(rig.try_input(input));
    set(&mut rig, DriverInput::SetEffort { effort: Some("high".into()) });
    set(&mut rig, DriverInput::SetModel { model: Some("stub/wide".into()) });
    let wide = json!({"model": {"providerID": "stub", "id": "wide", "variant": "high"}});
    assert_eq!(last_call(&rig, "/model").body, Some(wide), "it has that level too, though nothing answered yet");
    set(&mut rig, DriverInput::SetModel { model: Some("stub/m".into()) });
    set(&mut rig, DriverInput::SetEffort { effort: Some("low".into()) });
    rig.quiet();
    let settings =
        |rig: &Rig| rig.events.iter().rev().find_map(|e| if let ChatEvent::Settings(s) = e { Some(s.clone()) } else { None }).unwrap();
    let applied = |model: &str, effort: Option<&str>| Applied {
        model: Some(model.into()),
        effort: effort.map(str::to_owned),
        mode: Some("build".into()),
        ..Applied::default()
    };
    assert_eq!(settings(&rig), applied("stub/m", Some("low")));
    // Another client's switch counts from then on.
    rig.foreign_call("/model", json!({"model": {"providerID": "stub", "id": "wide", "variant": "max"}}));
    rig.quiet();
    assert_eq!(settings(&rig), applied("stub/wide", Some("max")));
    set(&mut rig, DriverInput::SetEffort { effort: None });
    assert_eq!(last_call(&rig, "/model").body, Some(json!({"model": {"providerID": "stub", "id": "wide"}})), "none is the default");
    rig.quiet();
    assert_eq!(settings(&rig), applied("stub/wide", Some("default")), "a model with levels runs at one");
    set(&mut rig, DriverInput::SetModel { model: Some("stub/plain".into()) });
    rig.quiet();
    assert_eq!(settings(&rig), applied("stub/plain", None), "a model without levels");
    let refused = rig.wire.input(DriverInput::SetEffort { effort: Some("high".into()) }, 0);
    assert_eq!(refused, Err(DriverError::Refused("effort high is not one stub/plain takes: none".into())));
    // The first of two picks is heard of while the second is on its way.
    set(&mut rig, DriverInput::SetModel { model: Some("stub/wide".into()) });
    set(&mut rig, DriverInput::SetModel { model: Some("stub/m".into()) });
    assert!(rig.serve() && rig.reply() && rig.listen());
    set(&mut rig, DriverInput::SetEffort { effort: Some("low".into()) });
    let picked = json!({"model": {"providerID": "stub", "id": "m", "variant": "low"}});
    assert_eq!(last_call(&rig, "/model").body, Some(picked));
}

#[test]
fn a_paused_turn_says_whether_the_service_crashed_or_was_stopped_and_only_a_prompt_starts_it() {
    let causes = |rig: &Rig, at: usize| {
        let of = |e: &ChatEvent| if let ChatEvent::Activity { activity } = e { activity.retry_cause.clone() } else { None };
        rig.events[at..].iter().filter_map(of).collect::<Vec<_>>()
    };
    let mut rig = Rig::opened(spec(true));
    rig.send("go", SendMode::Steer);
    rig.quiet();
    let root = rig.root();
    rig.service.step(&root, Step::Text);
    rig.quiet();
    let at = rig.events.len();
    rig.stop_service();
    rig.quiet();
    assert_eq!(causes(&rig, at), ["service_restarting", "service_stopped"], "first it is not known which");
    let starts = |rig: &Rig| rig.said.iter().filter(|s| **s == Say::Start).count();
    assert!(rig.try_input(DriverInput::SetModel { model: Some("stub/wide".into()) }));
    assert_eq!((starts(&rig), rig.wire.close_flush()), (0, Duration::ZERO), "nobody to wait for as the chat closes");
    rig.send("and now", SendMode::Steer);
    assert_eq!(starts(&rig), 1);
    assert_eq!(rig.wire.wake().lines, [Say::Start], "the host keeps one for after this turn, which goes on only then");
    rig.settle();
    assert_eq!(rig.wire.wake(), Default::default(), "the service runs");
    assert_eq!(rig.wire.close_flush(), timing::OPENCODE_CLOSE);
    assert!(rig.fates().values().all(|f| *f == [PromptStage::Completed]), "{:?}", rig.fates());
    assert_eq!(last_call(&rig, "/model").body, Some(json!({"model": {"providerID": "stub", "id": "wide"}})), "what waited is done");
}

#[test]
fn a_task_is_stopped_without_waking_the_model_where_the_service_can() {
    let mut rig = Rig::opened(spec(true));
    rig.send("go", SendMode::Steer);
    rig.quiet();
    let root = rig.root();
    for step in [Step::Text, Step::Call, Step::Background, Step::End, Step::Text, Step::Call, Step::Subagent] {
        assert!(rig.service.step(&root, step), "{step:?}");
    }
    rig.quiet();
    let jobs: Vec<String> = rig.service.jobs.iter().map(|j| j.id.clone()).collect();
    for (job, query) in jobs.iter().zip(["?quiet=true", ""]) {
        assert!(rig.try_input(DriverInput::StopTask { task: job.clone() }));
        let call = last_call(&rig, "/cancel");
        assert_eq!(call.path, format!("/api/experimental/job/{job}/cancel{query}"));
    }
    let call = last_call(&rig, "/cancel");
    // A subagent's session may be gone; the chat's own is not.
    let body = json!({"_tag": "SessionNotFoundError", "message": "Session not found"});
    let out = rig.wire.hear(&Heard::Reply { id: call.id, status: 404, body }, 0);
    assert_eq!(out.events, [ChatEvent::Refused { what: STOP_TASK.into(), reason: "Session not found".into() }]);
}

#[test]
fn a_prompt_that_waits_as_the_service_turns_out_to_be_stopped_starts_it() {
    let mut rig = Rig::opened(spec(true));
    rig.drop_stream();
    rig.send("go", SendMode::Steer);
    let out = rig.wire.hear(&Heard::Down { stopped: true }, rig.service.now);
    assert_eq!(out.lines, [Say::Start]);
}

#[test]
fn a_chat_has_not_left_while_an_answer_is_out_or_was_lost() {
    let mut rig = Rig::opened(spec(false));
    rig.close();
    assert!(!rig.wire.closed_clean(), "the rules are still on the session");
    rig.lose(false);
    assert!(!rig.wire.closed_clean());
    rig.flow(1);
    assert!(rig.wire.closed_clean());
}

#[test]
fn a_deleted_session_ends_the_host_with_why() {
    let mut rig = Rig::opened(spec(true));
    let event = json!({"id": "evt_1", "created": 5, "type": "session.deleted", "data": {"sessionID": rig.root()}});
    let out = rig.wire.hear(&Heard::Event(event), 5);
    assert!(
        out.fail_start && matches!(&out.events[..], [ChatEvent::Failure { failure }] if failure.message == ccm_core::opencode::GONE),
        "{out:?}"
    );
}

/// A chat whose turn waits on the card of `step`.
fn asked(step: Step) -> (Rig, String) {
    let mut rig = Rig::opened(spec(false));
    rig.send("go", SendMode::Steer);
    rig.quiet();
    let root = rig.root();
    for step in [Step::Text, Step::Call, step] {
        assert!(rig.service.step(&root, step), "{step:?}");
    }
    rig.quiet();
    let id = rig.cards.keys().next().cloned().expect("a card");
    (rig, id)
}

#[test]
fn a_refusal_always_carries_words_unless_the_turn_is_to_end() {
    let said = |answer: RequestAnswer| {
        let (mut rig, id) = asked(Step::Ask { save: true });
        rig.answer(&id, answer);
        last_call(&rig, "/permission/").body.unwrap()
    };
    let deny = |reason: Option<&str>| RequestAnswer::Permit { option: "reject".into(), reason: reason.map(str::to_owned) };
    assert_eq!(said(deny(Some("use a file"))), json!({"decision": "reject", "message": "use a file"}));
    assert_eq!(said(deny(None)), json!({"decision": "reject", "message": "The user denied this."}));
    assert_eq!(said(RequestAnswer::Dismiss { reason: None, interrupt: true }), json!({"decision": "reject"}));
    assert_eq!(said(RequestAnswer::Permit { option: "always".into(), reason: None }), json!({"decision": "always"}));
}

#[test]
fn an_answer_the_service_does_not_take_leaves_the_card_and_one_that_came_late_does_not() {
    let (mut rig, id) = asked(Step::Question { drawn: true });
    let card = rig.cards[&id].clone();
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let answer = |typed: &str| RequestAnswer::Answers {
        answers: vec![(questions[0].key.clone(), Answer { chosen: Vec::new(), typed: Some(typed.into()) })],
    };
    let at = rig.events.len();
    rig.answer(&id, answer("bad"));
    rig.quiet();
    let settled = |ok: bool, error: Option<&str>| ChatEvent::RequestSettled { request: id.clone(), ok, error: error.map(str::to_owned) };
    assert_eq!(since(&rig, at), [&settled(false, Some("Not one of the options"))]);
    assert!(rig.cards.contains_key(&id));
    // A terminal answers it while our second answer is on its way.
    rig.answer(&id, answer("mine"));
    rig.service.settle_card(&id, "once", true);
    let at = rig.events.len();
    rig.quiet();
    let late = settled(false, Some("That question was already answered or withdrawn."));
    let gone = ChatEvent::RequestCancelled { request: id.clone() };
    assert_eq!(since(&rig, at), [&gone, &late, &ChatEvent::Run { run: RunState::Running }]);
}

#[test]
fn a_form_no_card_can_show_is_sent_back_with_why() {
    let (mut rig, _) = asked(Step::Question { drawn: true });
    let root = rig.root();
    let form =
        json!({"id": "frm_x", "sessionID": root, "title": "Sign in", "fields": [{"key": "a", "type": "external", "url": "https://x"}]});
    let at = rig.events.len();
    let out = rig.wire.hear(&Heard::Event(json!({"id": "evt_z", "created": i64::MAX, "type": "form.created", "data": {"form": form}})), 0);
    assert_eq!((out.events, rig.events.len()), (Vec::new(), at), "no card");
    let [Say::Call(call)] = &out.lines[..] else { panic!("{:?}", out.lines) };
    assert_eq!(call.method, Method::Delete);
    assert!(call.path.starts_with(&format!("/api/session/{root}/form/frm_x?message=This%20client%20cannot%20show")), "{}", call.path);
}

#[test]
fn a_running_commands_output_is_read_as_it_comes_and_each_piece_once() {
    let records = fixture("open");
    let answers = super::played::answers(&records);
    let mut played = Played::open("ses_d43b88061ffeccmOpen0000001", "/sandbox/work");
    let running = records.iter().position(|r| r["event"]["type"] == "session.tool.progress").unwrap();
    records[..=running].iter().for_each(|r| played.play(r, &answers));
    let started = played.now;
    let mut asked = Vec::new();
    // As the recorded polls were answered, though later than ccm asks.
    for (output, cursor) in [("one\n", 4), ("", 4), ("two\n", 8)] {
        played.now = played.wire.due().expect("the output is read again");
        let out = played.wire.tick(played.now);
        played.take(out);
        let call = played.calls.iter().rev().find(|c| c.path.contains("/output")).unwrap().clone();
        asked.push((played.now - started, call.path.split(['=', '&']).nth(1).unwrap().to_owned()));
        assert_eq!(played.wire.due(), None, "not before it is answered");
        played.reply(call.id, 200, json!({"data": {"output": output, "cursor": cursor, "size": cursor, "truncated": false}}));
    }
    assert_eq!(asked, [(250, "0".into()), (500, "4".into()), (750, "4".into())]);
    let pieces: Vec<&str> = played
        .events
        .iter()
        .filter_map(|e| if let ChatEvent::ToolOutputDelta { text, .. } = e { Some(text.as_str()) } else { None })
        .collect();
    assert_eq!(pieces, ["one\n", "two\n"]);
    records[running + 1..].iter().for_each(|r| played.play(r, &answers));
    let reads = |played: &Played| played.calls.iter().filter(|c| c.path.contains("/output")).count();
    let before = reads(&played);
    let out = played.wire.tick(played.now);
    played.take(out);
    assert_eq!(reads(&played), before, "nothing is read of a command that ended");
}

#[test]
fn a_provider_error_is_said_once_as_the_notice_reads_it_and_a_retry_with_its_moment() {
    let (mut failures, mut retries) = (Vec::new(), Vec::new());
    for played in play_all("errors") {
        for event in &played.events {
            match event {
                ChatEvent::Failure { failure } => {
                    failures.push((failure.kind.clone(), failure.status, failure.stop_reason.is_some(), failure.prompts.len()))
                }
                ChatEvent::Activity { activity } => {
                    retries.extend(activity.retry.map(|r| (r, activity.retry_cause.clone().unwrap(), activity.retry_at_ms.is_some())))
                }
                _ => {}
            }
        }
    }
    let failed = |kind: &str, status: Option<u16>, refusal: bool| (kind.to_owned(), status, refusal, 1);
    let expected = [
        failed("authentication_failed", Some(401), false),
        failed("rate_limit", Some(429), false),
        failed("invalid_request", Some(400), false),
        failed("invalid_request", None, true),
        failed("invalid_request", None, false),
    ];
    for one in &expected {
        assert!(failures.contains(one), "{one:?} is not among {failures:?}");
    }
    let retried = |cause: &str| ((2, 11), cause.to_owned(), true);
    for cause in ["rate_limited", "server", "unreachable", "other"] {
        assert!(retries.contains(&retried(cause)), "{cause}: {retries:?}");
    }
}

#[test]
fn a_calls_card_shows_its_outcome_its_files_and_its_input() {
    let played = play_all("tools").remove(0);
    let results: Vec<_> =
        played.events.iter().filter_map(|e| if let ChatEvent::ToolOutput { result } = e { Some(result) } else { None }).collect();
    let done = played.events.iter().filter(|e| matches!(e, ChatEvent::ToolDone { .. })).count();
    assert_eq!(results.len(), done);
    let edited = results.iter().filter_map(|r| r.file_changes.as_ref()).flat_map(|c| &c.files);
    assert!(edited.clone().any(|f| !f.hunks.is_empty()), "an edit's hunks");
    assert!(results.iter().any(|r| !r.images.is_empty()), "a picture that was read");
    assert!(results.iter().any(|r| r.is_error) && results.iter().any(|r| !r.is_error));
    let live = played.live();
    let calls: Vec<_> = live.blocks().iter().filter(|b| b.tool_name.is_some()).collect();
    for call in &calls {
        assert!(call.done && call.result.is_some(), "{call:?}");
    }
    assert!(calls.len() > 10 && calls.iter().all(|c| serde_json::from_str::<Value>(&c.text).is_ok()));
}
