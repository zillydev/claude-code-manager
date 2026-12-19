//! Agy's models as the client sees them: one choice per model with its thinking levels as efforts, settings that name
//! the base model and its level apart, and a model set as `configOptions`' `model` (agy keeps the level); a leveled
//! id stored before levels collapsed sets its base and level.

use std::path::Path;

use ccm_core::agy::Translator;
use ccm_core::driver::{DriverInput, DriverSpec};
use ccm_domain::backend::chat::{Applied, ChatEvent, PromptStage};
use serde_json::{Value, json};

use super::translate::{input, line, opened, parsed, prompt};

fn config(model: &str, level: Option<&str>) -> Value {
    let mut options = vec![json!({"id": "model", "currentValue": model}), json!({"id": "mode", "currentValue": "default"})];
    options.extend(level.map(|l| json!({"id": "thought_level", "currentValue": l})));
    Value::Array(options)
}

fn settings(model: &str, effort: Option<&str>) -> ChatEvent {
    ChatEvent::Settings(Applied {
        model: Some(model.into()),
        effort: effort.map(Into::into),
        mode: Some("default".into()),
        ultracode: None,
        fast: None,
    })
}

/// `(configId, value)` of every `session/set_config_option` in `lines`.
fn set_options(lines: &[String]) -> Vec<(String, String)> {
    let set = parsed(lines).into_iter().filter(|l| l["method"] == "session/set_config_option");
    set.map(|l| (l["params"]["configId"].as_str().unwrap_or_default().into(), l["params"]["value"].as_str().unwrap_or_default().into()))
        .collect()
}

/// A new session opened as agy 1.5.27 answers `session/new`: neon at `high`, with `spec`'s wants.
fn opened_on(spec: DriverSpec) -> (Translator, Vec<String>, Vec<ChatEvent>) {
    let mut t = Translator::new(spec);
    t.start();
    t.on_line(&line(json!({"jsonrpc": "2.0", "id": 1, "result": {"agentInfo": {"version": "1.5.27"}}})), 0);
    let listed = [("gemini-4-neon-high", "Gemini 4 Neon (High)"), ("gemini-4-neon-low", "Gemini 4 Neon (Low)")]
        .into_iter()
        .chain([("gemini-4-carbon-low", "Gemini 4 Carbon (Low)"), ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)")])
        .map(|(id, name)| json!({"modelId": id, "name": name}))
        .collect::<Vec<_>>();
    let result = json!({"sessionId": "s-1", "models": {"currentModelId": "gemini-4-neon-high", "availableModels": listed},
        "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}]}, "configOptions": config("gemini-4-neon", Some("high"))});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 2, "result": result})), 0);
    (t, out.lines, out.events)
}

fn spec(model: Option<&str>, effort: Option<&str>) -> DriverSpec {
    let spec = super::spec(Path::new("/sandbox/workspace"), false);
    DriverSpec { model: model.map(Into::into), effort: effort.map(Into::into), ..spec }
}

#[test]
fn session_new_lists_one_row_per_model_and_names_the_base_and_its_level() {
    let (_, lines, events) = opened_on(spec(None, None));
    assert!(lines.is_empty(), "nothing asked, nothing set: {lines:?}");
    let Some(ChatEvent::Info { info }) = events.iter().find(|e| matches!(e, ChatEvent::Info { .. })) else { panic!("{events:?}") };
    let rows: Vec<_> = info.models.iter().map(|m| (m.id.as_str(), m.label.as_str(), m.efforts.join(" "))).collect();
    assert_eq!(
        rows,
        [
            ("gemini-4-neon", "Gemini 4 Neon", "low high".to_string()),
            ("gemini-4-carbon", "Gemini 4 Carbon", "low".into()),
            ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)", String::new()),
        ]
    );
    assert_eq!(info.default_model.as_deref(), Some("gemini-4-neon"));
    assert!(events.contains(&settings("gemini-4-neon", Some("high"))), "{events:?}");
}

#[test]
fn a_base_model_is_set_as_the_model_option_and_keeps_the_level_agy_reports() {
    let mut t = opened("1.5.27");
    let out = input(&mut t, DriverInput::SetModel { model: Some("gemini-4-carbon".into()) });
    assert_eq!(set_options(&out.lines), [("model".into(), "gemini-4-carbon".into())]);
    let reply =
        t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {"configOptions": config("gemini-4-carbon", Some("high"))}})), 0);
    assert_eq!(reply.events, [settings("gemini-4-carbon", Some("high"))]);

    let effort = input(&mut t, DriverInput::SetEffort { effort: Some("low".into()) });
    assert_eq!(set_options(&effort.lines), [("thought_level".into(), "low".into())]);
    let update = json!({"sessionUpdate": "config_option_update", "configOptions": config("gemini-4-carbon", Some("low"))});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": update}})), 0);
    assert_eq!(out.events, [settings("gemini-4-carbon", Some("low"))]);
}

