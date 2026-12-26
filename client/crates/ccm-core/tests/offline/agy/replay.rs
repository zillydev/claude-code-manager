//! The translator replaying real `agy acp` 1.5.22 sessions and a 1.5.27 resume recorded on the agents' lane
//! (`tests/fixtures/agy-wire/`, the sandbox home scrubbed to `/sandbox`; `scripts/record-rpc acp-resume-1.5.27`). The recorder's own writes become the matching `DriverInput`s, its ids are
//! mapped to the translator's, and every reply the translator writes to agy is compared with the recorded one.

use std::collections::HashMap;
use std::path::Path;

use ccm_core::agy::{FORBIDDEN_MODES, Translator};
use ccm_core::driver::{DriverInput, Placement};
use ccm_domain::backend::chat::{Applied, ChatEvent, PromptId, PromptStage, split_level};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard, RequestSource};
use ccm_domain::machines::request::{
    AnswerPayload, FormValue, RawAgyOption, RawAgyOptionMeta, RawAgyToolCall, RawFormChoice, RawFormField, agy_form,
    agy_request_permission, payload,
};
use serde_json::{Value, json};

/// Every event the translator reported, and every line it wrote.
pub(super) struct Replayed {
    pub(super) events: Vec<ChatEvent>,
    written: Vec<Value>,
    cards: Vec<RequestCard>,
}

/// Keeps `out`; the id of the last request it wrote.
fn take(replayed: &mut Replayed, out: ccm_core::agy::Output) -> Option<u64> {
    let lines: Vec<Value> = out.lines.iter().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect();
    let id = lines.iter().rev().find_map(|l| l.get("method").and(l["id"].as_u64()));
    for event in out.events {
        if let ChatEvent::Request { card } = &event {
            replayed.cards.push(card.clone());
        }
        replayed.events.push(event);
    }
    replayed.written.extend(lines);
    id
}

fn fixture(name: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-wire").join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
}

pub(super) fn replay(name: &str, proc: &str, resume: bool) -> Replayed {
    let mut spec = super::spec(Path::new("/sandbox/workspace/acp-record"), resume);
    let resumed = fixture(name).into_iter().find(|r| r["proc"] == proc && r["msg"]["method"] == "session/resume");
    if let Some(id) = resumed.as_ref().and_then(|r| r["msg"]["params"]["sessionId"].as_str()) {
        spec.session = ccm_domain::session::SessionId::new(id).unwrap_or_else(|e| panic!("{e}"));
    }
    let mut t = Translator::new(spec);
    let mut ids: HashMap<String, u64> = HashMap::new();
    let mut replayed = Replayed { events: Vec::new(), written: Vec::new(), cards: Vec::new() };
    let mut unmapped = 10_000u64;
    let mut last_written = take(&mut replayed, t.start());
    for record in fixture(name).into_iter().filter(|r| r["proc"] == proc) {
        let msg = &record["msg"];
        let method = msg["method"].as_str().unwrap_or_default();
        if record["dir"] == "out" {
            let input = match method {
                "initialize" | "session/new" | "session/resume" => None,
                "session/prompt" => {
                    let text = msg["params"]["prompt"][0]["text"].as_str().unwrap_or_default().to_string();
                    let prompt = PromptId(format!("p{}", msg["id"]));
                    let place = if t.in_turn() { Placement::Steer } else { Placement::Turn };
                    Some(DriverInput::Prompt { prompt, text, images: Vec::new(), place })
                }
                "session/cancel" => Some(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }),
                "session/set_model" => Some(DriverInput::SetModel { model: msg["params"]["modelId"].as_str().map(str::to_string) }),
                "session/set_config_option" => Some(DriverInput::SetEffort { effort: msg["params"]["value"].as_str().map(str::to_string) }),
                "session/set_mode" => Some(DriverInput::SetMode { mode: msg["params"]["modeId"].as_str().unwrap_or_default().into() }),
                _ => answer(&replayed.cards, msg),
            };
            if let Some(input) = input {
                last_written = t.input(input, 0).ok().and_then(|out| take(&mut replayed, out));
            }
            if msg.get("method").is_some()
                && msg.get("id").is_some()
                && let Some(ours) = last_written.take()
            {
                ids.insert(msg["id"].to_string(), ours);
            }
            continue;
        }
        let mut msg = msg.clone();
        if msg.get("method").is_none() {
            let ours = ids.get(&msg["id"].to_string()).copied().unwrap_or_else(|| {
                unmapped += 1;
                unmapped
            });
            msg["id"] = json!(ours);
        }
        let mut out = t.on_line(&msg.to_string(), 0);
        // The level that follows a leveled id's model change has no recorded reply; agy answers it before the next prompt.
        while let Some(level) = out
            .lines
            .iter()
            .map(|l| serde_json::from_str::<Value>(l).unwrap_or_default())
            .find(|l| l["method"] == "session/set_config_option" && l["params"]["configId"] == "thought_level")
        {
            let answered = t.on_line(&json!({"jsonrpc": "2.0", "id": level["id"], "result": {}}).to_string(), 0);
            take(&mut replayed, std::mem::replace(&mut out, answered));
        }
        let wrote = take(&mut replayed, out);
        last_written = wrote.or(last_written);
    }
    replayed
}

