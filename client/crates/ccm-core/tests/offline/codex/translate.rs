//! The translator against scripted `codex app-server` lines, for what a recorded turn does not show: a thread resumed
//! with the user's permissions, settings chosen between turns, a Stop before Codex named the turn, a refused
//! `turn/start`, a retried error, failures given as an object or only on `turn/completed`, reasoning summaries in
//! parts, a reply seen only complete, and a request the client does not serve.

use ccm_core::codex::Translator;
use ccm_core::codex::translate::Output;
use ccm_core::driver::{DriverInput, DriverSpec, Permissions, Placement, TitleAsk};
use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId, PromptStage};
use serde_json::{Value, json};

use super::replay::spec;
use crate::sid;

pub(super) const THREAD: &str = "019-thread";
pub(super) const TURN: &str = "019-turn";
/// The rollout `thread/start|resume` names.
pub(super) const ROLLOUT: &str = "/sandbox/codex/sessions/2026/12/11/rollout-2026-12-11T00-00-00-019-thread.jsonl";

fn models() -> Value {
    let efforts = json!([{"reasoningEffort": "low"}, {"reasoningEffort": "ultra"}]);
    let sol = json!({"id": "gpt-6.2-sol", "model": "gpt-6.2-sol", "displayName": "GPT-6.2-Sol", "hidden": false, "isDefault": true,
        "defaultReasoningEffort": "low", "supportedReasoningEfforts": efforts});
    json!({"data": [sol], "nextCursor": null})
}

pub(super) fn lines(out: &Output) -> Vec<Value> {
    out.lines.iter().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
}

pub(super) fn sent<'a>(written: &'a [Value], method: &str) -> &'a Value {
    written.iter().rev().find(|l| l["method"] == method).unwrap_or_else(|| panic!("no {method} in {written:?}"))
}

/// A translator whose thread is open, with every line it wrote and every event it reported.
pub(super) struct Open {
    pub(super) t: Translator,
    pub(super) written: Vec<Value>,
    pub(super) events: Vec<ChatEvent>,
    /// Every title it asked for, in order.
    pub(super) titles: Vec<TitleAsk>,
}

impl Open {
    /// Its thread is still to open.
    pub(super) fn starting(spec: DriverSpec) -> Open {
        let mut open = Open { t: Translator::new(spec), written: Vec::new(), events: Vec::new(), titles: Vec::new() };
        let first = open.t.start();
        open.keep(first);
        open
    }

    pub(super) fn new(spec: DriverSpec) -> Open {
        let method = if spec.resume { "thread/resume" } else { "thread/start" };
        let mut open = Open::starting(spec);
        open.reply("initialize", json!({"userAgent": "ccm/0.175.0 (Mac OS 27; arm64)"}));
        open.reply("model/list", models());
        open.reply(method, json!({"thread": {"id": THREAD, "path": ROLLOUT}, "model": "gpt-6.2-sol", "reasoningEffort": "low"}));
        open
    }

    pub(super) fn keep(&mut self, out: Output) {
        self.written.extend(lines(&out));
        self.events.extend(out.events);
        self.titles.extend(out.title);
    }

    /// Answers the last `method` request the translator wrote.
    pub(super) fn reply(&mut self, method: &str, result: Value) {
        let id = sent(&self.written, method)["id"].clone();
        let out = self.t.on_line(&json!({"id": id, "result": result}).to_string(), 0);
        self.keep(out);
    }

    pub(super) fn refuse(&mut self, method: &str, message: &str) {
        let id = sent(&self.written, method)["id"].clone();
        let out = self.t.on_line(&json!({"id": id, "error": {"code": -32600, "message": message}}).to_string(), 0);
        self.keep(out);
    }

    pub(super) fn hear(&mut self, method: &str, params: Value) {
        let out = self.t.on_line(&json!({"method": method, "params": params}).to_string(), 0);
        self.keep(out);
    }

    pub(super) fn input(&mut self, input: DriverInput) {
        let out = self.t.input(input, 0).unwrap_or_else(|e| panic!("{e}"));
        self.keep(out);
    }

    pub(super) fn prompt(&mut self, id: &str) {
        self.send(id, Placement::Turn);
    }

