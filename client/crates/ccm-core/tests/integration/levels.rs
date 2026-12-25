//! Agy's models one row per model on the installed agy: a base model and an effort picked before the first send are
//! what the turn runs on, a base model set while hosted keeps the thinking level, and a leveled id stored before
//! levels collapsed sets its base and level. Only the first send is a model turn.

use std::collections::BTreeSet;

use ccm_domain::backend::chat::{Applied, ChatCommand, ChatEvent, ModelChoice};
use ccm_domain::{Event, Provider};

use crate::rig::Rig;
use crate::scenarios::OK;

/// The first settings at or after `from` that `done` accepts.
fn settled(rig: &mut Rig, from: usize, what: &str, done: impl Fn(&Applied) -> bool) -> Applied {
    let env = rig.chat_wait(from, what, |e| matches!(e, ChatEvent::Settings(a) if done(a)));
    let ChatEvent::Settings(applied) = env.event else { panic!("not a Settings") };
    applied
}

pub fn collapsed_model_and_effort() {
    let mut rig = Rig::new("agy levels", Provider::Agy);
    let from = rig.mark();
    let session = rig.session();
    rig.snapshot(&session);
    let at = rig.wait(from, "agy's models", |e| matches!(e, Event::ProviderInfo { info } if info.provider == Provider::Agy));
    let Event::ProviderInfo { info } = rig.seen[at].clone() else { panic!("not a ProviderInfo") };
    let ids: BTreeSet<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids.len(), info.models.len(), "one row per model: {:#?}", info.models);
    let mut leveled: Vec<&ModelChoice> = info.models.iter().filter(|m| m.efforts.len() >= 2 && !m.id.contains("neon")).collect();
    leveled.sort_by_key(|model| model.id != "gemini-4-carbon");
    let [first, second, ..] = leveled.as_slice() else { panic!("two models with levels: {:#?}", info.models) };
    let (model, effort) = (first.id.clone(), first.efforts[0].clone());

    let turn = rig.mark();
    rig.chat(ChatCommand::SetModel { model: Some(model.clone()) });
    rig.chat(ChatCommand::SetEffort { effort: Some(effort.clone()) });
    rig.prompt(OK);
    let end = rig.turn_end(turn);
    assert!(end.ok, "the turn failed: {:#?}", rig.chats(turn));
    rig.note_group();
    let started = rig.chat_wait(turn, "the reply's head", |e| matches!(e, ChatEvent::StreamStart { .. }));
    let ChatEvent::StreamStart { model: ran, effort: at_effort, .. } = started.event else { panic!("not a StreamStart") };
    assert_eq!((ran, at_effort), (Some(model.clone()), Some(effort.clone())), "the picked base model at the picked level");

    let moved = rig.mark();
    rig.chat(ChatCommand::SetModel { model: Some(second.id.clone()) });
    let kept = settled(&mut rig, moved, "the second model", |a| a.model.as_deref() == Some(second.id.as_str()));
    if second.efforts.contains(&effort) {
        assert_eq!(kept.effort.as_deref(), Some(effort.as_str()), "a base model keeps the thinking level: {second:?}");
    } else {
        assert!(kept.effort.as_ref().is_some_and(|e| second.efforts.contains(e)), "agy fits the level: {kept:?}, {second:?}");
    }

    let top = first.efforts.last().cloned().unwrap_or_default();
    let legacy = rig.mark();
    rig.chat(ChatCommand::SetModel { model: Some(format!("{model}-{top}")) });
    let applied = settled(&mut rig, legacy, "the leveled id's base and level", |a| {
        a.model.as_deref() == Some(model.as_str()) && a.effort.as_deref() == Some(top.as_str())
    });
    eprintln!("live: agy ran {model} at {effort}, then {} at {:?}, then {applied:?}", second.id, kept.effort);
    rig.finish();
}
