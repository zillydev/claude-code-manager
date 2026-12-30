//! The translator replaying real `codex app-server` 0.175.0 turns (`tests/fixtures/codex-wire/turn-*.jsonl`, the
//! sandbox scrubbed to `/sandbox`). The recorder's writes become the matching `DriverInput`s and its ids are mapped to
//! the translator's. Each trace's rollout (`turn-*.rollout.jsonl`, as Codex flushed it) is read through the store, so
//! every live block is checked to retire onto exactly the transcript row that draws it.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use ccm_core::codex::Translator;
use ccm_core::driver::{DriverInput, DriverSpec, Placement};
use ccm_core::store::{DiscoverCache, Generating, Roots, Store};
use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard};
use ccm_domain::backend::transcript::Turn;
use ccm_domain::machines::host::{LiveTurn, ViewItem};
use serde_json::{Value, json};

use crate::sid;
use crate::store::{file, rows, temp};

/// The `clientUserMessageId` every recording sent its prompt as.
pub(super) const PROMPT: &str = "11111111-1111-4111-8111-111111111111";

/// Each recorded turn and the thread Codex minted for it. The asks were recorded under the policies that make Codex
/// ask (`on-request` with a read-only or workspace sandbox, plan mode for the question).
pub(super) const TRACES: [(&str, &str); 11] = [
    ("turn-text-0.175.0", "01a25f66-7921-77a2-bc1b-9cc772d6338d"),
    ("turn-tools-0.175.0", "01a25f66-8f8f-7f93-bc33-db7fbe069b26"),
    ("turn-interrupt-0.175.0", "01a25f66-c190-7d70-a5e9-83798f6e4ecd"),
    ("turn-failed-0.175.0", "01a25f66-e048-7670-b7dd-1ccfe2b934f8"),
    ("ask-command-0.175.0", "01a25f75-8395-7cb3-8200-fd713db75f99"),
    ("ask-patch-0.175.0", "01a25f71-efba-7e10-aa50-fce3b745c1a7"),
    ("ask-stop-0.175.0", "01a25f72-1ace-7813-b3ed-e5c7166da76b"),
    ("ask-question-0.175.0", "01a25f72-5376-7562-b17f-584aebacf73f"),
    ("turn-agent-0.175.0", "01a25f75-d227-7af2-926b-beb744399f6e"),
    ("ask-mcp-0.175.0", "01a25f75-32be-7711-876b-9482da13a829"),
    ("ask-async-0.180.0", "01a2c807-56ca-74f1-9aa1-2cac025da388"),
];

/// Each recorded queue and steer trace and its thread: prompts sent mid-turn (`ui` records name the user's inputs).
pub(super) const QUEUE_TRACES: [(&str, &str); 5] = [
    ("queue-drain-0.175.0", "01a25f8e-ca50-72c2-be3c-1f46ed00deba"),
    ("queue-withdraw-0.175.0", "01a25f91-9fd4-78b1-baf4-3191907b18b1"),
    ("queue-steer-0.175.0", "01a25f8e-ca50-7462-ae75-36ba8fb972d4"),
    ("queue-stale-0.175.0", "01a25f8e-ca50-7fa1-aa9a-7699e70cfec3"),
    ("queue-stop-0.175.0", "01a25f8e-ca50-7251-a3ac-84627b594926"),
];

/// The prompts a trace's `ui` records send, in order.
pub(super) fn sent_prompts(name: &str) -> Vec<(PromptId, String)> {
    let prompts = fixture(name).into_iter().filter(|r| r["dir"] == "ui" && matches!(r["input"].as_str(), Some("prompt" | "steer")));
    prompts
        .map(|r| (PromptId(r["prompt"].as_str().unwrap_or_default().to_owned()), r["text"].as_str().unwrap_or_default().to_owned()))
        .collect()
}