    pub(super) fn send(&mut self, id: &str, place: Placement) {
        self.input(DriverInput::Prompt { prompt: PromptId(id.into()), text: format!("{id} text"), images: Vec::new(), place });
    }

    /// Runs a turn up to its `turn/started`.
    pub(super) fn running(&mut self) {
        self.prompt("p1");
        self.reply("turn/start", json!({"turn": {"id": TURN, "status": "inProgress"}}));
        self.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": TURN}}));
    }

    pub(super) fn failures(&self) -> Vec<&ccm_domain::backend::chat::TurnFailure> {
        self.events.iter().filter_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure) } else { None }).collect()
    }

    pub(super) fn take(&mut self) -> Vec<ChatEvent> {
        std::mem::take(&mut self.events)
    }
}

#[test]
fn a_resumed_thread_keeps_its_id_and_asks_with_the_user_s_permissions() {
    let spec =
        DriverSpec { session: sid(THREAD), resume: true, permissions: Permissions { auto_approve: false, sandbox: false }, ..spec() };
    let open = Open::new(spec);
    let resume = sent(&open.written, "thread/resume");
    assert_eq!(
        resume["params"],
        json!({"threadId": THREAD, "excludeTurns": true, "approvalPolicy": "on-request", "sandbox": "danger-full-access", "approvalsReviewer": "user"})
    );
    assert!(!open.written.iter().any(|l| l["method"] == "thread/start"));
    let info = open.events.iter().find_map(|e| if let ChatEvent::Info { info } = e { Some(info) } else { None });
    assert_eq!(info.and_then(|i| i.session.clone()), Some(sid(THREAD)));
    assert_eq!(open.t.thread(), Some(THREAD));
}

/// Codex answers a resume with the thread's stored level, or with its own for the model when the resume names one.
#[test]
fn a_resume_names_its_model_only_to_drop_the_level_stored_with_the_last_one() {
    let resumed = |model: Option<&str>, effort: Option<&str>, level: &str| {
        let wants = DriverSpec { model: model.map(Into::into), effort: effort.map(Into::into), ..spec() };
        let mut open = Open::starting(DriverSpec { session: sid(THREAD), resume: true, ..wants });
        open.reply("initialize", json!({"userAgent": "ccm/0.180.0 (Mac OS 27; arm64)"}));
        open.reply("model/list", models());
        open.reply("thread/resume", json!({"thread": {"id": THREAD, "path": ROLLOUT}, "model": "stored", "reasoningEffort": level}));
        open.prompt("p1");
        let named = sent(&open.written, "thread/resume")["params"].get("model").cloned();
        let turn = &sent(&open.written, "turn/start")["params"];
        (named, turn["model"].clone(), turn["effort"].clone())
    };
    assert_eq!(resumed(Some("luna"), None, "low"), (Some(json!("luna")), json!("luna"), json!("low")));
    assert_eq!(resumed(Some("luna"), Some("high"), "medium"), (None, json!("luna"), json!("high")));
    assert_eq!(resumed(None, None, "medium"), (None, json!("stored"), json!("medium")));
}

#[test]
fn a_thread_whose_folder_moved_is_resumed_in_the_new_one() {
    let open = Open::new(DriverSpec { session: sid(THREAD), resume: true, moved: true, cwd: "/moved".into(), ..spec() });
    assert_eq!(sent(&open.written, "thread/resume")["params"]["cwd"], json!("/moved"));
}

#[test]
fn a_prompt_sent_before_the_thread_opens_goes_once_it_and_the_models_are_in() {
    let mut t = Translator::new(spec());
    let mut written = lines(&t.start());
    let out =
        t.input(DriverInput::Prompt { prompt: PromptId("early".into()), text: "hi".into(), images: Vec::new(), place: Placement::Turn }, 0);
    assert!(out.unwrap_or_else(|e| panic!("{e}")).lines.is_empty(), "held");
    let init = written[0]["id"].clone();
    written.extend(lines(&t.on_line(&json!({"id": init, "result": {}}).to_string(), 0)));
    // The thread opens before the models are listed: nothing is announced or sent until they are, but its queue.
    let start = sent(&written, "thread/start")["id"].clone();
    let opened = t.on_line(&json!({"id": start, "result": {"thread": {"id": THREAD}, "model": "gpt-6.2-sol"}}).to_string(), 0);
    let asked: Vec<Value> = lines(&opened).into_iter().map(|l| l["method"].clone()).collect();
    assert!(opened.events.is_empty() && asked == [json!("thread/queue/list")], "{opened:?}");
    let list = sent(&written, "model/list")["id"].clone();
    let listed = t.on_line(&json!({"id": list, "result": models()}).to_string(), 0);
    let info = listed.events.iter().find_map(|e| if let ChatEvent::Info { info } = e { Some(info) } else { None });
    assert_eq!(info.map(|i| (i.models.len(), i.session.clone())), Some((1, Some(sid(THREAD)))), "{listed:?}");
    let turn = lines(&listed).into_iter().find(|l| l["method"] == "turn/start").unwrap_or_else(|| panic!("{listed:?}"));
    assert_eq!(turn["params"]["clientUserMessageId"], json!("early"));
    assert_eq!(turn["params"]["threadId"], json!(THREAD));
}