#[test]
fn a_model_without_levels_has_no_effort() {
    let mut t = opened("1.5.27");
    input(&mut t, DriverInput::SetModel { model: Some("gemini-pro-orchestrator-neon".into()) });
    let reply = json!({"configOptions": config("gemini-pro-orchestrator-neon", None)});
    let out = t.on_line(&line(json!({"jsonrpc": "2.0", "id": 3, "result": reply})), 0);
    assert_eq!(out.events, [settings("gemini-pro-orchestrator-neon", None)]);
}

/// agy's answer to request `id` (a model change) with the options it then reports: the lines that follow it.
fn model_set(t: &mut Translator, id: u64, model: &str, level: Option<&str>) -> Vec<String> {
    t.on_line(&line(json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": config(model, level)}})), 0).lines
}

/// agy checks a level against the model in force (live: "Thinking level \"xhigh\" is not offered for model \"Gemini 4
/// Carbon\""), so the level never races the model change it belongs to.
#[test]
fn a_leveled_id_sets_its_base_then_its_level_once_agy_took_the_model() {
    let mut t = opened("1.5.27");
    let out = input(&mut t, DriverInput::SetModel { model: Some("gemini-4-carbon-low".into()) });
    assert_eq!(set_options(&out.lines), [("model".into(), "gemini-4-carbon".into())]);
    let after = model_set(&mut t, 3, "gemini-4-carbon", Some("high"));
    assert_eq!(set_options(&after), [("thought_level".into(), "low".into())]);
}

#[test]
fn an_effort_asked_while_a_model_change_is_unanswered_follows_it() {
    let mut t = opened("1.5.27");
    let out = input(&mut t, DriverInput::SetModel { model: Some("gemini-4-carbon".into()) });
    assert_eq!(set_options(&out.lines), [("model".into(), "gemini-4-carbon".into())]);
    let held = input(&mut t, DriverInput::SetEffort { effort: Some("low".into()) });
    assert!(set_options(&held.lines).is_empty(), "waits for the model: {:?}", held.lines);
    assert_eq!(set_options(&model_set(&mut t, 3, "gemini-4-carbon", Some("high"))), [("thought_level".into(), "low".into())]);
    let now = input(&mut t, DriverInput::SetEffort { effort: Some("high".into()) });
    assert_eq!(set_options(&now.lines), [("thought_level".into(), "high".into())], "no model pending: at once");
}

#[test]
fn a_start_on_a_leveled_pick_sets_its_base_and_level_unless_an_effort_is_named() {
    for (effort, level) in [(None, "low"), (Some("medium"), "medium")] {
        let (mut t, lines, _) = opened_on(spec(Some("gemini-4-carbon-low"), effort));
        assert_eq!(set_options(&lines), [("model".into(), "gemini-4-carbon".into())]);
        assert_eq!(set_options(&model_set(&mut t, 3, "gemini-4-carbon", Some("high"))), [("thought_level".into(), level.into())]);
    }

    let (_, lines, _) = opened_on(spec(Some("gemini-4-neon-high"), None));
    assert!(lines.is_empty(), "already on neon at high: {lines:?}");

    let (_, lines, _) = opened_on(spec(Some("gemini-4-neon"), Some("low")));
    assert_eq!(set_options(&lines), [("thought_level".into(), "low".into())]);
}

#[test]
fn a_start_on_a_model_without_levels_sets_no_level() {
    let (_, lines, _) = opened_on(spec(Some("gemini-pro-orchestrator-neon"), Some("low")));
    assert_eq!(set_options(&lines), [("model".into(), "gemini-pro-orchestrator-neon".into())], "Orchestrator has no thought_level");
}

fn prompts_sent(lines: &[String]) -> usize {
    parsed(lines).iter().filter(|l| l["method"] == "session/prompt").count()
}

/// The first turn runs at the picked model and level: its prompt waits for both changes agy answers.
#[test]
fn a_prompt_sent_during_a_model_change_waits_for_the_model_and_its_level() {
    let mut t = opened("1.5.27");
    input(&mut t, DriverInput::SetModel { model: Some("gemini-4-carbon".into()) });
    input(&mut t, DriverInput::SetEffort { effort: Some("low".into()) });
    let sent = input(&mut t, prompt("p1", "hi"));
    assert_eq!(prompts_sent(&sent.lines), 0, "the model change is unanswered: {:?}", sent.lines);
    let after_model = model_set(&mut t, 3, "gemini-4-carbon", Some("high"));
    assert_eq!(set_options(&after_model), [("thought_level".into(), "low".into())]);
    assert_eq!(prompts_sent(&after_model), 0, "the level is unanswered: {after_model:?}");
    assert_eq!(prompts_sent(&model_set(&mut t, 4, "gemini-4-carbon", Some("low"))), 1, "both answered: the prompt goes");

    let mut t = opened("1.5.27");
    input(&mut t, DriverInput::SetModel { model: Some("gemini-pro-orchestrator-neon".into()) });
    assert_eq!(prompts_sent(&input(&mut t, prompt("p1", "hi")).lines), 0);
    assert_eq!(prompts_sent(&model_set(&mut t, 3, "gemini-pro-orchestrator-neon", None)), 1, "no level queued: after the model");
}

#[test]
fn a_stop_cancels_a_prompt_still_waiting_for_a_model_change() {
    let mut t = opened("1.5.27");
    input(&mut t, DriverInput::SetModel { model: Some("gemini-4-carbon".into()) });
    input(&mut t, prompt("p1", "hi"));
    let stop = input(&mut t, DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    assert!(stop.events.iter().any(|e| matches!(e, ChatEvent::Prompt { stage: PromptStage::Cancelled, .. })), "{:?}", stop.events);
    assert_eq!(prompts_sent(&model_set(&mut t, 3, "gemini-4-carbon", Some("high"))), 0, "the cancelled prompt never goes");
}

/// Carbon at `low`, then Orchestrator before agy answered Carbon: `low` was Carbon's, and Orchestrator has no levels.
#[test]
fn a_second_model_change_drops_the_level_queued_for_the_first() {
    let mut t = opened("1.5.27");
    input(&mut t, DriverInput::SetModel { model: Some("gemini-4-carbon-low".into()) });
    input(&mut t, DriverInput::SetModel { model: Some("gemini-pro-orchestrator-neon".into()) });
    let first = model_set(&mut t, 3, "gemini-4-carbon", Some("high"));
    let second = model_set(&mut t, 4, "gemini-pro-orchestrator-neon", None);
    let levels: Vec<_> = set_options(&[first, second].concat()).into_iter().filter(|(id, _)| id == "thought_level").collect();
    assert!(levels.is_empty(), "no level against Orchestrator: {levels:?}");
}