/// The client requests a trace's recorder wrote, in order.
pub(super) fn recorded_methods(name: &str) -> Vec<String> {
    let out = fixture(name).into_iter().filter(|r| r["dir"] == "out");
    out.filter_map(|r| r["msg"]["method"].as_str().map(str::to_owned)).collect()
}

pub(super) fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex-wire").join(name)
}

pub(super) fn fixture(name: &str) -> Vec<Value> {
    let path = fixture_path(&format!("{name}.jsonl"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
}

/// A new session's spec, as the host starts one before Codex names its thread.
pub(super) fn spec() -> DriverSpec {
    DriverSpec {
        session: sid("minted-by-the-client"),
        cwd: PathBuf::from("/sandbox/workspace"),
        moved: false,
        resume: false,
        program: PathBuf::from("codex"),
        program_args: Vec::new(),
        env: Vec::new(),
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: None,
        fast: None,
        title: None,
        permissions: ccm_core::driver::Permissions { auto_approve: true, sandbox: true },
        start_service: false,
        returned: Vec::new(),
    }
}

/// Every event the translator reported, and every line it wrote.
pub(super) struct Replayed {
    pub(super) events: Vec<ChatEvent>,
    pub(super) written: Vec<Value>,
}

impl Replayed {
    pub(super) fn written(&self, method: &str) -> Vec<&Value> {
        self.written.iter().filter(|l| l["method"] == method).collect()
    }
}

pub(super) fn replay(name: &str) -> Replayed {
    let mut t = Translator::new(spec());
    let mut replayed = Replayed { events: Vec::new(), written: Vec::new() };
    let mut recorded: HashMap<u64, String> = HashMap::new();
    let mut ours: HashMap<String, VecDeque<u64>> = HashMap::new();
    let keep = |replayed: &mut Replayed, out: ccm_core::codex::translate::Output, ours: &mut HashMap<String, VecDeque<u64>>| {
        for line in &out.lines {
            let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}"));
            if let (Some(method), Some(id)) = (v["method"].as_str(), v["id"].as_u64()) {
                ours.entry(method.to_owned()).or_default().push_back(id);
            }
            replayed.written.push(v);
        }
        replayed.events.extend(out.events);
    };
    let first = t.start();
    keep(&mut replayed, first, &mut ours);
    let records = fixture(name);
    // A trace with `ui` records names the user's inputs itself; in one without, the recorder's lines stand for them.
    let driven = records.iter().any(|r| r["dir"] == "ui");
    for record in records {
        if record["dir"] == "ui" {
            let out = t.input(ui_input(&record), 0).unwrap_or_else(|e| panic!("{e}"));
            keep(&mut replayed, out, &mut ours);
            continue;
        }
        let mut msg = record["msg"].clone();
        if record["dir"] == "out" && driven {
            if let (Some(method), Some(id)) = (msg["method"].as_str(), msg["id"].as_u64()) {
                recorded.insert(id, method.to_owned());
            }
            continue;
        }
        if record["dir"] == "out" {
            if let (Some(method), Some(id)) = (msg["method"].as_str(), msg["id"].as_u64()) {
                recorded.insert(id, method.to_owned());
            }
            let input = match msg["method"].as_str() {
                // The recorder's reply to a request of Codex's is the window's answer to its card; a `cancel` is the
                // Stop's, which the `turn/interrupt` after it replays.
                None if msg.get("result").is_some() && msg["result"]["decision"] != "cancel" => {
                    let card = asked(&replayed.events, &msg["id"]);
                    Some(DriverInput::Answer { answer: answer_of(&card, &msg["result"]), card })
                }
                Some("turn/start") => {
                    let text = msg["params"]["input"][0]["text"].as_str().unwrap_or_default().to_owned();
                    Some(DriverInput::Prompt { prompt: PromptId(PROMPT.into()), text, images: Vec::new(), place: Placement::Turn })
                }
                Some("turn/steer") => {
                    let text = msg["params"]["input"][0]["text"].as_str().unwrap_or_default().to_owned();
                    let prompt = PromptId(msg["params"]["clientUserMessageId"].as_str().unwrap_or_default().to_owned());
                    Some(DriverInput::Prompt { prompt, text, images: Vec::new(), place: Placement::Steer })
                }
                Some("turn/interrupt") => Some(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }),
                _ => None,
            };
            if let Some(input) = input {
                let out = t.input(input, 0).unwrap_or_else(|e| panic!("{e}"));
                keep(&mut replayed, out, &mut ours);
            }
            continue;
        }
        if msg.get("method").is_none()
            && let Some(id) = msg["id"].as_u64()
        {
            let method = recorded.get(&id).unwrap_or_else(|| panic!("a reply to no recorded request: {msg}"));
            let mine = ours.get_mut(method).and_then(VecDeque::pop_front).unwrap_or_else(|| panic!("the translator never sent {method}"));
            msg["id"] = json!(mine);
        }
        let out = t.on_line(&msg.to_string(), 0);
        keep(&mut replayed, out, &mut ours);
    }
    replayed
}