#[test]
fn a_model_and_effort_chosen_between_turns_ride_the_next_turn_start() {
    let mut open = Open::new(spec());
    open.input(DriverInput::SetModel { model: Some("gpt-6.2-astra".into()) });
    open.input(DriverInput::SetEffort { effort: Some("ultra".into()) });
    let settings: Vec<_> = open.events.iter().filter_map(|e| if let ChatEvent::Settings(a) = e { Some(a.clone()) } else { None }).collect();
    assert_eq!(settings.last().map(|a| (a.model.clone(), a.effort.clone())), Some((Some("gpt-6.2-astra".into()), Some("ultra".into()))));
    open.prompt("p1");
    let turn = sent(&open.written, "turn/start");
    assert_eq!((&turn["params"]["model"], &turn["params"]["effort"]), (&json!("gpt-6.2-astra"), &json!("ultra")));
}

#[test]
fn a_stop_before_codex_names_the_turn_goes_once_it_does() {
    let mut open = Open::new(spec());
    open.prompt("p1");
    open.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    assert!(!open.written.iter().any(|l| l["method"] == "turn/interrupt"), "no turn id yet");
    open.reply("turn/start", json!({"turn": {"id": TURN}}));
    assert_eq!(sent(&open.written, "turn/interrupt")["params"], json!({"threadId": THREAD, "turnId": TURN}));
    open.take();
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "interrupted", "error": null}}));
    let ended = open
        .events
        .iter()
        .find_map(|e| if let ChatEvent::TurnEnded { ok, interrupted, .. } = e { Some((*ok, *interrupted)) } else { None });
    assert_eq!(ended, Some((true, true)));
}

#[test]
fn a_refused_turn_start_fails_once_and_hands_its_prompt_to_the_notice() {
    let mut open = Open::new(spec());
    open.prompt("p1");
    open.refuse("turn/start", "thread not found");
    let failures = open.failures();
    assert_eq!(failures.len(), 1);
    assert_eq!((failures[0].message.as_str(), failures[0].texts.as_slice()), ("thread not found", ["p1 text".to_owned()].as_slice()));
    assert!(open.events.contains(&ChatEvent::Prompt { prompt: PromptId("p1".into()), stage: PromptStage::Cancelled }));
    assert!(!open.t.in_turn());
}

#[test]
fn a_failure_reads_its_kind_from_a_string_or_an_object_and_is_reported_once() {
    for (info, kind, status) in [
        (json!("usageLimitExceeded"), "rate_limit", None),
        (json!("sessionBudgetExceeded"), "rate_limit", None),
        (json!("apiKeySpendLimitExceeded"), "rate_limit", None),
        (json!("flexUnavailable"), "overloaded", None),
        (json!("policyCapacityUnavailable"), "overloaded", None),
        (json!({"httpConnectionFailed": {"httpStatusCode": 502}}), "server_error", Some(502)),
        (json!({"somethingNew": {}}), "somethingNew", None),
        (json!("brandNewVariant"), "brandNewVariant", None),
    ] {
        let mut open = Open::new(spec());
        open.running();
        let error = json!({"message": "it broke", "codexErrorInfo": info});
        open.hear("error", json!({"threadId": THREAD, "turnId": TURN, "willRetry": false, "error": error}));
        open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "failed", "error": error}}));
        let failures = open.failures();
        assert_eq!(failures.len(), 1, "{info}");
        assert_eq!((failures[0].kind.as_str(), failures[0].status, failures[0].message.as_str()), (kind, status, "it broke"), "{info}");
    }
}

