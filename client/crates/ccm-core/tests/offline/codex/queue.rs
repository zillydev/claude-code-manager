//! The translator's queue and steers against scripted `codex app-server` lines: a queued prompt waits on the thread's
//! queue and its drained turn takes it, a withdraw returns it unless Codex already started it, a steer goes straight to
//! the running turn (once it is named) and falls back to the queue where Codex refuses it, a stopped turn starts the
//! queue unless it made way for an Interrupt's prompt, a CLI with no queue says so, a resumed thread drops only the
//! rows naming a prompt the host handed back, and a closing driver takes its rows back off.

use ccm_core::driver::{DriverInput, DriverSpec, Placement};
use ccm_core::line_driver::Wire;
use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage, SendMode};
use ccm_domain::machines::queue::{Capabilities, Queue, QueueEffect, QueueInput};
use serde_json::{Value, json};

use super::replay::spec;
use super::translate::{Open, THREAD, TURN, lines};

const NEXT: &str = "019-next-turn";

fn pid(id: &str) -> PromptId {
    PromptId(id.into())
}

fn staged(id: &str, stage: PromptStage) -> ChatEvent {
    ChatEvent::Prompt { prompt: pid(id), stage }
}

fn last<'a>(open: &'a Open, method: &str) -> &'a Value {
    open.written.iter().rev().find(|l| l["method"] == method).unwrap_or_else(|| panic!("no {method} in {:?}", open.written))
}

fn count(open: &Open, method: &str) -> usize {
    open.written.iter().filter(|l| l["method"] == method).count()
}

/// Answers the `n`-th (from 0) `method` request the translator wrote.
fn reply_nth(open: &mut Open, method: &str, n: usize, result: Value) {
    let id = open.written.iter().filter(|l| l["method"] == method).nth(n).unwrap_or_else(|| panic!("no {method} #{n}"))["id"].clone();
    let out = open.t.on_line(&json!({"id": id, "result": result}).to_string(), 0);
    open.keep(out);
}

fn refuse_with(open: &mut Open, method: &str, code: i64, message: &str, data: Value) {
    let id = last(open, method)["id"].clone();
    let out = open.t.on_line(&json!({"id": id, "error": {"code": code, "message": message, "data": data}}).to_string(), 0);
    open.keep(out);
}

/// `p1`'s turn runs and `ids` wait on the queue, each named by Codex.
fn queued(ids: &[&str]) -> Open {
    let mut open = Open::new(spec());
    open.running();
    for (n, id) in ids.iter().enumerate() {
        open.send(id, Placement::Queue);
        reply_nth(&mut open, "thread/queue/add", n, json!({"queuedSubmission": {"id": format!("sub-{id}"), "clientUserMessageId": id}}));
    }
    open
}

fn user_message(client: &str, turn: &str) -> Value {
    json!({"threadId": THREAD, "turnId": turn, "item": {"type": "userMessage", "id": format!("um-{client}"), "clientId": client}})
}

#[test]
fn a_prompt_sent_mid_turn_waits_on_the_queue_and_the_turn_codex_drains_takes_it() {
    let mut open = queued(&["p2"]);
    let add = last(&open, "thread/queue/add");
    assert_eq!((&add["params"]["clientUserMessageId"], &add["params"]["threadId"]), (&json!("p2"), &json!(THREAD)));
    assert_eq!(add["params"]["input"], json!([{"type": "text", "text": "p2 text"}]));
    assert!(open.events.contains(&staged("p2", PromptStage::Queued)));
    assert_eq!(count(&open, "turn/start"), 1, "only p1 started a turn");

    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));
    open.take();
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": NEXT}}));
    open.hear("item/started", user_message("p2", NEXT));
    assert!(open.events.contains(&staged("p2", PromptStage::Started)), "{:?}", open.events);
    open.hear("item/completed", user_message("p2", NEXT));
    assert!(open.events.iter().any(|e| matches!(e, ChatEvent::PromptSettled { prompt, .. } if prompt == &pid("p2"))));
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": NEXT, "status": "completed"}}));
    assert!(open.events.contains(&staged("p2", PromptStage::Completed)));
}

#[test]
fn a_withdraw_returns_the_row_unless_codex_already_started_it() {
    let mut open = queued(&["p2", "p3"]);
    open.input(DriverInput::Withdraw { prompt: pid("p2") });
    let delete = last(&open, "thread/queue/delete");
    assert_eq!(delete["params"], json!({"threadId": THREAD, "queuedSubmissionId": "sub-p2"}));
    reply_nth(&mut open, "thread/queue/delete", 0, json!({"deleted": true}));
    assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)));

    open.input(DriverInput::Withdraw { prompt: pid("p3") });
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": NEXT}}));
    open.hear("item/started", user_message("p3", NEXT));
    reply_nth(&mut open, "thread/queue/delete", 1, json!({"deleted": false}));
    assert!(open.events.contains(&staged("p3", PromptStage::Started)));
    assert!(!open.events.contains(&staged("p3", PromptStage::Cancelled)), "the drained turn took it");
}