/// The input a `ui` record names: a prompt (a turn, or a queue row while one runs), a steer (⌘Enter), a withdraw or a
/// Stop.
fn ui_input(record: &Value) -> DriverInput {
    let prompt = PromptId(record["prompt"].as_str().unwrap_or_default().to_owned());
    match record["input"].as_str() {
        Some("prompt") => {
            let text = record["text"].as_str().unwrap_or_default().to_owned();
            DriverInput::Prompt { prompt, text, images: Vec::new(), place: Placement::Turn }
        }
        Some("steer") => {
            let text = record["text"].as_str().unwrap_or_default().to_owned();
            DriverInput::Prompt { prompt, text, images: Vec::new(), place: Placement::Steer }
        }
        Some("withdraw") => DriverInput::Withdraw { prompt },
        Some("stop") => DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false },
        other => panic!("no ui input {other:?}"),
    }
}

/// The card the translator made of Codex's request `id`.
fn asked(events: &[ChatEvent], id: &Value) -> RequestCard {
    let id = ccm_core::codex::rpc::id_text(id);
    let card = events.iter().rev().find_map(|e| if let ChatEvent::Request { card } = e { (card.id == id).then_some(card) } else { None });
    card.cloned().unwrap_or_else(|| panic!("no card for request {id}"))
}

/// The answer a recorded reply gives `card`: a decision or an elicitation's action picks that option; each question's
/// answers are its options' labels, and any other text is typed.
fn answer_of(card: &RequestCard, result: &Value) -> RequestAnswer {
    if let Some(option) = result["decision"].as_str().or_else(|| result["action"].as_str()) {
        return RequestAnswer::Permit { option: option.to_owned(), reason: None };
    }
    let RequestBody::Questions { questions } = &card.body else { panic!("answers to a permission: {result}") };
    let answers = result["answers"].as_object().into_iter().flatten().map(|(key, said)| {
        let labels: Vec<&str> = said["answers"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let options = questions.iter().find(|q| &q.key == key).map(|q| q.options.as_slice()).unwrap_or_default();
        let (chosen, typed): (Vec<&str>, Vec<&str>) = labels.into_iter().partition(|l| options.iter().any(|o| o.value == *l));
        let typed = (!typed.is_empty()).then(|| typed.join(", "));
        (key.clone(), Answer { chosen: chosen.into_iter().map(str::to_owned).collect(), typed })
    });
    RequestAnswer::Answers { answers: answers.collect() }
}

/// `name`'s rollout, cut after its first `lines` lines (all of them for `None`), as the store draws it from a
/// `CODEX_HOME` of its own.
pub(super) fn transcript(name: &str, thread: &str, lines: Option<usize>) -> Vec<Turn> {
    let (_tmp, dir) = temp();
    let day = dir.join("codex/sessions/2026/12/10");
    std::fs::create_dir_all(&day).unwrap_or_else(|e| panic!("{e}"));
    let whole = std::fs::read_to_string(fixture_path(&format!("{name}.rollout.jsonl"))).unwrap_or_else(|e| panic!("{e}"));
    let kept: Vec<&str> = whole.lines().take(lines.unwrap_or(usize::MAX)).collect();
    std::fs::write(day.join(format!("rollout-2026-12-10T09-48-00-{thread}.jsonl")), kept.join("\n") + "\n")
        .unwrap_or_else(|e| panic!("{e}"));
    let store = Store::new(Roots { codex: Some(dir.join("codex")), ..Roots::default() }, DiscoverCache::in_memory());
    let listed = rows(&store);
    let opened = store.open(&file(&listed, thread), None, Generating::Draw).unwrap_or_else(|e| panic!("open {thread}: {e}"));
    opened.transcript.turns
}

/// The window's fold after this window sent the recorded prompt and heard every event.
pub(super) fn fold(events: &[ChatEvent]) -> LiveTurn {
    let mut live = LiveTurn::new();
    live.sent(PromptId(PROMPT.into()), "the prompt".into(), Vec::new(), false);
    for event in events {
        live.apply(event);
    }
    live
}

pub(super) fn settled_ids(events: &[ChatEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Settled { uuid, .. } | ChatEvent::PromptSettled { uuid, .. } => Some(uuid.clone()),
            _ => None,
        })
        .collect()
}