/// The recorder's reply to a card, as the user's answer that writes it.
fn answer(cards: &[RequestCard], reply: &Value) -> Option<DriverInput> {
    let id = reply["id"].as_str()?;
    let card = cards.iter().rev().find(|c| c.id == id)?.clone();
    let result = &reply["result"];
    let answer = match result["outcome"]["optionId"].as_str() {
        Some(option) => RequestAnswer::Permit { option: option.into(), reason: None },
        None => {
            let content = result["content"].as_object()?;
            let answers = content
                .iter()
                .map(|(k, v)| Some((k.clone(), Answer { chosen: vec![v.as_str()?.into()], typed: None })))
                .collect::<Option<_>>()?;
            RequestAnswer::Answers { answers }
        }
    };
    Some(DriverInput::Answer { card, answer })
}

/// The recorded replies to agy's requests, and the translator's, both in order.
fn replies(name: &str, proc: &str, written: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let is_reply = |m: &Value| m.get("method").is_none() && m["id"].is_string();
    let recorded = fixture(name).into_iter().filter(|r| r["proc"] == proc && r["dir"] == "out").map(|r| r["msg"].clone());
    (recorded.filter(is_reply).collect(), written.iter().filter(|m| is_reply(m)).cloned().collect())
}

/// A request as (method, params).
type Call = (Value, Value);

/// The requests after `initialize` the recorder sent (less the modes agy refuses, which the translator never sends) and
/// the translator's, both in order. The recorder set a leveled id with `session/set_model`; the translator sets its
/// base as the `model` option and then its `thought_level`, which agy 1.5.27 takes alike (proven live).
fn requests(name: &str, proc: &str, written: &[Value]) -> (Vec<Call>, Vec<Call>) {
    let is_request = |m: &Value| m["id"].is_u64() && m["method"].as_str().is_some_and(|m| m != "initialize");
    let forbidden = |m: &Value| m["method"] == "session/set_mode" && FORBIDDEN_MODES.iter().any(|f| m["params"]["modeId"] == *f);
    let shape = |m: &Value| -> Vec<Call> {
        let leveled = m["params"]["modelId"].as_str().map(split_level).filter(|_| m["method"] == "session/set_model");
        let Some((base, Some(level))) = leveled else { return vec![(m["method"].clone(), m["params"].clone())] };
        let set = |option: &str, value: &str| {
            let params = json!({"sessionId": m["params"]["sessionId"], "configId": option, "value": value});
            (json!("session/set_config_option"), params)
        };
        vec![set("model", base), set("thought_level", level)]
    };
    let recorded = fixture(name).into_iter().filter(|r| r["proc"] == proc && r["dir"] == "out").map(|r| r["msg"].clone());
    let recorded = recorded.filter(|m| is_request(m) && !forbidden(m)).flat_map(|m| shape(&m)).collect();
    (recorded, written.iter().filter(|m| is_request(m)).flat_map(shape).collect())
}

