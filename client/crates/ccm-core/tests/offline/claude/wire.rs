//! The argv and the lines ccm writes, against what the recorded sessions wrote, and the init burst's order.

use ccm_core::claude::{Translator, wire};
use ccm_core::driver::{DriverError, DriverInput, Placement};
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{Applied, ChatEvent, HostPhase, ImageAttachment, PromptId, PromptStage};
use serde_json::{Value, json};

use super::{Recording, all_recordings, parsed, recording};

fn session() -> SessionId {
    SessionId::new("8f0c6a52-3a8e-4f43-9d2b-6c1e2f3a4b5c").unwrap_or_else(|e| panic!("{e}"))
}

fn prompt(id: &str) -> PromptId {
    PromptId(id.to_string())
}

#[test]
fn argv_is_the_recorded_command_line() {
    all_recordings().iter().for_each(argv_is_ccms);
}

pub(super) fn argv_is_ccms(rec: &Recording) {
    let at = rec.args.iter().position(|a| a == "--session-id" || a == "--resume");
    let Some(at) = at else { panic!("{}: no session flag", rec.name) };
    let mut ours = wire::args(rec.session().as_str(), rec.args[at] == "--resume", None, None, None);
    // The permission recordings ran without bypass, so that Claude would ask.
    if !rec.args.iter().any(|a| a == "--dangerously-skip-permissions") {
        ours.retain(|a| a != "--dangerously-skip-permissions");
    }
    // A probe's own extra flags (an MCP config) are redacted to `<arg>`.
    let theirs: Vec<&String> = rec.args[..at + 2].iter().filter(|a| *a != "<arg>").collect();
    assert_eq!(ours.iter().collect::<Vec<_>>(), theirs, "{}", rec.name);
}

#[test]
fn argv_carries_a_safe_pick_and_drops_one_that_reads_as_a_flag() {
    let args = wire::args("s", true, Some("claude-opus-5-5[1m]"), Some("xhigh"), None);
    assert_eq!(args[args.len() - 6..], ["--resume", "s", "--model", "claude-opus-5-5[1m]", "--effort", "xhigh"]);
    let args = wire::args("s", false, Some("--dangerously-skip-permissions"), Some("ultra"), None);
    assert_eq!(args[args.len() - 2..], ["--session-id", "s"], "unsafe flags are left out: {args:?}");
}

#[test]
fn claude_takes_five_levels_and_rejects_codex_only_efforts() {
    assert_eq!(wire::EFFORTS, ["low", "medium", "high", "xhigh", "max"]);
    for level in ["ultra", "persistent"] {
        assert!(ccm_domain::backend::chat::EFFORTS.contains(&level), "the shared strip lists {level} for Codex");
        assert!(!wire::safe_effort(level));
    }
}