#[test]
fn a_withdraw_before_codex_named_the_row_deletes_it_once_named() {
    let mut open = Open::new(spec());
    open.running();
    open.prompt("p2");
    open.input(DriverInput::Withdraw { prompt: pid("p2") });
    assert_eq!(count(&open, "thread/queue/delete"), 0, "no id to delete yet");
    reply_nth(&mut open, "thread/queue/add", 0, json!({"queuedSubmission": {"id": "sub-p2"}}));
    assert_eq!(last(&open, "thread/queue/delete")["params"]["queuedSubmissionId"], json!("sub-p2"));
    assert!(!open.events.contains(&staged("p2", PromptStage::Queued)));
}

#[test]
fn a_steer_goes_straight_to_the_running_turn_and_is_taken_once_codex_shows_it() {
    let mut open = Open::new(spec());
    open.running();
    open.take();
    open.send("p2", Placement::Steer);
    open.send("p3", Placement::Steer);
    assert_eq!(count(&open, "thread/queue/add") + count(&open, "thread/queue/delete"), 0, "no detour through the queue");
    let steers: Vec<&Value> = open.written.iter().filter(|l| l["method"] == "turn/steer").collect();
    assert_eq!(steers.iter().map(|s| s["params"]["clientUserMessageId"].clone()).collect::<Vec<_>>(), [json!("p2"), json!("p3")]);
    assert_eq!(steers[0]["params"]["expectedTurnId"], json!(TURN));
    assert!(open.events.contains(&staged("p2", PromptStage::Steering)) && open.events.contains(&staged("p3", PromptStage::Steering)));
    reply_nth(&mut open, "turn/steer", 0, json!({"turnId": TURN}));
    reply_nth(&mut open, "turn/steer", 1, json!({"turnId": TURN}));
    assert!(!open.events.contains(&staged("p2", PromptStage::Steered)), "taken once Codex shows it");
    open.hear("item/started", user_message("p2", TURN));
    open.hear("item/started", user_message("p3", TURN));
    assert!(open.events.contains(&staged("p2", PromptStage::Steered)) && open.events.contains(&staged("p3", PromptStage::Steered)));
    open.hear("item/completed", user_message("p3", TURN));
    assert!(open.events.iter().any(|e| matches!(e, ChatEvent::PromptSettled { prompt, .. } if prompt == &pid("p3"))));
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));
    for id in ["p1", "p2", "p3"] {
        assert!(open.events.contains(&staged(id, PromptStage::Completed)), "{id}");
    }
}

#[test]
fn a_steer_codex_cannot_take_waits_on_the_queue_and_a_stale_one_starts_its_turn() {
    let mut open = Open::new(spec());
    open.running();
    open.send("p2", Placement::Steer);
    let busy = json!({"codexErrorInfo": {"activeTurnNotSteerable": {"turnKind": "review"}}});
    refuse_with(&mut open, "turn/steer", -32600, "the active turn cannot be steered", busy);
    assert_eq!(last(&open, "thread/queue/add")["params"]["clientUserMessageId"], json!("p2"), "on the queue instead");
    reply_nth(&mut open, "thread/queue/add", 0, json!({"queuedSubmission": {"id": "sub-p2"}}));
    assert!(open.events.contains(&staged("p2", PromptStage::Queued)), "a normal queued row now");

    open.send("p3", Placement::Steer);
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));
    let at = |wanted: &dyn Fn(&ChatEvent) -> bool| open.events.iter().position(wanted);
    let unanswered = at(&|e| *e == staged("p3", PromptStage::Sending));
    assert!(unanswered.is_some() && unanswered < at(&|e| matches!(e, ChatEvent::TurnEnded { .. })), "p3 is not the ended turn's");
    assert_eq!(at(&|e| *e == staged("p2", PromptStage::Sending)), None, "Codex answered p2");
    refuse_with(&mut open, "turn/steer", -32600, "no active turn to steer", Value::Null);
    let start = last(&open, "turn/start");
    assert_eq!(start["params"]["clientUserMessageId"], json!("p3"), "the turn ended: p3 starts its own");
    assert!(open.events.contains(&staged("p3", PromptStage::Started)));
}

#[test]
fn a_stop_either_side_of_the_turns_end_keeps_an_unanswered_steer_from_starting_one() {
    for (hold_queue, before) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut open = Open::new(spec());
        open.running();
        open.send("p2", Placement::Steer);
        if before {
            open.input(stop(hold_queue));
        }
        open.hear("turn/completed", completed(TURN, "completed"));
        if !before {
            open.input(stop(hold_queue));
        }
        let starts = count(&open, "turn/start");
        refuse_with(&mut open, "turn/steer", -32600, "no active turn to steer", Value::Null);
        assert_eq!(count(&open, "turn/start"), starts, "p2 starts no turn");
        assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)), "p2 goes back to the box");
    }
}

#[test]
fn a_stop_before_the_turn_is_named_gives_its_waiting_steer_back() {
    let mut open = Open::new(spec());
    open.prompt("p1");
    open.send("p2", Placement::Steer);
    open.input(stop(false));
    assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)));
    open.reply("turn/start", json!({"turn": {"id": TURN}}));
    assert_eq!((count(&open, "turn/interrupt"), count(&open, "turn/steer")), (1, 0));
}

