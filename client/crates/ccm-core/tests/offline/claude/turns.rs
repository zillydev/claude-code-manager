//! Recorded turns end to end: the exact event order of a question and a permission, interrupts, the queue's
//! lifecycle, failures, local commands, settings and the activity row.

use ccm_domain::backend::chat::{Activity, Applied, ChatEvent, PromptStage, RunState, TurnFailure};

use super::{events, recording, shape};

fn stages(events: &[ChatEvent], prompt: &str) -> Vec<PromptStage> {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Prompt { prompt: p, stage } if p.0 == prompt => Some(*stage),
            _ => None,
        })
        .collect()
}

fn ended(events: &[ChatEvent]) -> Vec<(bool, bool, bool, Option<String>)> {
    let ends = events.iter().filter_map(|e| match e {
        ChatEvent::TurnEnded { ok, interrupted, local, text } => Some((*ok, *interrupted, *local, text.clone())),
        _ => None,
    });
    ends.collect()
}

fn failures(events: &[ChatEvent]) -> Vec<TurnFailure> {
    events.iter().filter_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None }).collect()
}

fn activities(events: &[ChatEvent]) -> Vec<Activity> {
    events.iter().filter_map(|e| if let ChatEvent::Activity { activity } = e { Some(activity.clone()) } else { None }).collect()
}

const OPEN: &str = "phase:Live info run:Idle run:Running prompt:Queued prompt:Started stream";
const REPLY: &str = "stream start:0:Thinking stop:0 settled:0 start:1:Text stop:1 settled:1";

#[test]
fn a_question_turn_in_order() {
    let expected = format!(
        "{OPEN} start:0:ToolUse run:RequiresAction request:ClaudeQuestion stop:0 settled:0 request-settled:true run:Running \
         tool-done:ok {REPLY} ended:ok=true,interrupted=false,local=false prompt:Completed run:Idle"
    );
    assert_eq!(shape(&events(&recording("question"))).join(" "), expected);
}

#[test]
fn a_permission_turn_in_order() {
    let expected = format!(
        "{OPEN} start:0:ToolUse stop:0 settled:0 run:RequiresAction request:ClaudePermission request-settled:true run:Running \
         tool-done:ok stream start:0:Text stop:0 settled:0 ended:ok=true,interrupted=false,local=false prompt:Completed run:Idle"
    );
    assert_eq!(shape(&events(&recording("perm-bash"))).join(" "), expected);
}

#[test]
fn an_interrupt_over_a_card_withdraws_it_and_ends_the_turn_stopped() {
    for (name, cut) in [
        ("interrupt-question", "request:ClaudeQuestion stop:0 settled:0"),
        ("interrupt-permission", "run:RequiresAction request:ClaudePermission"),
    ] {
        let shape = shape(&events(&recording(name))).join(" ");
        let tail = format!(
            "{cut} request-cancelled run:Running tool-done:error ended:ok=false,interrupted=true,local=false prompt:Cancelled run:Idle"
        );
        assert!(shape.ends_with(&tail), "{name}: {shape}");
    }
}

#[test]
fn a_prompt_queued_behind_an_interrupted_turn_runs_next_with_no_idle_between() {
    let rec = recording("interrupt-queued");
    let events = events(&rec);
    use PromptStage::*;
    assert_eq!(stages(&events, &rec.prompt("Run the bash command `sleep 20` and then say done.")), [Queued, Started, Cancelled]);
    assert_eq!(stages(&events, &rec.prompt("Reply with exactly: after the interrupt")), [Queued, Started, Completed]);
    let runs: Vec<RunState> = events.iter().filter_map(|e| if let ChatEvent::Run { run } = e { Some(*run) } else { None }).collect();
    assert_eq!(runs, [RunState::Idle, RunState::Running, RunState::Idle], "initialize's idle, then one turn's state");
    assert_eq!(ended(&events)[0], (false, true, false, None), "an interrupt is a Stop, without text or error");
}

#[test]
fn a_prompt_put_back_by_a_stop_is_queued_again_after_it_started() {
    let rec = recording("queue-fold");
    use PromptStage::*;
    assert_eq!(stages(&events(&rec), &rec.prompt("Reply with exactly: put back")), [Queued, Started, Queued, Started, Completed]);
}

#[test]
fn a_withdrawn_prompt_is_cancelled_without_starting() {
    let rec = recording("interrupt-queue-model");
    let events = events(&rec);
    use PromptStage::*;
    assert_eq!(stages(&events, &rec.prompt("Reply with exactly: queued-two")), [Queued, Cancelled]);
    assert_eq!(stages(&events, &rec.prompt("Reply with exactly: queued-one")), [Queued, Started, Completed]);
}