#[test]
fn argv_sets_ultracode_on_or_off_through_the_flag_settings() {
    let args = wire::args("s", false, None, Some("high"), Some(true));
    assert_eq!(args[args.len() - 4..], ["--effort", "high", "--settings", r#"{"ultracode":true}"#]);
    let off = wire::args("s", false, None, None, Some(false));
    assert_eq!(off[off.len() - 2..], ["--settings", r#"{"ultracode":false}"#], "overrides a user setting that turns it on");
    assert!(!wire::args("s", false, None, None, None).contains(&"--settings".to_string()), "unchosen: the CLI's own");
}

/// Ultracode is its own setting (2.1.336: `applied.ultracode`, offered while `ultracodeAvailable`), never an effort.
#[test]
fn an_ultracode_toggle_is_a_flag_setting_and_rereads_the_settings() {
    let mut t = Translator::new(&session(), None);
    t.start();
    let lines = t.input(DriverInput::SetUltracode { on: true }).unwrap_or_else(|e| panic!("{e}"));
    let lines: Vec<Value> = lines.iter().map(|l| parsed(l)).collect();
    let requests: Vec<Value> = lines.iter().map(|l| l["request"].clone()).collect();
    assert_eq!(
        requests,
        [json!({ "subtype": "apply_flag_settings", "settings": { "ultracode": true } }), json!({ "subtype": "get_settings" })]
    );
    let id = |at: usize| lines[at]["request_id"].as_str().unwrap_or_default().to_string();
    let applied = |available: bool| json!({ "applied": { "model": "claude-haiku-5-5", "effort": "high", "ultracode": true, "ultracodeAvailable": available } });
    let on = Applied { model: Some("claude-haiku-5-5".into()), effort: Some("high".into()), mode: None, ultracode: Some(true), fast: None };
    assert_eq!(t.feed(&answer(&id(1), applied(true)), 0).events, [ChatEvent::Settings(on.clone())]);
    let again: Vec<Value> =
        t.input(DriverInput::SetUltracode { on: false }).unwrap_or_else(|e| panic!("{e}")).iter().map(|l| parsed(l)).collect();
    let reread = again[1]["request_id"].as_str().unwrap_or_default();
    let hidden = t.feed(&answer(reread, applied(false)), 0).events;
    assert_eq!(hidden, [ChatEvent::Settings(Applied { ultracode: None, ..on })], "not offered: none, whatever it says");

    let refused =
        json!({ "type": "control_response", "response": { "subtype": "error", "request_id": again[0]["request_id"], "error": "no" } });
    let events = t.feed(&refused.to_string(), 0).events;
    assert_eq!(events, [ChatEvent::Refused { what: "set ultracode".into(), reason: "no".into() }]);
}

/// A typed `/effort ultracode` or `/model sonnet` runs as a local command and changes what answers next unannounced.
#[test]
fn a_local_commands_output_rereads_the_settings_once() {
    let mut t = Translator::new(&session(), None);
    t.start();
    let output = json!({
        "type": "assistant", "uuid": "u1", "session_id": session().as_str(), "parent_tool_use_id": null,
        "local_command_source": "<local-command-stdout>Ultracode on</local-command-stdout>",
        "message": { "id": "m1", "model": "<synthetic>", "role": "assistant", "content": [{ "type": "text", "text": "Ultracode on" }] }
    })
    .to_string();
    let fed = t.feed(&output, 0);
    assert!(matches!(fed.events.as_slice(), [ChatEvent::CommandOutput { .. }, ..]), "{:?}", fed.events);
    let asks: Vec<Value> = fed.replies.iter().map(|l| parsed(l)["request"].clone()).collect();
    assert_eq!(asks, [json!({ "subtype": "get_settings" })]);
    assert!(t.feed(&output, 0).replies.is_empty(), "a replayed output asks nothing");
}

/// Every recorded line ccm's builders cover, rebuilt from its own fields, is byte-for-byte JSON-equal.
#[test]
fn every_recorded_stdin_line_is_what_the_builders_write() {
    let mut checked = 0;
    for rec in all_recordings() {
        for v in rec.stdin() {
            let Some(rebuilt) = rebuild(&v) else { continue };
            assert_eq!(parsed(&rebuilt), v, "{}", rec.name);
            checked += 1;
        }
    }
    assert!(checked >= 120, "the builders cover the recorded lines: {checked}");
}

fn rebuild(v: &Value) -> Option<String> {
    let id = v["request_id"].as_str().unwrap_or_default();
    let request = &v["request"];
    match (v["type"].as_str()?, request["subtype"].as_str()) {
        // Recordings from before ccm stamped `origin`, and the `priority` probes, are the recorder's own lines.
        ("user", _) if v.get("origin").is_some() && v.get("priority").is_none() => {
            let content = &v["message"]["content"];
            let (text, images) = match content {
                Value::String(text) => (text.clone(), Vec::new()),
                Value::Array(blocks) => {
                    let text = blocks.iter().find(|b| b["type"] == "text")?["text"].as_str()?.to_string();
                    let images = blocks
                        .iter()
                        .filter(|b| b["type"] == "image")
                        .map(|b| ImageAttachment {
                            media_type: b["source"]["media_type"].as_str().unwrap_or_default().into(),
                            base64: b["source"]["data"].as_str().unwrap_or_default().into(),
                        })
                        .collect();
                    (text, images)
                }
                _ => return None,
            };
            let behind = v.get("requeue_if_interrupted_within_ms").is_some();
            let uuid = prompt(v["uuid"].as_str()?);
            Some(wire::user(&uuid, v["session_id"].as_str()?, &text, &images, behind))
        }
        ("control_request", Some("initialize")) if request.get("perTaskStopAffordance").is_some() => Some(wire::initialize(id)),
        ("control_request", Some("get_settings")) => Some(wire::get_settings(id)),
        ("control_request", Some("set_model")) => Some(wire::set_model(id, request["model"].as_str())),
        ("control_request", Some("apply_flag_settings")) if request["settings"].get("effortLevel").is_some() => {
            Some(wire::set_effort(id, request["settings"]["effortLevel"].as_str()))
        }
        ("control_request", Some("apply_flag_settings")) if request["settings"]["ultracode"].is_boolean() => {
            Some(wire::set_ultracode(id, request["settings"]["ultracode"].as_bool()?))
        }
        // `send_now` and a send-now naming the prompt it arms (`message_uuid`) are the recorder's probes.
        ("control_request", Some("interrupt")) if request.get("message_uuid").is_some() || request.get("send_now").is_some() => None,
        ("control_request", Some("interrupt")) => {
            let names = request["for_user_message_uuids"].as_array().into_iter().flatten();
            let names: Vec<PromptId> = names.filter_map(Value::as_str).map(prompt).collect();
            Some(wire::interrupt(id, &names, request["cancel_queued"].as_bool() == Some(true)))
        }
        _ => None,
    }
}

#[test]
fn a_stop_names_the_prompts_it_is_given() {
    let prompts: Vec<PromptId> = (0..3).map(|n| prompt(&format!("p{n}"))).collect();
    let line = parsed(&wire::interrupt("ccm-9", &prompts, false));
    let names: Vec<String> = (0..3).map(|n| format!("p{n}")).collect();
    assert_eq!(line["request"], json!({ "subtype": "interrupt", "for_user_message_uuids": names }));
    assert_eq!(parsed(&wire::interrupt("ccm-9", &[], false))["request"], json!({ "subtype": "interrupt" }));
    let cancelling = parsed(&wire::interrupt("ccm-9", &prompts[..1], true));
    assert_eq!(cancelling["request"], json!({ "subtype": "interrupt", "for_user_message_uuids": ["p0"], "cancel_queued": true }));
}

#[test]
fn the_init_burst_goes_out_first_and_ids_count_from_one() {
    let mut t = Translator::new(&session(), None);
    let sent = t.input(DriverInput::Prompt { prompt: prompt("u1"), text: "hi".into(), images: Vec::new(), place: Placement::Turn });
    let lines: Vec<Value> = sent.unwrap_or_else(|e| panic!("{e}")).iter().map(|l| parsed(l)).collect();
    let rec = recording("model-settings");
    let recorded: Vec<Value> = rec.stdin().take(2).collect();
    let renamed = |mut v: Value, id: &str| {
        v["request_id"] = json!(id);
        v
    };
    assert_eq!(lines[0], renamed(recorded[0].clone(), "ccm-1"), "initialize, as the recorder wrote it");
    assert_eq!(lines[1], renamed(recorded[1].clone(), "ccm-2"), "then get_settings");
    assert_eq!(lines.len(), 2, "the prompt waits for initialize's answer: {lines:?}");
    assert!(t.start().is_empty(), "the burst goes out once");
    let more = t.input(DriverInput::SetMode { mode: "plan".into() }).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(parsed(&more[0])["request_id"], "ccm-3");
    let fed = t.feed(&answer("ccm-1", json!({})), 0);
    assert_eq!(fed.events.first(), Some(&ChatEvent::Phase { phase: HostPhase::Live }));
    assert!(fed.replies.is_empty(), "the prompt waits for the first settings too: {:?}", fed.replies);
    let fed = t.feed(&answer("ccm-2", json!({ "applied": { "model": "m", "effort": "high" } })), 0);
    assert_eq!(fed.replies.len(), 1, "the held prompt goes out with their answer: {:?}", fed.replies);
    assert_eq!(parsed(&fed.replies[0])["type"], "user");
}

fn answer(id: &str, body: Value) -> String {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": body } }).to_string()
}

fn send(t: &mut Translator, id: &str) -> Vec<String> {
    let sent = t.input(DriverInput::Prompt { prompt: prompt(id), text: id.into(), images: Vec::new(), place: Placement::Turn });
    sent.unwrap_or_else(|e| panic!("{e}"))
}

fn summaries(on: Value) -> Value {
    json!({ "effective": { "showThinkingSummaries": on }, "applied": { "model": "m", "effort": "high" } })
}

/// Headless Claude streams thinking as empty deltas unless asked for summaries, so a user whose settings want them
/// has the display set ahead of the first prompt, budget untouched.
#[test]
fn a_prompt_waits_for_the_first_settings_and_follows_the_display_they_ask_for() {
    let display = json!({ "subtype": "set_max_thinking_tokens", "thinking_display": "summarized" });
    let mut t = Translator::new(&session(), None);
    send(&mut t, "u1");
    t.feed(&answer("ccm-1", json!({})), 0);
    let lines: Vec<Value> = t.feed(&answer("ccm-2", summaries(json!(true))), 0).replies.iter().map(|l| parsed(l)).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["request"], display, "the display first, with no budget");
    assert_eq!(lines[1]["type"], "user", "then the prompt");

    for off in [json!(false), Value::Null] {
        let mut t = Translator::new(&session(), None);
        send(&mut t, "u1");
        t.feed(&answer("ccm-1", json!({})), 0);
        let replies = t.feed(&answer("ccm-2", summaries(off.clone())), 0).replies;
        let types: Vec<Value> = replies.iter().map(|l| parsed(l)["type"].clone()).collect();
        assert_eq!(types, ["user"], "{off}: no display request");
    }

    // Claude answers in the order it finishes: settings read first still set the display before the prompt goes.
    let mut t = Translator::new(&session(), None);
    send(&mut t, "u1");
    let early = t.feed(&answer("ccm-2", summaries(json!(true))), 0).replies;
    assert_eq!(early.iter().map(|l| parsed(l)["request"].clone()).collect::<Vec<_>>(), [display]);
    let late = t.feed(&answer("ccm-1", json!({})), 0).replies;
    assert_eq!(late.iter().map(|l| parsed(l)["type"].clone()).collect::<Vec<_>>(), ["user"]);
    assert_eq!(send(&mut t, "u2").len(), 1, "ready: a prompt goes straight out");
}

#[test]
fn a_refused_first_settings_still_lets_the_prompt_out() {
    let mut t = Translator::new(&session(), None);
    send(&mut t, "u1");
    t.feed(&answer("ccm-1", json!({})), 0);
    let refused = json!({ "type": "control_response", "response": { "subtype": "error", "request_id": "ccm-2", "error": "no" } });
    let replies = t.feed(&refused.to_string(), 0).replies;
    assert_eq!(replies.iter().map(|l| parsed(l)["type"].clone()).collect::<Vec<_>>(), ["user"], "{replies:?}");
}

#[test]
fn a_stop_while_the_settings_are_unanswered_cancels_the_held_prompt_unwritten() {
    let mut t = Translator::new(&session(), None);
    send(&mut t, "u1");
    t.feed(&answer("ccm-1", json!({})), 0);
    let stop = t
        .input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false })
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(stop.is_empty(), "Claude never read it: {stop:?}");
    let fed = t.feed(&answer("ccm-2", summaries(json!(false))), 0);
    assert!(fed.replies.is_empty(), "no prompt goes out: {:?}", fed.replies);
    assert!(fed.events.contains(&ChatEvent::Prompt { prompt: prompt("u1"), stage: PromptStage::Cancelled }), "{:?}", fed.events);
}

#[test]
fn a_start_mode_is_set_inside_the_burst() {
    let mut t = Translator::new(&session(), Some("plan".into()));
    let lines: Vec<Value> = t.start().iter().map(|l| parsed(l)).collect();
    let subtypes: Vec<&str> = lines.iter().filter_map(|l| l["request"]["subtype"].as_str()).collect();
    assert_eq!(subtypes, ["initialize", "set_permission_mode", "get_settings"]);
    assert_eq!(lines[1]["request"]["mode"], "plan");
}

#[test]
fn an_effort_change_rereads_the_settings_in_the_same_burst() {
    let mut t = Translator::new(&session(), None);
    t.start();
    let subtypes = |lines: Vec<String>| -> Vec<Value> { lines.iter().map(|l| parsed(l)["request"].clone()).collect() };
    let effort = t.input(DriverInput::SetEffort { effort: None }).unwrap_or_else(|e| panic!("{e}"));
    let cleared = json!({ "subtype": "apply_flag_settings", "settings": { "effortLevel": null } });
    assert_eq!(subtypes(effort), [cleared, json!({ "subtype": "get_settings" })]);
    let refused = t.input(DriverInput::SetEffort { effort: Some("ultra".into()) });
    assert!(matches!(refused, Err(DriverError::Unsupported(_))), "{refused:?}");
}

/// `set_model` can take hundreds of milliseconds (`model-settings`' rec-9: 565 ms) while `get_settings` answers in
/// two, and Claude answers in the order it finishes: settings read before the model switched name the old model.
#[test]
fn a_model_change_rereads_the_settings_only_once_claude_answered_it() {
    let mut t = Translator::new(&session(), None);
    t.start();
    let applied = |model: &str, effort: Option<&str>| json!({ "applied": { "model": model, "effort": effort } });
    let settings = |model: &str, effort: Option<&str>| {
        ccm_domain::backend::chat::ChatEvent::Settings(Applied {
            model: Some(model.into()),
            effort: effort.map(Into::into),
            ..Applied::default()
        })
    };
    assert_eq!(
        t.feed(&answer("ccm-2", applied("claude-haiku-5-5", Some("medium"))), 0).events,
        [settings("claude-haiku-5-5", Some("medium"))]
    );

    let lines: Vec<Value> = t
        .input(DriverInput::SetModel { model: Some("haiku-4-5".into()) })
        .unwrap_or_else(|e| panic!("{e}"))
        .iter()
        .map(|l| parsed(l))
        .collect();
    assert_eq!(lines.iter().map(|l| l["request"].clone()).collect::<Vec<_>>(), [json!({ "subtype": "set_model", "model": "haiku-4-5" })]);
    let set_model = lines[0]["request_id"].as_str().unwrap_or_default().to_string();
    // An effort change while the model switches: its re-read answers first and still names the old model.
    let effort: Vec<Value> = t
        .input(DriverInput::SetEffort { effort: Some("high".into()) })
        .unwrap_or_else(|e| panic!("{e}"))
        .iter()
        .map(|l| parsed(l))
        .collect();
    let early = effort[1]["request_id"].as_str().unwrap_or_default().to_string();
    let stale = t.feed(&answer(&early, applied("claude-haiku-5-5", Some("high"))), 0);
    assert!(stale.events.is_empty(), "settings read mid-switch are not shown: {:?}", stale.events);

    let switched = t.feed(&answer(&set_model, json!({ "model": "claude-haiku-4-5-20251001" })), 0);
    let reread: Vec<Value> = switched.replies.iter().map(|l| parsed(l)).collect();
    assert_eq!(reread.iter().map(|l| l["request"].clone()).collect::<Vec<_>>(), [json!({ "subtype": "get_settings" })]);
    let reread = reread[0]["request_id"].as_str().unwrap_or_default().to_string();
    assert_ne!(reread, early);
    let events = t.feed(&answer(&reread, applied("claude-haiku-4-5-20251001", None)), 0).events;
    assert_eq!(events, [settings("claude-haiku-4-5-20251001", None)], "the new model, and the effort it left");
}

#[test]
fn a_prompt_with_images_is_a_block_list_and_one_behind_asks_to_be_put_back() {
    let image = ImageAttachment { media_type: "image/png".into(), base64: "AAAA".into() };
    let line = parsed(&wire::user(&prompt("u"), "s", "look", &[image], true));
    assert_eq!(
        line["message"]["content"],
        json!([{ "type": "text", "text": "look" }, { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } }])
    );
    assert_eq!(line["origin"], json!({ "kind": "human" }));
    assert_eq!(line["requeue_if_interrupted_within_ms"], json!(wire::REQUEUE_MS));
    assert!(parsed(&wire::user(&prompt("u"), "s", "x", &[], false)).get("requeue_if_interrupted_within_ms").is_none());
}