#[test]
fn two_steers_unanswered_at_the_turns_end_both_run_the_second_in_the_firsts_turn() {
    let mut open = Open::new(spec());
    refuse_with(&mut open, "thread/queue/list", -32601, "unknown method thread/queue/list", Value::Null);
    open.running();
    open.send("p2", Placement::Steer);
    open.send("p3", Placement::Steer);
    open.hear("turn/completed", completed(TURN, "completed"));
    let first = open.written.iter().find(|l| l["method"] == "turn/steer").unwrap_or_else(|| panic!("no steer"))["id"].clone();
    let out = open.t.on_line(&json!({"id": first, "error": {"code": -32600, "message": "no active turn to steer"}}).to_string(), 0);
    open.keep(out);
    assert_eq!(last(&open, "turn/start")["params"]["clientUserMessageId"], json!("p2"));
    refuse_with(&mut open, "turn/steer", -32600, "no active turn to steer", Value::Null);
    assert_eq!(open.events.last(), Some(&staged("p3", PromptStage::Steering)), "p3 joins p2's turn");
    open.reply("turn/start", json!({"turn": {"id": NEXT}}));
    let steer = last(&open, "turn/steer");
    assert_eq!((&steer["params"]["expectedTurnId"], &steer["params"]["clientUserMessageId"]), (&json!(NEXT), &json!("p3")));
}

#[test]
fn a_steer_a_codex_with_no_queue_cannot_take_goes_back_to_the_box() {
    let mut open = Open::new(spec());
    refuse_with(&mut open, "thread/queue/list", -32601, "unknown method thread/queue/list", Value::Null);
    open.running();
    open.send("p2", Placement::Steer);
    let busy = json!({"codexErrorInfo": {"activeTurnNotSteerable": {"turnKind": "compact"}}});
    refuse_with(&mut open, "turn/steer", -32600, "the active turn cannot be steered", busy);
    assert_eq!(count(&open, "thread/queue/add"), 0);
    assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)));
    assert!(open.events.iter().any(|e| matches!(e, ChatEvent::Refused { what, .. } if what == "steer")));
}

#[test]
fn a_steer_before_the_turn_is_named_goes_once_it_is() {
    let mut open = Open::new(spec());
    open.prompt("p1");
    open.send("p2", Placement::Steer);
    assert_eq!(count(&open, "turn/steer"), 0, "no turn id to name yet");
    assert!(open.events.contains(&staged("p2", PromptStage::Steering)));
    open.reply("turn/start", json!({"turn": {"id": TURN}}));
    let steer = last(&open, "turn/steer");
    assert_eq!((&steer["params"]["expectedTurnId"], &steer["params"]["clientUserMessageId"]), (&json!(TURN), &json!("p2")));
}

#[test]
fn a_steer_waiting_for_a_turn_codex_refused_goes_back_to_the_box() {
    let mut open = Open::new(spec());
    open.prompt("p1");
    open.send("p2", Placement::Steer);
    open.refuse("turn/start", "the model is unavailable");
    assert_eq!(count(&open, "turn/steer"), 0);
    assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)));
}

#[test]
fn a_stopped_turn_starts_the_queue_it_paused() {
    let mut open = queued(&["p2"]);
    open.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    assert_eq!(count(&open, "thread/queue/start"), 0, "not before the turn ends");
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "interrupted"}}));
    assert_eq!(last(&open, "thread/queue/start")["params"], json!({"threadId": THREAD}));
    open.send("p3", Placement::Queue);
    assert_eq!(last(&open, "thread/queue/add")["params"]["clientUserMessageId"], json!("p3"), "behind what the queue starts");
    open.reply("thread/queue/start", json!({"turn": {"id": NEXT}}));
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": NEXT}}));
    open.hear("item/started", user_message("p2", NEXT));
    assert!(open.events.contains(&staged("p2", PromptStage::Started)));
}

/// Interrupt & send: the stop leaves the queue paused, the prompt starts its own turn ahead of the rows, and the queue
/// starts once that turn ends.
#[test]
fn an_interrupt_s_prompt_runs_ahead_of_the_queue_its_stop_paused() {
    let mut open = queued(&["p2"]);
    open.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: true });
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "interrupted"}}));
    assert_eq!(count(&open, "thread/queue/start"), 0, "the queue waits for the Interrupt's prompt");
    open.prompt("now");
    assert_eq!(last(&open, "turn/start")["params"]["clientUserMessageId"], json!("now"), "a turn of its own, not a queue row");
    open.reply("turn/start", json!({"turn": {"id": NEXT}}));
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": NEXT}}));
    assert_eq!(count(&open, "thread/queue/start"), 0);
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": NEXT, "status": "completed"}}));
    assert_eq!(count(&open, "thread/queue/start"), 1, "the queue runs after it");
}

fn stop(hold_queue: bool) -> DriverInput {
    DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue }
}