/// The live items `view` still draws under `turns`.
pub(super) fn leftover<'a>(view: &'a [ViewItem<'a>]) -> Vec<&'a ViewItem<'a>> {
    view.iter().filter(|i| !matches!(i, ViewItem::Turn(_))).collect()
}

#[test]
fn a_new_thread_takes_codex_s_id_and_a_reply_streams_once_and_settles_on_its_item() {
    let run = replay("turn-text-0.175.0");
    let (_, thread) = TRACES[0];
    let info = run.events.iter().find_map(|e| if let ChatEvent::Info { info } = e { Some(info) } else { None });
    assert_eq!(info.and_then(|i| i.session.as_ref()).map(|s| s.as_str()), Some(thread), "rekeyed to the thread Codex minted");
    let start = run.written("thread/start");
    assert_eq!(start.len(), 1);
    assert_eq!(
        (&start[0]["params"]["approvalPolicy"], &start[0]["params"]["sandbox"], &start[0]["params"]["approvalsReviewer"]),
        (&json!("never"), &json!("workspace-write"), &json!("user"))
    );
    let turn = run.written("turn/start");
    assert_eq!(turn[0]["params"]["clientUserMessageId"], json!(PROMPT));
    assert_eq!((&turn[0]["params"]["model"], &turn[0]["params"]["effort"]), (&json!("gpt-6.2-sol"), &json!("low")));
    let text: String =
        run.events.iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text.as_str()) } else { None }).collect();
    let ended = run.events.iter().find_map(|e| {
        if let ChatEvent::TurnEnded { ok, interrupted, text, .. } = e { Some((*ok, *interrupted, text.clone())) } else { None }
    });
    assert_eq!(ended, Some((true, false, Some(text.clone()))), "the deltas are the answer, once");
    let stages: Vec<PromptStage> =
        run.events.iter().filter_map(|e| if let ChatEvent::Prompt { stage, .. } = e { Some(*stage) } else { None }).collect();
    assert_eq!(stages, [PromptStage::Started, PromptStage::Completed]);
    assert_eq!(run.events.iter().filter(|e| matches!(e, ChatEvent::Failure { .. })).count(), 0);
}