#[test]
fn a_stop_before_initialize_answers_cancels_the_held_prompts_unwritten() {
    let mut t = Translator::new(&session(), None);
    let send = |t: &mut Translator, id: &str| {
        let sent = t.input(DriverInput::Prompt {
            prompt: prompt(id),
            text: id.into(),
            images: Vec::new(),
            place: if id == "u1" { Placement::Turn } else { Placement::Steer },
        });
        sent.unwrap_or_else(|e| panic!("{e}"))
    };
    send(&mut t, "u1");
    assert!(send(&mut t, "u2").is_empty(), "held too");
    let stop = t
        .input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false })
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(stop.is_empty(), "nothing to interrupt: Claude never read them: {stop:?}");
    let answer = json!({"type": "control_response", "response": {"subtype": "success", "request_id": "ccm-1", "response": {}}});
    let fed = t.feed(&answer.to_string(), 0);
    assert!(fed.replies.is_empty(), "no prompt goes out: {:?}", fed.replies);
    let cancelled: Vec<&ChatEvent> = fed.events.iter().filter(|e| matches!(e, ChatEvent::Prompt { .. })).collect();
    let stage = |id: &str| ChatEvent::Prompt { prompt: prompt(id), stage: PromptStage::Cancelled };
    assert_eq!(cancelled, [&stage("u1"), &stage("u2")], "both go back, oldest first");
    let later = t
        .input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false })
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(parsed(&later[0])["request"]["subtype"], "interrupt", "live, a Stop interrupts");
}

/// The info a run reports once its first settings answer: `flag` is whether it was started with `--model`.
fn default_reported(flag: bool) -> Vec<Option<String>> {
    let t = Translator::new(&session(), None);
    let mut t = if flag { t.with_model_flag() } else { t };
    t.start();
    let init = t.feed(&answer("ccm-1", json!({ "claude_code_version": "2.1.337", "models": [{ "value": "default" }] })), 0);
    let settings = t.feed(&answer("ccm-2", json!({ "applied": { "model": "claude-opus-5-5", "effort": "high" } })), 0);
    let later = t.feed(&answer("ccm-3", json!({ "applied": { "model": "claude-haiku-5-5" } })), 0);
    let infos = init.events.into_iter().chain(settings.events).chain(later.events);
    infos.filter_map(|e| if let ChatEvent::Info { info } = e { Some(info.default_model) } else { None }).collect()
}

#[test]
fn a_run_started_unpicked_reports_its_first_applied_model_as_the_clis_default() {
    assert_eq!(default_reported(false), [None, Some("claude-opus-5-5".into())], "initialize's info, then the default once");
    assert_eq!(default_reported(true), [None], "a run on `--model` applies the pick, which is no default");
}