fn completed(turn: &str, status: &str) -> Value {
    json!({"threadId": THREAD, "turn": {"id": turn, "status": status}})
}

/// Two Interrupts in a row: the first starts `Ahead`, so no queued row runs between the two, and the queue runs after
/// the second.
#[test]
fn two_interrupts_in_a_row_keep_the_queue_paused_until_the_last_has_run() {
    const SECOND: &str = "019-second-turn";
    let mut open = queued(&["p2"]);
    open.input(stop(true));
    open.hear("turn/completed", completed(TURN, "interrupted"));
    open.send("one", Placement::Ahead);
    open.reply("turn/start", json!({"turn": {"id": NEXT}}));
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": NEXT}}));
    open.hear("turn/completed", completed(NEXT, "completed"));
    assert_eq!(count(&open, "thread/queue/start"), 0, "no row between the two Interrupts");
    open.send("two", Placement::Turn);
    assert_eq!(last(&open, "turn/start")["params"]["clientUserMessageId"], json!("two"));
    open.reply("turn/start", json!({"turn": {"id": SECOND}}));
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": SECOND}}));
    open.hear("turn/completed", completed(SECOND, "completed"));
    assert_eq!(count(&open, "thread/queue/start"), 1, "the queue runs after the last");
}

/// A row Codex names only after the stopped turn ended waits behind the Interrupt's prompt the stop made way for.
#[test]
fn a_row_named_after_an_interrupts_stop_waits_for_its_prompt() {
    let mut open = Open::new(spec());
    open.running();
    open.send("p2", Placement::Queue);
    open.input(stop(true));
    open.hear("turn/completed", completed(TURN, "interrupted"));
    reply_nth(&mut open, "thread/queue/add", 0, json!({"queuedSubmission": {"id": "sub-p2"}}));
    assert_eq!(count(&open, "thread/queue/start"), 0, "paused for the Interrupt's prompt");
    open.prompt("now");
    assert_eq!(last(&open, "turn/start")["params"]["clientUserMessageId"], json!("now"));
}

/// An Interrupt's `turn/start` Codex refuses never runs: the queue it paused runs instead of staying stranded.
#[test]
fn a_refused_interrupt_turn_lets_the_paused_queue_run() {
    let mut open = queued(&["p2"]);
    open.input(stop(true));
    open.hear("turn/completed", completed(TURN, "interrupted"));
    open.prompt("now");
    open.refuse("turn/start", "the model is unavailable");
    assert!(open.events.contains(&staged("now", PromptStage::Cancelled)));
    assert_eq!(count(&open, "thread/queue/start"), 1);
}

#[test]
fn a_codex_with_no_queue_says_so_and_gives_back_what_raced_it() {
    let mut open = Open::new(spec());
    refuse_with(&mut open, "thread/queue/list", -32601, "unknown method thread/queue/list", Value::Null);
    let info = open.events.iter().rev().find_map(|e| if let ChatEvent::Info { info } = e { Some(info) } else { None });
    assert_eq!(info.and_then(|i| i.mid_turn), Some(false));
    open.running();
    open.prompt("p2");
    assert_eq!(count(&open, "thread/queue/add"), 0);
    assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)));
}

#[test]
fn an_add_codex_does_not_know_turns_the_queue_off_and_returns_the_prompt() {
    let mut open = Open::new(spec());
    open.running();
    open.prompt("p2");
    refuse_with(&mut open, "thread/queue/add", -32601, "unknown method", Value::Null);
    assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)));
    let info = open.events.iter().rev().find_map(|e| if let ChatEvent::Info { info } = e { Some(info) } else { None });
    assert_eq!(info.and_then(|i| i.mid_turn), Some(false));
}

#[test]
fn a_resumed_thread_drops_only_the_rows_naming_a_prompt_the_host_handed_back() {
    let returned = vec![PromptId("gone".into())];
    let mut open = Open::new(DriverSpec { resume: true, session: crate::sid(THREAD), returned, ..spec() });
    let left = json!({"data": [
        {"id": "sub-old", "clientUserMessageId": "gone", "input": []},
        {"id": "sub-tui", "clientUserMessageId": "typed-in-the-tui", "input": []},
        {"id": "sub-bare", "input": []},
    ], "nextCursor": null});
    open.reply("thread/queue/list", left);
    let deletes: Vec<Value> = open.written.iter().filter(|l| l["method"] == "thread/queue/delete").cloned().collect();
    assert_eq!(deletes.len(), 1, "another client's rows stay queued: {deletes:?}");
    assert_eq!(deletes[0]["params"], json!({"threadId": THREAD, "queuedSubmissionId": "sub-old"}));
    let before = open.events.len();
    reply_nth(&mut open, "thread/queue/delete", 0, json!({"deleted": true}));
    assert_eq!(open.events.len(), before, "the host already returned it to the box");
}