#[test]
fn a_tool_turn_draws_each_call_as_the_rollout_does_and_each_call_finishes() {
    let run = replay("turn-tools-0.175.0");
    let blocks: Vec<(String, String)> = run
        .events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::BlockStart { tool_name: Some(name), .. } => Some(name.clone()),
            ChatEvent::BlockStart { block, .. } => Some(format!("{block:?}")),
            _ => None,
        })
        .zip(run.events.iter().filter_map(|e| if let ChatEvent::BlockStart { index, .. } = e { Some(index.to_string()) } else { None }))
        .collect();
    let names: Vec<&str> = blocks.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["Text", "exec_command", "exec_command", "apply_patch", "exec_command", "Text"]);
    let inputs: Vec<Value> = run
        .events
        .windows(2)
        .filter_map(|w| match w {
            [ChatEvent::BlockStart { tool_name: Some(_), .. }, ChatEvent::Delta { text, .. }] => serde_json::from_str(text).ok(),
            _ => None,
        })
        .collect();
    assert_eq!(inputs[0], json!({"cmd": "ls", "cwd": "/sandbox/workspace"}));
    assert_eq!(inputs[1], json!({"cmd": "cat notes.txt", "cwd": "/sandbox/workspace"}));
    assert_eq!(inputs[2]["path"], json!("/sandbox/workspace/notes.txt"));
    assert_eq!(inputs[2]["kind"], json!("update"));
    let done = run.events.iter().filter(|e| matches!(e, ChatEvent::ToolDone { is_error: false, .. })).count();
    assert_eq!(done, 4);
}