fn turn_ends(events: &[ChatEvent]) -> Vec<(bool, bool, Option<String>)> {
    events
        .iter()
        .filter_map(
            |e| if let ChatEvent::TurnEnded { ok, interrupted, text, .. } = e { Some((*ok, *interrupted, text.clone())) } else { None },
        )
        .collect()
}

#[test]
fn a_recorded_session_replays_turn_by_turn() {
    let run = replay("acp-session.jsonl", "a", false);
    let Some(ChatEvent::Info { info }) = run.events.iter().find(|e| matches!(e, ChatEvent::Info { .. })) else { panic!("no Info") };
    assert_eq!(info.version.as_deref(), Some("1.5.22"));
    assert_eq!(info.session.as_ref().map(|s| s.as_str()), Some("3ee1c1fb-3d5e-4153-97a1-812e39f37596"));
    assert_eq!(info.models.len(), 8, "one row per model: {:#?}", info.models);
    assert_eq!(info.modes, ["default", "accept-edits", "auto", "plan"]);
    let ends = turn_ends(&run.events);
    assert_eq!(ends.len(), 5, "ok, echo hi, the degraded question, one steered turn, a cancel: {ends:#?}");
    assert_eq!(ends[0], (true, false, Some("ok".into())));
    assert_eq!(ends[1], (true, false, Some("hi".into())));
    assert!(ends[3].2.as_deref().is_some_and(|t| t.ends_with("steered")), "{:?}", ends[3]);
    assert_eq!((ends[4].0, ends[4].1), (true, true), "the cancel");
    let staged = |stage: PromptStage| run.events.iter().filter(|e| matches!(e, ChatEvent::Prompt { stage: s, .. } if *s == stage)).count();
    assert_eq!((staged(PromptStage::Steering), staged(PromptStage::Steered)), (1, 0), "the wire alone never takes a steer in");
    assert!(!run.events.iter().any(|e| matches!(e, ChatEvent::Detached { .. })), "every update came with a prompt in flight");
    let cards: Vec<_> = run.events.iter().filter_map(|e| if let ChatEvent::Request { card } = e { Some(card) } else { None }).collect();
    assert_eq!(cards.len(), 1);
    assert_eq!((cards[0].id.as_str(), cards[0].source), ("1", RequestSource::AgyPermission));
    assert!(
        run.events.iter().any(|e| matches!(e, ChatEvent::ToolDone { tool_id, is_error: false } if tool_id == "call_1061287407471601728"))
    );
    let (recorded, ours) = replies("acp-session.jsonl", "a", &run.written);
    assert_eq!(ours, recorded);
    let (recorded, ours) = requests("acp-session.jsonl", "a", &run.written);
    assert_eq!((ours.len(), ours), (10, recorded), "every request the translator writes is the one real agy was sent");
    let cancel = run.written.iter().find(|l| l["method"] == "session/cancel").unwrap_or_else(|| panic!("no cancel"));
    assert_eq!(cancel["params"], json!({"sessionId": "3ee1c1fb-3d5e-4153-97a1-812e39f37596"}));
    assert!(run.events.contains(&ChatEvent::Named { name: "Ok Command Response".into() }));
    assert!(run.events.contains(&ChatEvent::Settings(Applied {
        model: Some("gemini-4-neon".into()),
        effort: Some("high".into()),
        mode: Some("default".into()),
        ultracode: None,
        fast: None,
    })));
}

#[test]
fn a_recorded_resume_attaches_without_replay() {
    let run = replay("acp-session.jsonl", "b", true);
    let resume = run.written.iter().find(|l| l["method"].as_str().is_some_and(|m| m.starts_with("session/"))).cloned();
    assert_eq!(resume.map(|l| l["method"].clone()), Some(json!("session/resume")));
    assert!(run.events.iter().any(|e| matches!(e, ChatEvent::Info { info } if info.session.as_ref().map(|s| s.as_str()) == Some("3ee1c1fb-3d5e-4153-97a1-812e39f37596"))));
    assert!(turn_ends(&run.events).is_empty());
    let (recorded, ours) = requests("acp-session.jsonl", "b", &run.written);
    assert_eq!((ours.len(), ours), (1, recorded), "session/resume with the recorded sessionId, cwd and mcpServers");
}