#[test]
fn a_handed_back_prompt_is_made_sure_of_once_its_row_is_off_or_the_queue_never_held_it() {
    let returned = vec![pid("gone"), pid("never-queued")];
    let mut open = Open::new(DriverSpec { resume: true, session: crate::sid(THREAD), returned: returned.clone(), ..spec() });
    assert_eq!(open.t.returned_unsettled(), returned, "nothing is sure before the queue is listed");
    open.reply("thread/queue/list", json!({"data": [{"id": "sub-old", "clientUserMessageId": "gone", "input": []}], "nextCursor": null}));
    assert_eq!(open.t.returned_unsettled(), [pid("gone")], "its row is still being taken off");
    reply_nth(&mut open, "thread/queue/delete", 0, json!({"deleted": true}));
    assert!(open.t.returned_unsettled().is_empty());
}

#[test]
fn a_fresh_thread_takes_nothing_off_the_queue() {
    let mut open = Open::new(DriverSpec { returned: vec![PromptId("gone".into())], ..spec() });
    open.reply("thread/queue/list", json!({"data": [{"id": "sub-old", "clientUserMessageId": "gone", "input": []}], "nextCursor": null}));
    assert!(open.written.iter().all(|l| l["method"] != "thread/queue/delete"));
}

#[test]
fn closing_takes_this_connection_s_rows_off_the_queue_and_waits_for_codex() {
    let mut open = queued(&["p2"]);
    open.prompt("p3");
    let out = Wire::closing(&mut open.t);
    let deletes = lines(&out);
    assert_eq!(deletes.len(), 1, "p3 has no id yet: the host hands it back, so the next resume drops it");
    assert_eq!(deletes[0]["params"]["queuedSubmissionId"], json!("sub-p2"));
    assert!(out.events.is_empty());
    assert!(!Wire::closed_clean(&open.t));
    open.keep(out);
    reply_nth(&mut open, "thread/queue/delete", 0, json!({"deleted": true}));
    assert!(Wire::closed_clean(&open.t));
    assert!(!open.events.contains(&staged("p2", PromptStage::Cancelled)), "its prompt went back with the host");
}

mod traces {
    //! The recorded queue and steer traces (`codex-wire/queue-*`) played through the translator.

    use ccm_domain::backend::chat::{ChatEvent, PromptStage};
    use ccm_domain::machines::host::{LiveTurn, ViewItem};

    use super::super::replay::{QUEUE_TRACES, leftover, recorded_methods, replay, sent_prompts, settled_ids, transcript};

    const P2: &str = "22222222-2222-4222-8222-222222222222";
    const P3: &str = "33333333-3333-4333-8333-333333333333";

    fn stages(events: &[ChatEvent], prompt: &str) -> Vec<PromptStage> {
        events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::Prompt { prompt: p, stage } if p.0 == prompt => Some(*stage),
                _ => None,
            })
            .collect()
    }

    fn ended(events: &[ChatEvent]) -> Vec<bool> {
        events.iter().filter_map(|e| if let ChatEvent::TurnEnded { interrupted, .. } = e { Some(*interrupted) } else { None }).collect()
    }

    #[test]
    fn the_translator_writes_what_the_recorder_wrote() {
        for (name, _) in QUEUE_TRACES {
            let run = replay(name);
            let written: Vec<String> = run.written.iter().filter_map(|l| l["method"].as_str().map(str::to_owned)).collect();
            assert_eq!(written, recorded_methods(name), "{name}");
        }
    }

    #[test]
    fn each_queued_prompt_is_taken_or_given_back_once_as_codex_said() {
        use PromptStage::{Cancelled, Completed, Queued, Sending, Started, Steered, Steering};
        let run = |name: &str| replay(&format!("queue-{name}-0.175.0")).events;
        let drain = run("drain");
        assert_eq!(stages(&drain, P2), [Queued, Started, Completed], "drained into a turn of its own");
        assert_eq!(ended(&drain), [false, false]);
        assert_eq!(stages(&run("withdraw"), P2), [Queued, Cancelled]);
        let steer = run("steer");
        let steered = vec![Steering, Steered, Completed];
        assert_eq!((stages(&steer, P2), stages(&steer, P3)), (steered.clone(), steered));
        assert_eq!(ended(&steer), [false], "one turn took all three");
        assert_eq!(stages(&run("stale"), P2), [Steering, Sending, Started, Completed], "the turn had ended: it started its own");
        let stop = run("stop");
        assert_eq!(stages(&stop, P2), [Queued, Started, Completed]);
        assert_eq!(ended(&stop), [true, false], "the stop paused the queue; the client started it");
    }

    #[test]
    fn every_live_block_of_a_queued_or_steered_turn_settles_on_its_own_rollout_row() {
        for (name, thread) in QUEUE_TRACES {
            let run = replay(name);
            let turns = transcript(name, thread, None);
            let held: Vec<&str> =
                turns.iter().flat_map(|t| std::iter::once(t.uuid.as_str()).chain(t.uuids.iter().map(String::as_str))).collect();
            for id in settled_ids(&run.events) {
                assert!(held.contains(&id.as_str()), "{name}: {id} settles on nothing the transcript holds");
            }
            let mut live = LiveTurn::new();
            for (n, (prompt, text)) in sent_prompts(name).into_iter().enumerate() {
                live.sent(prompt, text, Vec::new(), n > 0);
            }
            for event in &run.events {
                live.apply(event);
            }
            let view = live.view(&turns);
            assert!(leftover(&view).is_empty(), "{name}: drawn live and settled: {:?}", leftover(&view));
            // Halfway through the rollout, a steered turn's later items still draw live: nothing retires a whole turn.
            if name.contains("steer") {
                let part = transcript(name, thread, Some(6));
                let view = live.view(&part);
                assert!(!leftover(&view).is_empty(), "{name}: the later items retired with the turn's first");
            }
        }
    }

    /// Codex writes the steered prompts while the shell command started before them still runs: the command stays live
    /// until its own item is on disk, settled or not.
    #[test]
    fn a_command_still_running_when_its_steered_prompts_reach_disk_stays_live() {
        let (name, thread) = QUEUE_TRACES.iter().copied().find(|(n, _)| n.contains("steer")).unwrap_or_else(|| panic!("a steer trace"));
        let run = replay(name);
        // Through the second steered prompt's `item_completed`; the command's comes later.
        let turns = transcript(name, thread, Some(10));
        let completed = run
            .events
            .iter()
            .position(|e| matches!(e, ChatEvent::Settled { uuid, .. } if uuid.starts_with("exec-")))
            .unwrap_or_else(|| panic!("the command settles"));
        for heard in [completed, run.events.len()] {
            let mut live = LiveTurn::new();
            for (n, (prompt, text)) in sent_prompts(name).into_iter().enumerate() {
                live.sent(prompt, text, Vec::new(), n > 0);
            }
            for event in &run.events[..heard] {
                live.apply(event);
            }
            let view = live.view(&turns);
            let calls: Vec<&str> = leftover(&view)
                .iter()
                .flat_map(|i| match i {
                    ViewItem::Reply { blocks, .. } => blocks.iter().filter_map(|b| b.tool_name.as_deref()).collect::<Vec<_>>(),
                    _ => Vec::new(),
                })
                .collect();
            assert!(calls.contains(&"exec_command"), "the running command vanished after {heard} events: {view:?}");
            assert!(!leftover(&view).iter().any(|i| matches!(i, ViewItem::Prompt(_))), "the steered prompts retired: {view:?}");
            let mut handed = live.clone();
            handed.hand_over(&turns);
            assert_eq!(handed.view(&turns), view, "hand_over keeps what view draws");
        }
    }
}