/// Each live call draws as its settled row will: the same name and heading, under the same tool id.
#[test]
fn a_live_call_heads_as_its_settled_row_does() {
    let (name, thread) = TRACES[1];
    let run = replay(name);
    let settled: Vec<(String, String, String)> = transcript(name, thread, None)
        .iter()
        .flat_map(|t| match &t.kind {
            ccm_domain::backend::transcript::TurnKind::Assistant { blocks, .. } => blocks.clone(),
            _ => Vec::new(),
        })
        .filter_map(|b| match b {
            ccm_domain::backend::transcript::Block::ToolCall { id, name, summary, .. } => Some((id, name, summary)),
            _ => None,
        })
        .collect();
    let live: Vec<(String, String, String)> = run
        .events
        .windows(2)
        .filter_map(|w| match w {
            [ChatEvent::BlockStart { tool_name: Some(name), tool_id: Some(id), .. }, ChatEvent::Delta { text, .. }] => {
                Some((id.clone(), name.clone(), ccm_core::store::tool_summary(name, text)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(live.len(), 4);
    assert_eq!(live, settled);
}

#[test]
fn every_live_block_settles_on_a_row_its_rollout_draws_and_none_is_left_or_drawn_twice() {
    for (name, thread) in TRACES {
        let run = replay(name);
        let turns = transcript(name, thread, None);
        let held: Vec<&str> =
            turns.iter().flat_map(|t| std::iter::once(t.uuid.as_str()).chain(t.uuids.iter().map(String::as_str))).collect();
        for id in settled_ids(&run.events) {
            assert!(held.contains(&id.as_str()), "{name}: {id} settles on nothing the transcript holds ({held:?})");
        }
        // While the turn still runs, only the ids the blocks settled on retire them; a reply a Stop cut never reaches
        // the rollout and draws live until the turn ends.
        let running = run.events.iter().position(|e| matches!(e, ChatEvent::TurnEnded { .. })).unwrap_or(run.events.len());
        let live = fold(&run.events[..running]);
        let view = live.view(&turns);
        let left: Vec<_> = leftover(&view)
            .into_iter()
            .filter(
                |i| !matches!(i, ViewItem::Reply { blocks, .. } if name.contains("interrupt") && blocks.iter().all(|b| b.uuid.is_none())),
            )
            .collect();
        assert!(left.is_empty(), "{name}: drawn live and settled mid-turn: {left:?}");
        let live = fold(&run.events);
        let view = live.view(&turns);
        assert!(leftover(&view).is_empty(), "{name}: drawn live and settled: {:?}", leftover(&view));
    }
}

/// The turn has ended but its rollout lags: what the rollout holds retires, and the rest still draws live.
#[test]
fn a_rollout_holding_the_turn_s_first_items_retires_only_those() {
    let (name, thread) = TRACES[1];
    let run = replay(name);
    let whole = std::fs::read_to_string(fixture_path(&format!("{name}.rollout.jsonl"))).unwrap_or_else(|e| panic!("{e}"));
    // Through the commentary's `item_completed`: the prompt and the first reply text are on disk, the calls not yet.
    let first_reply = whole.lines().position(|l| l.contains("\"AgentMessage\"")).unwrap_or_else(|| panic!("an agent message"));
    let turns = transcript(name, thread, Some(first_reply + 1));
    let live = fold(&run.events);
    let view = live.view(&turns);
    let calls: Vec<&str> = leftover(&view)
        .iter()
        .flat_map(|i| match i {
            ViewItem::Reply { blocks, .. } => blocks.iter().filter_map(|b| b.tool_name.as_deref()).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(calls, ["exec_command", "exec_command", "apply_patch", "exec_command"], "the calls stay live: {view:?}");
    assert!(!leftover(&view).iter().any(|i| matches!(i, ViewItem::Prompt(_))), "the prompt retired");
}

#[test]
fn a_stop_interrupts_the_named_turn_and_settles_on_its_completion() {
    let run = replay("turn-interrupt-0.175.0");
    let interrupt = run.written("turn/interrupt");
    let turn =
        run.events.iter().find_map(|e| if let ChatEvent::StreamStart { message_id, .. } = e { Some(message_id.clone()) } else { None });
    assert_eq!(interrupt.len(), 1);
    assert_eq!(turn, interrupt[0]["params"]["turnId"].as_str().map(|t| format!("codex-{t}")));
    let ended =
        run.events.iter().find_map(|e| if let ChatEvent::TurnEnded { ok, interrupted, .. } = e { Some((*ok, *interrupted)) } else { None });
    assert_eq!(ended, Some((true, true)));
    // The reasoning item had no summary to show, and the cut reply never reached the rollout.
    assert!(!run.events.iter().any(|e| matches!(e, ChatEvent::Settled { .. })), "{:?}", run.events);
    assert!(run.events.iter().any(|e| matches!(e, ChatEvent::PromptSettled { .. })), "the prompt is on disk");
}

#[test]
fn a_failed_turn_reports_its_failure_once() {
    let run = replay("turn-failed-0.175.0");
    let failures: Vec<_> =
        run.events.iter().filter_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure) } else { None }).collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(failures[0].kind, "invalid_request");
    assert!(failures[0].message.contains("gpt-nonexistent-9"), "{}", failures[0].message);
    assert_eq!(failures[0].prompts, [PromptId(PROMPT.into())]);
    let ended = run.events.iter().find_map(|e| if let ChatEvent::TurnEnded { ok, .. } = e { Some(*ok) } else { None });
    assert_eq!(ended, Some(false));
}

/// Every reply the recorder gave a request of Codex's, and what the translator wrote for the same card.
fn replies(name: &str, run: &Replayed) -> (Vec<Value>, Vec<Value>) {
    let recorded: Vec<Value> = fixture(name)
        .into_iter()
        .filter(|r| r["dir"] == "out" && r["msg"].get("method").is_none() && r["msg"].get("result").is_some())
        .map(|r| r["msg"].clone())
        .collect();
    let ours: Vec<Value> = run.written.iter().filter(|l| l.get("method").is_none() && l.get("result").is_some()).cloned().collect();
    (recorded, ours)
}

#[test]
fn each_recorded_ask_is_a_card_whose_answer_the_translator_writes_as_the_recorder_did() {
    for name in ["ask-command-0.175.0", "ask-patch-0.175.0", "ask-stop-0.175.0", "ask-question-0.175.0", "ask-mcp-0.175.0"] {
        let run = replay(name);
        let cards = run.events.iter().filter(|e| matches!(e, ChatEvent::Request { .. })).count();
        assert_eq!(cards, 1, "{name}: one card");
        let (recorded, ours) = replies(name, &run);
        assert_eq!(ours, recorded, "{name}: the reply Codex heard");
        assert_eq!(run.events.iter().filter(|e| matches!(e, ChatEvent::Failure { .. })).count(), 0, "{name}");
    }
}

/// Codex asks and works on: the question is one call under the id its rollout settles it on, never also its text, no
/// card parks the turn, and the answer steers it.
#[test]
fn an_async_question_is_one_call_beside_the_work_and_its_answer_steers_the_turn() {
    let run = replay("ask-async-0.180.0");
    let blocks: Vec<&str> = run
        .events
        .iter()
        .filter_map(|e| if let ChatEvent::BlockStart { tool_name, .. } = e { Some(tool_name.as_deref().unwrap_or("text")) } else { None })
        .collect();
    assert_eq!(blocks, ["text", "request_user_input_async", "exec_command", "text"]);
    let input = run.events.windows(2).find_map(|w| match w {
        [ChatEvent::BlockStart { tool_name: Some(name), .. }, ChatEvent::Delta { text, .. }] if name == "request_user_input_async" => {
            serde_json::from_str::<Value>(text).ok()
        }
        _ => None,
    });
    assert_eq!(input, Some(json!({"questions": [{"title": "Which color should the badge be?", "options": ["Blue", "Green"]}]})));
    assert!(!run.events.iter().any(|e| matches!(e, ChatEvent::Request { .. })), "nothing parks the turn");
    assert_eq!(run.events.iter().filter(|e| matches!(e, ChatEvent::AsyncNote { .. })).count(), 1, "`ccm session` still hears of it");
    let steer = run.written("turn/steer");
    assert_eq!(steer.iter().map(|s| &s["params"]["input"][0]["text"]).collect::<Vec<_>>(), [&json!("Green")]);
    let ended = run.events.iter().find_map(|e| if let ChatEvent::TurnEnded { text, .. } = e { text.clone() } else { None });
    assert_eq!(ended.as_deref(), Some("You chose Green."));
}

#[test]
fn a_declined_patch_finishes_as_a_failed_call_and_the_turn_answers_on() {
    let run = replay("ask-patch-0.175.0");
    let done: Vec<bool> =
        run.events.iter().filter_map(|e| if let ChatEvent::ToolDone { is_error, .. } = e { Some(*is_error) } else { None }).collect();
    assert_eq!(done, [false, true], "the read ran, the declined patch did not");
    let ended =
        run.events.iter().find_map(|e| if let ChatEvent::TurnEnded { ok, interrupted, .. } = e { Some((*ok, *interrupted)) } else { None });
    assert_eq!(ended, Some((true, false)));
}

#[test]
fn a_stop_over_an_approval_cancels_it_then_interrupts_and_the_card_leaves() {
    let run = replay("ask-stop-0.175.0");
    let at = |method: &str| run.written.iter().position(|l| l["method"] == method);
    let cancel = run.written.iter().position(|l| l["result"]["decision"] == "cancel");
    assert!(cancel.is_some() && cancel < at("turn/interrupt"), "cancel, then turn/interrupt: {:?}", run.written);
    assert!(run.events.iter().any(|e| matches!(e, ChatEvent::RequestCancelled { request } if request == "0")));
    let ended = run.events.iter().find_map(|e| if let ChatEvent::TurnEnded { interrupted, .. } = e { Some(*interrupted) } else { None });
    assert_eq!(ended, Some(true));
}

/// A live MCP or agent call draws and heads as the row its rollout settles it on, under that row's id.
#[test]
fn a_live_mcp_or_agent_call_is_named_as_its_settled_row() {
    for (name, want) in [("ask-mcp-0.175.0", vec!["mcp__echo__shout"]), ("turn-agent-0.175.0", vec!["spawn_agent", "wait_agent"])] {
        let thread = TRACES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t).unwrap_or_else(|| panic!("{name}"));
        let run = replay(name);
        let live: Vec<(String, String)> = run
            .events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::BlockStart { tool_name: Some(n), tool_id: Some(id), .. } => Some((id.clone(), n.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(live.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), want, "{name}");
        let settled: Vec<(String, String)> = transcript(name, thread, None)
            .iter()
            .flat_map(|t| match &t.kind {
                ccm_domain::backend::transcript::TurnKind::Assistant { blocks, .. } => blocks.clone(),
                _ => Vec::new(),
            })
            .filter_map(|b| match b {
                ccm_domain::backend::transcript::Block::ToolCall { id, name, .. } => Some((id, name)),
                _ => None,
            })
            .filter(|(id, _)| live.iter().any(|(l, _)| l == id))
            .collect();
        assert_eq!(settled, live, "{name}: each live call is a settled row of the same id and name");
    }
}

#[test]
fn a_live_agent_call_is_headed_in_words_and_never_by_its_json() {
    let heads: Vec<(String, String)> = replay("turn-agent-0.175.0")
        .events
        .windows(2)
        .filter_map(|w| match w {
            [ChatEvent::BlockStart { tool_name: Some(name), .. }, ChatEvent::Delta { text, .. }] => {
                Some((name.clone(), ccm_core::store::tool_summary(name, text)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(heads, [("spawn_agent".to_owned(), "pong".to_owned()), ("wait_agent".to_owned(), String::new())]);
    let waits = ccm_core::store::tool_summary("wait_agent", r#"{"targets":"pong","timeout_ms":1000}"#);
    assert_eq!(waits, "targets: pong · timeout_ms: 1000", "as its rollout's transcript heads it");
}

/// Mid-turn, once the rollout holds an MCP or agent call and nothing after it, the call draws once: as its settled row,
/// never also as its live block.
#[test]
fn a_call_the_rollout_already_holds_mid_turn_draws_once() {
    for name in ["ask-mcp-0.175.0", "turn-agent-0.175.0"] {
        let thread = TRACES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t).unwrap_or_else(|| panic!("{name}"));
        let run = replay(name);
        let rollout = std::fs::read_to_string(fixture_path(&format!("{name}.rollout.jsonl"))).unwrap_or_else(|e| panic!("{e}"));
        let calls: Vec<String> = run
            .events
            .iter()
            .filter_map(
                |e| if let ChatEvent::BlockStart { tool_id: Some(id), tool_name: Some(_), .. } = e { Some(id.clone()) } else { None },
            )
            .collect();
        assert!(!calls.is_empty(), "{name}: a call");
        for call in calls {
            let done = run.events.iter().position(|e| matches!(e, ChatEvent::ToolDone { tool_id, .. } if *tool_id == call));
            let done = done.unwrap_or_else(|| panic!("{name}: {call} finishes"));
            // Through the event that settles the call, and the rollout through the last line naming it.
            let through = run.events[done..]
                .iter()
                .position(|e| matches!(e, ChatEvent::Settled { uuid, .. } if *uuid == call))
                .map_or(done, |n| done + n);
            let lines = rollout
                .lines()
                .collect::<Vec<_>>()
                .iter()
                .rposition(|l| l.contains(&call))
                .unwrap_or_else(|| panic!("{name}: {call} on disk"))
                + 1;
            let turns = transcript(name, thread, Some(lines));
            let live = fold(&run.events[..=through]);
            let view = live.view(&turns);
            let twice: Vec<_> = leftover(&view)
                .into_iter()
                .filter(
                    |i| matches!(i, ViewItem::Reply { blocks, .. } if blocks.iter().any(|b| b.tool_id.as_deref() == Some(call.as_str()))),
                )
                .collect();
            assert!(twice.is_empty(), "{name}: {call} draws live while its row is on disk: {twice:?}");
        }
    }
}