/// agy 1.5.27's second process resumes the session its first opened and ran a turn in: the translator writes the
/// same `session/resume` and attaches to the session agy names, with its title, without replaying the turn.
#[test]
fn a_current_agy_resume_attaches_without_replay() {
    let run = replay("acp-resume-1.5.27.jsonl", "b", true);
    let (recorded, ours) = requests("acp-resume-1.5.27.jsonl", "b", &run.written);
    assert_eq!((ours.len(), ours), (1, recorded), "session/resume with the recorded sessionId, cwd and mcpServers");
    let info = run.events.iter().find_map(|e| if let ChatEvent::Info { info } = e { Some(info) } else { None });
    let info = info.unwrap_or_else(|| panic!("no Info: {:?}", run.events));
    assert_eq!((info.version.as_deref(), info.session.as_ref().map(|s| s.as_str())), (Some("1.5.27"), Some(super::RESUMED)));
    assert!(!info.models.is_empty(), "the resume lists the models a session can be set to");
    assert!(turn_ends(&run.events).is_empty());
}

#[test]
fn a_recorded_form_becomes_numbered_questions_and_its_answer_matches() {
    let run = replay("acp-elicitation.jsonl", "c", false);
    let Some(card) = run.events.iter().find_map(|e| if let ChatEvent::Request { card } = e { Some(card) } else { None }) else { panic!() };
    assert_eq!(card.source, RequestSource::AgyForm);
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let shape: Vec<_> = questions.iter().map(|q| (q.key.as_str(), q.text.as_str(), q.other.as_deref())).collect();
    assert_eq!(shape, [("q1", "Which color do you prefer?", Some("q1_other")), ("q2", "Which fruit do you prefer?", Some("q2_other"))]);
    assert_eq!(
        questions[0].options.iter().map(|o| (o.value.as_str(), o.label.as_str())).collect::<Vec<_>>(),
        [("1", "Red"), ("2", "Blue")]
    );
    let (recorded, ours) = replies("acp-elicitation.jsonl", "c", &run.written);
    assert_eq!(ours, recorded);
    let (recorded, ours) = requests("acp-elicitation.jsonl", "c", &run.written);
    assert_eq!(ours, recorded);
    assert_eq!(turn_ends(&run.events), [(true, false, Some("Your answers:\n- **Color:** Blue\n- **Fruit:** Pear".into()))]);
    let last = run.events.iter().rev().find(|e| matches!(e, ChatEvent::Settings(_)));
    assert_eq!(
        last,
        Some(&ChatEvent::Settings(Applied {
            model: Some("gemini-4-neon".into()),
            effort: Some("low".into()),
            mode: Some("default".into()),
            ultracode: None,
            fast: None
        }))
    );
}