#[test]
fn a_failure_said_only_on_completion_is_reported_and_a_retried_error_is_not() {
    let mut open = Open::new(spec());
    open.running();
    open.hear("error", json!({"threadId": THREAD, "turnId": TURN, "willRetry": true, "error": {"message": "overloaded", "codexErrorInfo": "serverOverloaded"}}));
    assert!(open.failures().is_empty());
    let retrying =
        open.events.iter().rev().find_map(|e| if let ChatEvent::Activity { activity } = e { Some(activity.clone()) } else { None });
    assert_eq!(retrying.map(|a| (a.label, a.retry_cause)), Some((Some("retrying".into()), Some("server".into()))));
    assert!(open.t.in_turn(), "a retried error keeps the turn running");
    let error = json!({"message": "unauthorized", "codexErrorInfo": "unauthorized"});
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "failed", "error": error}}));
    let failures = open.failures();
    assert_eq!(failures.iter().map(|f| f.kind.as_str()).collect::<Vec<_>>(), ["authentication_failed"]);
}

#[test]
fn a_reasoning_summary_streams_its_parts_on_lines_of_their_own_and_its_snapshot_adds_nothing() {
    let mut open = Open::new(spec());
    open.running();
    open.take();
    let d = |i: i64, delta: &str| json!({"threadId": THREAD, "turnId": TURN, "itemId": "rs_1", "summaryIndex": i, "delta": delta});
    open.hear("item/started", json!({"threadId": THREAD, "turnId": TURN, "item": {"type": "reasoning", "id": "rs_1", "summary": []}}));
    open.hear("item/reasoning/summaryTextDelta", d(0, "First"));
    open.hear("item/reasoning/summaryPartAdded", json!({"threadId": THREAD, "turnId": TURN, "itemId": "rs_1", "summaryIndex": 1}));
    open.hear("item/reasoning/summaryTextDelta", d(1, "Second"));
    open.hear(
        "item/completed",
        json!({"threadId": THREAD, "turnId": TURN, "item": {"type": "reasoning", "id": "rs_1", "summary": ["First", "Second"]}}),
    );
    let thinking = open.events.iter().any(|e| matches!(e, ChatEvent::BlockStart { block: BlockKind::Thinking, .. }));
    let text: String =
        open.events.iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text.as_str()) } else { None }).collect();
    assert!(thinking);
    assert_eq!(text, "First\nSecond");
    assert!(open.events.iter().any(|e| matches!(e, ChatEvent::Settled { uuid, .. } if uuid == "rs_1")));
}

#[test]
fn a_spawn_prompt_supplied_at_completion_fills_only_its_own_live_call() {
    let mut open = Open::new(spec());
    open.running();
    let spawn = |id: &str, prompt: Option<&str>| {
        let item = json!({"type": "collabAgentToolCall", "id": id, "tool": "spawnAgent", "prompt": prompt});
        json!({"threadId": THREAD, "turnId": TURN, "item": item})
    };
    open.hear("item/started", spawn("one", None));
    open.hear("item/started", spawn("two", Some("Second")));
    assert_eq!(super::replay::fold(&open.events).blocks().len(), 2, "both calls are visible while the first waits for its input");
    open.hear("item/completed", spawn("two", None));
    open.hear("item/completed", spawn("one", Some("First")));
    open.hear("item/completed", spawn("three", Some("gAAAA")));
    let live = super::replay::fold(&open.events);
    let [one, two, three] = live.blocks() else { panic!("one block per spawn") };
    for (block, id, input) in
        [(one, "one", json!({"prompt": "First"})), (two, "two", json!({"prompt": "Second"})), (three, "three", json!({}))]
    {
        assert_eq!(block.tool_id.as_deref(), Some(id));
        assert_eq!(block.uuid.as_deref(), Some(id));
        assert!(block.done);
        assert_eq!(serde_json::from_str::<Value>(&block.text).unwrap(), input);
    }
}