#[test]
fn a_prompt_withdrawn_while_its_add_was_out_goes_back_when_codex_refuses_the_add() {
    let mut open = Open::new(spec());
    open.running();
    open.prompt("p2");
    open.input(DriverInput::Withdraw { prompt: pid("p2") });
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));
    open.take();
    refuse_with(&mut open, "thread/queue/add", -32601, "method not found", Value::Null);
    assert_eq!(count(&open, "turn/start"), 1, "the withdrawn prompt never starts a turn: {:?}", open.written);
    assert!(open.events.contains(&staged("p2", PromptStage::Cancelled)), "{:?}", open.events);
    assert!(!open.events.contains(&staged("p2", PromptStage::Started)), "{:?}", open.events);
}

#[test]
fn a_steer_stopped_before_codex_shows_its_prompt_goes_back_to_the_box() {
    let mut open = Open::new(spec());
    open.running();
    open.send("p2", Placement::Steer);
    open.send("p3", Placement::Steer);
    reply_nth(&mut open, "turn/steer", 0, json!({"turnId": TURN}));
    reply_nth(&mut open, "turn/steer", 1, json!({"turnId": TURN}));
    // Codex shows p2 in the turn; p3 is still pending input when the Stop ends it.
    open.hear("item/started", user_message("p2", TURN));
    open.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "interrupted"}}));
    assert!(open.events.contains(&staged("p2", PromptStage::Steered)));
    assert!(open.events.contains(&staged("p2", PromptStage::Completed)));
    assert!(!open.events.contains(&staged("p3", PromptStage::Steered)), "taken only once Codex shows it: {:?}", open.events);
    assert!(!open.events.contains(&staged("p3", PromptStage::Completed)), "never ran: {:?}", open.events);
    assert_eq!(open.events.iter().filter(|e| **e == staged("p3", PromptStage::Cancelled)).count(), 1, "back to the box once");
}

/// The queue over the translator, as a host runs them.
struct Hosted {
    open: Open,
    queue: Queue,
    /// Each hand-back to the box.
    back: Vec<Vec<PromptId>>,
}

impl Hosted {
    fn new(open: Open) -> Hosted {
        let mut hosted = Hosted { open, queue: Queue::new(Capabilities::codex()), back: Vec::new() };
        hosted.hear();
        hosted
    }

    fn user(&mut self, input: QueueInput) {
        for effect in self.queue.apply(input, 0) {
            match effect {
                QueueEffect::Write { prompt, text, images, place } => self.open.input(DriverInput::Prompt { prompt, text, images, place }),
                QueueEffect::Interrupt { for_prompts, cancel_steers, hold_queue } => {
                    self.open.input(DriverInput::Interrupt { for_prompts, cancel_steers, hold_queue });
                }
                QueueEffect::Withdraw { prompt } => self.open.input(DriverInput::Withdraw { prompt }),
                QueueEffect::ReturnToComposer { prompts, .. } => self.back.push(prompts),
                QueueEffect::Announce { .. } => {}
            }
        }
    }