/// The cards the translator built from real agy's asks are the domain builders' cards for the same raw asks, and the
/// replies it wrote are the domain's payloads: the driver and the domain share one card and answer path.
#[test]
fn recorded_asks_become_the_domain_builders_cards() {
    let form = replay("acp-elicitation.jsonl", "c", false);
    let choice = |value: &str, label: &str| RawFormChoice { value: value.into(), label: Some(label.into()) };
    let field = |key: &str, title: &str, description: Option<&str>, options: Vec<RawFormChoice>| RawFormField {
        key: key.into(),
        title: Some(title.into()),
        description: description.map(Into::into),
        kind: "string".into(),
        options,
    };
    let fields = vec![
        field("q1", "Which color do you prefer?", None, vec![choice("1", "Red"), choice("2", "Blue")]),
        field("q1_other", "Other", Some("Optional free-form answer to: Which color do you prefer?"), Vec::new()),
        field("q2", "Which fruit do you prefer?", None, vec![choice("1", "Apple"), choice("2", "Pear")]),
        field("q2_other", "Other", Some("Optional free-form answer to: Which fruit do you prefer?"), Vec::new()),
    ];
    let want = agy_form("1", fields).unwrap_or_else(|| panic!("the recorded form builds a card"));
    assert_eq!(form.cards, std::slice::from_ref(&want));
    let pick = |key: &str| (key.to_string(), Answer { chosen: vec!["2".into()], typed: None });
    let encoded = payload(&want, &RequestAnswer::Answers { answers: vec![pick("q1"), pick("q2")] });
    let content = vec![("q1".to_string(), FormValue::Text("2".into())), ("q2".to_string(), FormValue::Text("2".into()))];
    assert_eq!(encoded, Ok(AnswerPayload::AgyFormAccept { content }));
    let reply = form.written.iter().find(|l| l["id"] == "1" && l.get("result").is_some()).map(|l| l["result"].clone());
    assert_eq!(reply, Some(json!({"action": "accept", "content": {"q1": "2", "q2": "2"}})));

    let session = replay("acp-session.jsonl", "a", false);
    let recorded =
        fixture("acp-session.jsonl").into_iter().find(|r| r["proc"] == "a" && r["msg"]["method"] == "session/request_permission");
    let params = recorded.map(|r| r["msg"]["params"].clone()).unwrap_or_else(|| panic!("no permission recorded"));
    let call = &params["toolCall"];
    let text = |v: &Value| v.as_str().map(str::to_string);
    let raw_call = RawAgyToolCall {
        tool_call_id: call["toolCallId"].as_str().unwrap_or_default().into(),
        name: text(&call["name"]),
        title: text(&call["title"]),
        kind: text(&call["kind"]),
    };
    let options = params["options"].as_array().into_iter().flatten().map(|o| {
        let warning = &o["_meta"]["agy.security.warning"];
        let warning = warning
            .is_object()
            .then(|| ccm_domain::backend::request::SecurityWarning { title: text(&warning["title"]), message: text(&warning["message"]) });
        RawAgyOption {
            option_id: o["optionId"].as_str().unwrap_or_default().into(),
            name: o["name"].as_str().unwrap_or_default().into(),
            kind: o["kind"].as_str().unwrap_or_default().into(),
            meta: warning.map(|w| RawAgyOptionMeta { warning: Some(w) }),
        }
    });
    let want = agy_request_permission("1", raw_call, call["rawInput"].to_string(), options.collect());
    assert_eq!(session.cards, [want]);
    let RequestBody::Permission(p) = &session.cards[0].body else { panic!() };
    assert_eq!((p.tool.as_str(), p.summary.as_str()), ("run_command", "echo hi"), "agy's own tool name, before ACP's kind");
}

#[test]
fn recorded_tool_calls_stream_their_raw_input_and_head_as_the_store_does() {
    let mut heads = Vec::new();
    for (name, proc) in [("acp-session.jsonl", "a"), ("acp-elicitation.jsonl", "c")] {
        let events = replay(name, proc, false).events;
        let mut tools: HashMap<(String, u32), String> = HashMap::new();
        let mut inputs: HashMap<String, String> = HashMap::new();
        for event in &events {
            match event {
                ChatEvent::BlockStart { message_id, index, tool_id: Some(id), .. } => {
                    tools.insert((message_id.clone(), *index), id.clone());
                }
                ChatEvent::Delta { message_id, index, text } if let Some(id) = tools.get(&(message_id.clone(), *index)) => {
                    inputs.entry(id.clone()).or_default().push_str(text);
                }
                // A block takes no delta once stopped, so the input must all be in before this.
                ChatEvent::BlockStop { message_id, index } => drop(tools.remove(&(message_id.clone(), *index))),
                _ => {}
            }
        }
        let calls = fixture(name).into_iter().filter(|r| r["proc"] == proc && r["msg"]["params"]["update"]["sessionUpdate"] == "tool_call");
        for call in calls {
            let update = &call["msg"]["params"]["update"];
            let id = update["toolCallId"].as_str().unwrap_or_default();
            let streamed = inputs.get(id).unwrap_or_else(|| panic!("{id} streamed no input: {events:?}"));
            assert_eq!(serde_json::from_str::<Value>(streamed).ok().as_ref(), Some(&update["rawInput"]), "{id}");
            heads.push(ccm_core::store::tool_summary(update["name"].as_str().unwrap_or_default(), streamed));
        }
    }
    assert_eq!(heads, ["echo hi", "Which color do you prefer?", "Which color do you prefer?"]);
}