#[test]
fn a_failed_turn_reports_its_failure_before_it_ends() {
    let cases = [
        ("errors-server", "server_error", Some(500)),
        ("errors-overloaded", "server_error", Some(529)),
        ("errors-rate-limit", "rate_limit", Some(429)),
        ("errors-too-long", "invalid_request", Some(400)),
        ("errors-continue", "server_error", Some(500)),
    ];
    for (name, kind, status) in cases {
        let rec = recording(name);
        let events = events(&rec);
        let failures = failures(&events);
        assert_eq!(failures.len(), 1, "{name}: one failure, not a second for its result: {failures:?}");
        assert_eq!((failures[0].kind.as_str(), failures[0].status), (kind, status), "{name}");
        assert!(!failures[0].message.is_empty() && failures[0].prompts.len() == 1, "{name}: {:?}", failures[0]);
        assert_eq!(failures[0].resets_at.is_some(), kind == "rate_limit", "{name}");
        assert_eq!(failures[0].limit.as_deref(), (kind == "rate_limit").then_some("five_hour"), "{name}: the limit Claude named");
        let shape = shape(&events).join(" ");
        let fail = format!("failure:{kind} ended:ok=false,interrupted=false,local=false prompt:Cancelled run:Idle");
        assert!(shape.contains(&fail), "{name}: {shape}");
        assert_eq!(ended(&events).last().map(|e| e.0), Some(true), "{name}: the next turn runs");
    }
    let events = events(&recording("queue-failed"));
    let failures = failures(&events);
    assert_eq!(failures.len(), 2);
    assert!(failures.iter().all(|f| f.status == Some(400) && f.message == "API Error: 400 Probe: this request is refused"));
}

#[test]
fn local_commands_end_locally_with_their_output_once() {
    let events = events(&recording("local-commands"));
    let local: Vec<Option<String>> = ended(&events).into_iter().filter(|e| e.2).map(|e| e.3).collect();
    assert_eq!(local.len(), 9);
    assert!(local[0].as_deref().is_some_and(|t| t.starts_with("## Context Usage")), "{local:?}");
    let outputs: Vec<&Option<String>> =
        events.iter().filter_map(|e| if let ChatEvent::CommandOutput { uuid, .. } = e { Some(uuid) } else { None }).collect();
    let mut unique = outputs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), outputs.len(), "one output per uuid, however often Claude replays it");
    assert!(outputs.len() >= 8 && outputs.iter().all(|u| u.is_some()));
}

#[test]
fn initialize_and_get_settings_say_what_answers_next() {
    let events = events(&recording("model-settings"));
    let Some(ChatEvent::Info { info }) = events.iter().find(|e| matches!(e, ChatEvent::Info { .. })) else { panic!("no info") };
    assert_eq!(info.version.as_deref(), Some("2.1.332"));
    assert!(info.models.iter().any(|m| m.id == "default" && m.efforts.contains(&"max".to_string())), "{:?}", info.models);
    let default = info.models.iter().find(|m| m.id == "default").and_then(|m| m.description.as_deref());
    assert_eq!(default, Some("Opus 5.5 · Best for everyday, complex tasks"), "the menu's words beside its name");
    let resolved = |id: &str| info.models.iter().find(|m| m.id == id).and_then(|m| m.resolved.as_deref());
    assert_eq!((resolved("default"), resolved("opus")), (Some("claude-opus-5-5"), Some("claude-opus-5-5")), "an alias names its model");
    assert_eq!(resolved("claude-haiku-4-5-20251001"), Some("claude-haiku-4-5-20251001"));
    assert!(info.commands.len() > 20 && info.account.is_some());
    let settings: Vec<&Applied> = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Settings(applied) => Some(applied),
            _ => None,
        })
        .collect();
    let first = Applied {
        model: Some("claude-haiku-5-5".to_string()),
        effort: Some("medium".to_string()),
        mode: Some("bypassPermissions".to_string()),
        ultracode: Some(false),
        fast: None,
    };
    assert_eq!(settings[0], &first, "2.1.332 offers ultracode (`ultracodeAvailable`), off");
    assert!(settings.iter().any(|s| s.model.as_deref() == Some("claude-sonnet-5-5")), "{settings:?}");
}

#[test]
fn the_command_list_keeps_aliases_and_which_commands_are_claudes_own() {
    let events = events(&recording("slash-commands"));
    let Some(ChatEvent::Info { info }) = events.iter().find(|e| matches!(e, ChatEvent::Info { .. })) else { panic!("no info") };
    let named = |name: &str| info.commands.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no /{name}"));
    let review = named("code-review");
    assert_eq!((review.aliases.as_slice(), review.builtin), (["review".to_string()].as_slice(), true));
    let project = named("slash-cmd");
    assert_eq!((project.builtin, project.argument_hint.as_deref()), (false, Some("<word>")));
    assert!(named("usage").aliases.contains(&"cost".to_string()));
}

#[test]
fn the_activity_row_follows_requests_blocks_retries_and_background_work() {
    let labels = |name: &str| -> Vec<Option<String>> { activities(&events(&recording(name))).into_iter().map(|a| a.label).collect() };
    let l = |s: &str| Some(s.to_string());
    assert_eq!(labels("api-retry"), [l("requesting"), l("retrying"), l("responding"), None]);
    let retry: Vec<_> = activities(&events(&recording("errors-overloaded"))).into_iter().filter_map(|a| a.retry).collect();
    assert_eq!(retry, [(1, 2), (2, 2)]);
    let background = activities(&events(&recording("background")));
    assert!(background.iter().all(|a| a.label.as_deref() != Some("background")), "Claude's row names no step between turns");
    let counts: Vec<u32> = background.iter().map(|a| a.background).collect();
    assert!(counts.windows(2).any(|w| w == [1, 1]) && counts.last() == Some(&0), "background work outlives its turn: {counts:?}");
    let question = activities(&events(&recording("question")));
    assert_eq!(question[1].label.as_deref(), Some("tool:AskUserQuestion"));
    let thinking = question.iter().filter(|a| a.label.as_deref() == Some("thinking")).collect::<Vec<_>>();
    assert!(thinking.len() >= 2 && thinking.iter().all(|a| a.since_ms == thinking[0].since_ms), "tokens keep the clock");
    assert!(thinking.iter().any(|a| a.tokens.is_some()));
}