    /// The queue hears what the translator said since.
    fn hear(&mut self) {
        while !self.open.events.is_empty() {
            for event in self.open.take() {
                self.user(QueueInput::Event(event));
            }
        }
    }

    fn send(&mut self, id: &str, mode: SendMode) {
        self.user(QueueInput::Submit { prompt: pid(id), text: id.into(), images: Vec::new(), mode });
        self.hear();
    }

    fn name_turn(&mut self) {
        self.open.reply("turn/start", json!({"turn": {"id": TURN, "status": "inProgress"}}));
        self.open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": TURN}}));
        self.hear();
    }

    fn accept_steer(&mut self, n: usize) {
        reply_nth(&mut self.open, "turn/steer", n, json!({"turnId": TURN}));
        self.hear();
    }
}

/// Codex's driver names each prompt a Stop drops on its own, in one output or as each `turn/steer` is answered.
#[test]
fn what_a_stop_drops_goes_back_together_in_the_order_it_was_sent() {
    for mode in [SendMode::Steer, SendMode::Queue] {
        let mut unopened = Hosted::new(Open::starting(spec()));
        ["p1", "p2", "p3"].into_iter().for_each(|id| unopened.send(id, mode));
        unopened.user(QueueInput::Stop);
        unopened.hear();
        assert_eq!(unopened.back, [vec![pid("p1"), pid("p2"), pid("p3")]], "{mode:?} before the thread opened");
    }

    let dropped = [vec![pid("p2"), pid("p3")]];
    let steered = || {
        let mut hosted = Hosted::new(Open::new(spec()));
        ["p1", "p2", "p3"].into_iter().for_each(|id| hosted.send(id, SendMode::Steer));
        hosted
    };
    let mut unnamed = steered();
    unnamed.user(QueueInput::Stop);
    unnamed.hear();
    assert_eq!(unnamed.back, dropped, "before `turn/start` named the turn");

    for answered in 0..=2 {
        let mut hosted = steered();
        hosted.name_turn();
        (0..answered).for_each(|n| hosted.accept_steer(n));
        hosted.user(QueueInput::Stop);
        hosted.open.hear("turn/completed", completed(TURN, "interrupted"));
        hosted.hear();
        (answered..2).for_each(|n| hosted.accept_steer(n));
        assert_eq!(hosted.back, dropped, "{answered} of 2 steers answered before the turn ended");
    }
}

#[test]
fn a_steer_codex_showed_before_its_reply_is_the_turn_s() {
    let mut open = Open::new(spec());
    open.running();
    open.send("p2", Placement::Steer);
    open.hear("item/started", user_message("p2", TURN));
    open.hear("item/completed", user_message("p2", TURN));
    reply_nth(&mut open, "turn/steer", 0, json!({"turnId": TURN}));
    assert!(open.events.contains(&staged("p2", PromptStage::Steered)));
    assert!(open.events.iter().any(|e| matches!(e, ChatEvent::PromptSettled { prompt, .. } if prompt == &pid("p2"))));
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "interrupted"}}));
    assert!(open.events.contains(&staged("p2", PromptStage::Completed)));
    assert!(!open.events.contains(&staged("p2", PromptStage::Cancelled)));
}

/// `n` rows another client queued, from `from` on.
fn foreign(from: usize, n: usize) -> Vec<Value> {
    (from..from + n).map(|i| json!({"id": format!("sub-tui-{i}"), "clientUserMessageId": format!("tui-{i}"), "input": []})).collect()
}

#[test]
fn a_resumed_thread_reads_every_page_of_its_queue_before_it_settles_a_handed_back_prompt() {
    let returned = vec![pid("gone"), pid("never-queued")];
    let mut open = Open::new(DriverSpec { resume: true, session: crate::sid(THREAD), returned, ..spec() });
    open.reply("thread/queue/list", json!({"data": foreign(0, 25), "nextCursor": "page-2"}));
    assert_eq!(last(&open, "thread/queue/list")["params"], json!({"threadId": THREAD, "cursor": "page-2"}));
    assert_eq!(open.t.returned_unsettled(), [pid("gone"), pid("never-queued")], "not settled on a first page");
    let mut rest = foreign(25, 4);
    rest.push(json!({"id": "sub-old", "clientUserMessageId": "gone", "input": []}));
    reply_nth(&mut open, "thread/queue/list", 1, json!({"data": rest, "nextCursor": null}));
    assert_eq!(last(&open, "thread/queue/delete")["params"]["queuedSubmissionId"], json!("sub-old"));
    assert_eq!(count(&open, "thread/queue/delete"), 1, "another client's rows stay");
    assert_eq!(open.t.returned_unsettled(), [pid("gone")]);
}