#[test]
fn a_reply_seen_only_complete_streams_whole_and_an_empty_reasoning_draws_nothing() {
    let mut open = Open::new(spec());
    open.running();
    open.take();
    open.hear("item/completed", json!({"threadId": THREAD, "turnId": TURN, "item": {"type": "reasoning", "id": "rs_0", "summary": []}}));
    let reply = json!({"type": "agentMessage", "id": "msg_1", "text": "All done.", "phase": "final_answer"});
    open.hear("item/agentMessage/delta", json!({"threadId": THREAD, "turnId": TURN, "itemId": "msg_1", "delta": "All "}));
    open.hear("item/completed", json!({"threadId": THREAD, "turnId": TURN, "item": reply}));
    let starts = open.events.iter().filter(|e| matches!(e, ChatEvent::BlockStart { .. })).count();
    let text: String =
        open.events.iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text.as_str()) } else { None }).collect();
    assert_eq!((starts, text.as_str()), (1, "All done."), "{:?}", open.events);
    let settled: Vec<&str> =
        open.events.iter().filter_map(|e| if let ChatEvent::Settled { uuid, .. } = e { Some(uuid.as_str()) } else { None }).collect();
    assert_eq!(settled, ["msg_1"]);
}

#[test]
fn a_request_the_client_does_not_serve_is_refused_by_its_id() {
    let mut open = Open::new(spec());
    let out = open.t.on_line(&json!({"id": 0, "method": "item/tool/call", "params": {}}).to_string(), 0);
    assert_eq!(lines(&out).first().map(|l| (l["id"].clone(), l["error"]["code"].clone())), Some((json!(0), json!(-32601))));
}

#[test]
fn a_stop_codex_refused_can_be_asked_again() {
    let mut open = Open::new(spec());
    open.running();
    open.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    open.refuse("turn/interrupt", "turn not found");
    assert!(open.events.iter().any(|e| matches!(e, ChatEvent::Refused { what, .. } if what == "stop")));
    open.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    let asked = open.written.iter().filter(|l| l["method"] == "turn/interrupt").count();
    assert_eq!(asked, 2, "the second Stop asks again: {:?}", open.written);
}

#[test]
fn a_model_list_that_fails_on_a_later_page_reports_no_models() {
    let mut open = Open { t: Translator::new(spec()), written: Vec::new(), events: Vec::new(), titles: Vec::new() };
    let first = open.t.start();
    open.keep(first);
    open.reply("initialize", json!({"userAgent": "ccm/0.175.0 (Mac OS 27; arm64)"}));
    let mut page = models();
    page["nextCursor"] = json!("page-2");
    open.reply("model/list", page);
    assert_eq!(sent(&open.written, "model/list")["params"], json!({"cursor": "page-2"}));
    open.refuse("model/list", "the catalog is unavailable");
    open.reply("thread/start", json!({"thread": {"id": THREAD}, "model": "gpt-6.2-sol", "reasoningEffort": "low"}));
    let info = open.events.iter().find_map(|e| if let ChatEvent::Info { info } = e { Some(info) } else { None });
    let info = info.unwrap_or_else(|| panic!("the thread is announced: {:?}", open.events));
    assert!(info.models.is_empty(), "a partial list would replace the cached catalog: {:?}", info.models);
}

#[test]
fn command_results_replace_deltas_by_id_even_in_reverse_completion_order() {
    let mut open = Open::new(spec());
    open.running();
    open.take();
    let item = |id: &str, text: Value, code: i32| {
        json!({"threadId":THREAD,"turnId":TURN,"item":{
        "type":"commandExecution","id":id,"command":"ls","aggregatedOutput":text,"exitCode":code}})
    };
    let mut live = ccm_domain::machines::host::LiveTurn::new();
    for id in ["one", "two"] {
        open.hear("item/started", item(id, Value::Null, 0));
        open.hear("item/commandExecution/outputDelta", json!({"threadId":THREAD,"turnId":TURN,"itemId":id,"delta":id}));
    }
    for event in open.take() {
        live.apply(&event);
    }
    let results = |live: &ccm_domain::machines::host::LiveTurn| {
        live.blocks().iter().filter_map(|b| b.result.as_ref()).map(|r| (r.text.clone(), r.is_error)).collect::<Vec<_>>()
    };
    assert_eq!(results(&live), [("one".into(), false), ("two".into(), false)]);
    open.hear("item/completed", item("two", Value::Null, 1));
    open.hear("item/completed", item("one", json!("one!"), 0));
    open.hear("item/completed", item("one", json!("duplicate"), 0));
    open.hear("item/commandExecution/outputDelta", json!({"threadId":THREAD,"turnId":TURN,"itemId":"one","delta":"late"}));
    open.hear("item/completed", item("empty", json!(""), 0));
    for event in open.take() {
        live.apply(&event);
    }
    assert_eq!(results(&live), [("one!".into(), false), ("two".into(), true), ("Exit code 0 · no output".into(), false)]);
}