#[test]
fn a_queue_listing_that_fails_for_now_keeps_the_handed_back_prompts_and_the_queue() {
    let returned = vec![pid("gone")];
    let mut open = Open::new(DriverSpec { resume: true, session: crate::sid(THREAD), returned, ..spec() });
    open.reply("thread/queue/list", json!({"data": foreign(0, 25), "nextCursor": "page-2"}));
    refuse_with(&mut open, "thread/queue/list", -32603, "the queue store is busy", Value::Null);
    assert_eq!(open.t.returned_unsettled(), [pid("gone")], "nothing was made sure of");
    let said_no_queue = open.events.iter().any(|e| matches!(e, ChatEvent::Info { info } if info.mid_turn == Some(false)));
    assert!(!said_no_queue, "a failed listing is no missing queue");
}

#[test]
fn a_row_codex_names_after_its_turn_ended_is_started() {
    let mut open = Open::new(spec());
    open.running();
    open.prompt("p2");
    open.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "interrupted"}}));
    assert_eq!(count(&open, "thread/queue/start"), 0, "no row is named yet");
    reply_nth(&mut open, "thread/queue/add", 0, json!({"queuedSubmission": {"id": "sub-p2"}}));
    assert_eq!(last(&open, "thread/queue/start")["params"], json!({"threadId": THREAD}), "the idle thread runs it");
    open.reply("thread/queue/start", json!({"turn": {"id": NEXT}}));
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": NEXT}}));
    open.hear("item/started", user_message("p2", NEXT));
    assert_eq!(open.events.iter().filter(|e| **e == staged("p2", PromptStage::Started)).count(), 1);
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": NEXT, "status": "completed"}}));
    open.prompt("p3");
    assert_eq!(last(&open, "turn/start")["params"]["clientUserMessageId"], json!("p3"), "later sends still flow");
}

#[test]
fn a_row_codex_drained_itself_before_the_start_is_not_run_twice() {
    let mut open = Open::new(spec());
    open.running();
    open.prompt("p2");
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": TURN, "status": "completed"}}));
    reply_nth(&mut open, "thread/queue/add", 0, json!({"queuedSubmission": {"id": "sub-p2"}}));
    assert_eq!(count(&open, "thread/queue/start"), 1);
    open.hear("turn/started", json!({"threadId": THREAD, "turn": {"id": NEXT}}));
    open.hear("item/started", user_message("p2", NEXT));
    refuse_with(&mut open, "thread/queue/start", -32600, "thread already has an active or pending turn", Value::Null);
    assert_eq!(open.events.iter().filter(|e| **e == staged("p2", PromptStage::Started)).count(), 1);
    assert_eq!(count(&open, "turn/start"), 1, "only p1's");
    open.hear("turn/completed", json!({"threadId": THREAD, "turn": {"id": NEXT, "status": "completed"}}));
    open.prompt("p3");
    assert_eq!(last(&open, "turn/start")["params"]["clientUserMessageId"], json!("p3"), "later sends still flow");
}

#[test]
fn a_withdraw_of_a_refused_steer_on_the_queue_waits_for_its_row_id() {
    let mut open = Open::new(spec());
    open.running();
    open.send("p2", Placement::Steer);
    let busy = json!({"codexErrorInfo": {"activeTurnNotSteerable": {"turnKind": "review"}}});
    refuse_with(&mut open, "turn/steer", -32600, "the active turn cannot be steered", busy);
    open.input(DriverInput::Withdraw { prompt: pid("p2") });
    assert_eq!(count(&open, "thread/queue/delete"), 0, "no id to delete yet");
    reply_nth(&mut open, "thread/queue/add", 0, json!({"queuedSubmission": {"id": "sub-p2"}}));
    assert_eq!(last(&open, "thread/queue/delete")["params"]["queuedSubmissionId"], json!("sub-p2"));
    reply_nth(&mut open, "thread/queue/delete", 0, json!({"deleted": true}));
    assert_eq!(open.events.iter().filter(|e| **e == staged("p2", PromptStage::Cancelled)).count(), 1);
}

#[test]
fn a_spawned_agents_updates_after_turn_completion_do_not_queue_the_next_prompt() {
    use ccm_domain::backend::chat::RunState;

    let mut open = queued(&[]);
    let spawn = json!({"threadId": THREAD, "turnId": TURN, "item": {
        "type": "collabAgentToolCall", "id": "spawn", "tool": "spawnAgent", "receiverThreadIds": ["child"]
    }});
    open.hear("item/started", spawn.clone());
    open.hear("item/completed", spawn);
    assert!(!open.events.contains(&ChatEvent::Run { run: RunState::Idle }), "a spawn does not end its parent's turn");
    open.hear("turn/completed", completed(TURN, "completed"));
    assert!(open.take().contains(&ChatEvent::Run { run: RunState::Idle }));
    open.hear("item/agentMessage/delta", json!({"threadId":"child","turnId":NEXT,"itemId":"msg","delta":"working"}));
    assert!(!open.events.contains(&ChatEvent::Run { run: RunState::Running }));
    open.prompt("p2");
    assert_eq!(count(&open, "turn/start"), 2);
    assert_eq!(count(&open, "thread/queue/add"), 0);
}