#[test]
fn completed_tools_carry_their_payload_and_keep_secret_answers_private() {
    let mut open = Open::new(spec());
    open.running();
    open.take();
    for item in [
        json!({"type":"mcpToolCall","id":"m","result":{"structuredContent":{"count":3}}}),
        json!({"type":"mcpToolCall","id":"err","error":{"message":"offline"}}),
        json!({"type":"webSearch","id":"w","results":[{"title":"Book","url":"example","snippet":"page"}]}),
        json!({"type":"dynamicToolCall","id":"d","tool":"read","contentItems":[{"type":"inputText","text":"hello"}]}),
        json!({"type":"dynamicToolCall","id":"s","tool":"ask","arguments":{"questions":[{"isSecret":true}]},"contentItems":[{"type":"inputText","text":"hidden"}]}),
    ] {
        open.hear("item/completed", json!({"threadId":THREAD,"turnId":TURN,"item":item}));
    }
    let results = open
        .events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::ToolOutput { result } => Some((result.text.as_str(), result.is_error)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        results,
        [(r#"{"count":3}"#, false), ("offline", true), ("Book\nexample\npage", false), ("hello", false), ("[redacted]", false)]
    );
}

#[test]
fn web_calls_replace_the_empty_start_with_the_completed_action_in_place() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../crates/core/testdata/codex/web.json"))).unwrap();
    let mut open = Open::new(spec());
    open.running();
    let mut live = ccm_domain::machines::host::LiveTurn::new();
    for i in 0..cases.len() {
        open.hear(
            "item/started",
            json!({"threadId":THREAD,"turnId":TURN,"item":{
                "type":"webSearch","id":i.to_string(),"query":"","action":null,"results":null
            }}),
        );
    }
    for event in open.take() {
        live.apply(&event);
    }
    assert_eq!(live.blocks().len(), cases.len());
    for (i, case) in cases.iter().enumerate().rev() {
        let mut item = case["item"].clone();
        item["id"] = json!(i.to_string());
        item["type"] = json!("webSearch");
        open.hear("item/completed", json!({"threadId":THREAD,"turnId":TURN,"item":item}));
    }
    for event in open.take() {
        live.apply(&event);
    }
    assert_eq!(live.blocks().len(), cases.len());
    for (block, case) in live.blocks().iter().zip(cases) {
        assert!(block.done);
        assert_eq!(ccm_core::store::tool_summary("web__run", &block.text), case["summary"]);
        assert_eq!(serde_json::from_str::<Value>(&block.text).unwrap(), case["input"]);
        assert_eq!(block.result.as_ref().unwrap().text, case["output"]);
    }
}

#[test]
fn image_generation_updates_its_input_on_completion_and_surfaces_inline_and_failed_results() {
    let mut open = Open::new(spec());
    open.running();
    let mut live = ccm_domain::machines::host::LiveTurn::new();
    let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    open.hear(
        "item/started",
        json!({"threadId":THREAD,"turnId":TURN,"item":{
            "type":"imageGeneration","id":"ig1","status":"in_progress","revisedPrompt":null,"savedPath":null,"result":""
        }}),
    );
    open.hear(
        "item/completed",
        json!({"threadId":THREAD,"turnId":TURN,"item":{
            "type":"imageGeneration","id":"ig1","status":"completed",
            "revisedPrompt":"a painted lighthouse","savedPath":null,"result":png_b64
        }}),
    );
    open.hear(
        "item/completed",
        json!({"threadId":THREAD,"turnId":TURN,"item":{
            "type":"imageGeneration","id":"ig2","status":"failed",
            "revisedPrompt":"quota test","savedPath":null,"result":"",
            "failure":{"type":"usageLimitExceeded","limitId":"images","resetsAt":null}
        }}),
    );
    for event in open.take() {
        live.apply(&event);
    }
    assert_eq!(live.blocks().len(), 2);
    let ok = &live.blocks()[0];
    assert!(ok.done);
    assert_eq!(ccm_core::store::tool_summary("image_generation", &ok.text), "a painted lighthouse");
    let ok_res = ok.result.as_ref().unwrap();
    assert!(!ok_res.is_error);
    assert_eq!(ok_res.images.len(), 1);
    assert_eq!((ok_res.images[0].media_type.as_str(), ok_res.images[0].base64.as_str()), ("image/png", png_b64));
    let fail = &live.blocks()[1];
    let fail_res = fail.result.as_ref().unwrap();
    assert!(fail_res.is_error);
    assert_eq!(fail_res.text, "Image generation usage limit exceeded");
}

#[test]
fn fast_mode_updates_thread_settings_rides_turn_start_and_clears_on_unsupported_model() {
    let mut s = spec();
    s.fast = Some(true);
    let mut open = Open { t: Translator::new(s), written: Vec::new(), events: Vec::new(), titles: Vec::new() };
    let first = open.t.start();
    open.keep(first);
    open.reply("initialize", json!({"userAgent": "ccm/0.179.0"}));
    assert_eq!(sent(&open.written, "thread/start")["params"]["serviceTier"], "priority");
    open.reply(
        "model/list",
        json!({"data": [
            {
                "id": "gpt-6.3-astra",
                "displayName": "GPT-6.3-Astra",
                "isDefault": true,
                "defaultReasoningEffort": "medium",
                "supportedReasoningEfforts": [{"reasoningEffort": "medium"}],
                "serviceTiers": [{"id": "priority", "name": "Fast", "description": "2x speed, increased usage"}],
                "defaultServiceTier": "priority"
            },
            {
                "id": "gpt-plain",
                "displayName": "GPT-Plain",
                "defaultReasoningEffort": "low",
                "supportedReasoningEfforts": [{"reasoningEffort": "low"}]
            }
        ], "nextCursor": null}),
    );
    open.reply(
        "thread/start",
        json!({"thread": {"id": THREAD}, "model": "gpt-6.3-astra", "reasoningEffort": "medium", "serviceTier": "priority"}),
    );
    let initial =
        open.take().into_iter().find_map(|e| if let ChatEvent::Settings(a) = e { Some(a) } else { None }).expect("initial settings");
    assert_eq!(initial.fast, Some(true));

    open.written.clear();
    open.prompt("p1");
    assert_eq!(sent(&open.written, "turn/start")["params"]["serviceTier"], "priority");
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));

    open.written.clear();
    open.input(DriverInput::SetFast { on: false });
    // `null` would leave the thread on the model's own default tier, which is Fast here.
    assert_eq!(sent(&open.written, "thread/settings/update")["params"], json!({"threadId": THREAD, "serviceTier": "default"}));
    let toggled =
        open.take().into_iter().find_map(|e| if let ChatEvent::Settings(a) = e { Some(a) } else { None }).expect("toggled settings");
    assert_eq!(toggled.fast, Some(false));
    // No recording shows how Codex echoes the default tier, so both ways it could must keep Fast off.
    for tier in [json!("default"), Value::Null] {
        open.hear("thread/settings/updated", json!({"threadId": THREAD, "threadSettings": {"serviceTier": tier}}));
        let echoed = open.take().into_iter().find_map(|e| if let ChatEvent::Settings(a) = e { Some(a.fast) } else { None });
        assert!(echoed.is_none_or(|fast| fast == Some(false)), "echoed {tier}: {echoed:?}");
    }

    open.hear("thread/settings/updated", json!({"threadId": THREAD, "threadSettings": {"serviceTier": "priority"}}));
    let notified =
        open.take().into_iter().find_map(|e| if let ChatEvent::Settings(a) = e { Some(a) } else { None }).expect("notified settings");
    assert_eq!(notified.fast, Some(true));

    open.input(DriverInput::SetModel { model: Some("gpt-plain".into()) });
    let plain =
        open.take().into_iter().find_map(|e| if let ChatEvent::Settings(a) = e { Some(a) } else { None }).expect("switched settings");
    assert_eq!(plain.fast, None, "model without priority tier drops Fast");
}
