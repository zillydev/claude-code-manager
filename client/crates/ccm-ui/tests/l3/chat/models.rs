//! A new session's model menu before its first send: the provider's CLI is asked what it offers when the session first
//! shows, so ⌥P lists its models and a number saves the provider's default pick with no Send and no host; a menu open
//! while the CLI is asked fills in when it answers, and a CLI that cannot say keeps the empty line and is asked once.

use std::collections::BTreeMap;
use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::{FakeProbe, ScenarioData};
use ccm_domain::Provider;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{option_p, sends, until};
use crate::support::{click, data, press, runtime_on, settle};

const FOLDER: &str = "/fake/code/web-app";

fn has(rt: &Runtime<State>, key: &str) -> bool {
    rt.find(key).is_some()
}

/// `chat-start`, its CLIs answering a probe as `probes` says.
fn backend(probes: &[(Provider, FakeProbe)]) -> Arc<FakeBackend> {
    let probes: BTreeMap<Provider, FakeProbe> = probes.iter().cloned().collect();
    Arc::new(FakeBackend::from_data(ScenarioData { probes, ..data("chat-start") }))
}

/// A new `provider` session on its start screen, the caret in its box and ⌥P pressed.
fn menu_of_new(rt: &mut Runtime<State>, provider: Provider) {
    rt.update(|s, _| s.new_session(provider, FOLDER));
    settle(rt);
    click(rt, "composer");
    option_p(rt);
    settle(rt);
}

fn picked(backend: &FakeBackend, provider: Provider) -> Option<String> {
    backend.composer_doc().picks.get(&format!("default:{}", provider.as_str())).and_then(|p| p.model.clone())
}

#[test]
fn a_new_sessions_model_menu_lists_its_providers_models_before_any_send() {
    for (provider, first) in [(Provider::Claude, "claude-opus-4-5"), (Provider::Agy, "gemini-3-pro-high")] {
        let backend = backend(&[]);
        let mut rt = runtime_on(Arc::clone(&backend));
        menu_of_new(&mut rt, provider);
        assert!(has(&rt, "model-row-0") && !has(&rt, "model-empty"), "{provider:?} lists its models");
        press(&mut rt, Key::Text("1".into()), Mods::default());
        until(&mut rt, "the default pick is stored", |_| picked(&backend, provider).is_some());
        assert_eq!(picked(&backend, provider).as_deref(), Some(first));
        assert!(sends(&backend).is_empty() && !rt.state.chat().is_some_and(|c| c.hosted()), "no Send, no host");
        assert_eq!(backend.hooks().probes(), [provider]);
    }
}

#[test]
fn a_menu_opened_while_the_cli_is_asked_fills_in_when_it_answers() {
    let backend = backend(&[(Provider::Agy, FakeProbe::Hold)]);
    let mut rt = runtime_on(Arc::clone(&backend));
    menu_of_new(&mut rt, Provider::Agy);
    assert!(has(&rt, "model-empty"), "nothing to list yet");
    assert!(backend.hooks().answer_probe(Provider::Agy), "the probe was asked");
    until(&mut rt, "the models fill the open menu", |rt| rt.find("model-row-0").is_some());
    assert!(!has(&rt, "model-empty"));
    press(&mut rt, Key::Text("2".into()), Mods::default());
    until(&mut rt, "the pick is stored", |_| picked(&backend, Provider::Agy).is_some());
    assert_eq!(picked(&backend, Provider::Agy).as_deref(), Some("gemini-3-flash"));
}

#[test]
fn a_cli_that_cannot_say_keeps_the_empty_line_and_is_asked_once() {
    let backend = backend(&[(Provider::Agy, FakeProbe::Fail("Antigravity is signed out".into()))]);
    let mut rt = runtime_on(Arc::clone(&backend));
    menu_of_new(&mut rt, Provider::Agy);
    assert!(has(&rt, "model-empty") && !has(&rt, "model-row-0"));
    press(&mut rt, Key::Escape, Mods::default());
    menu_of_new(&mut rt, Provider::Agy);
    assert!(has(&rt, "model-empty"), "the second session's menu is empty too");
    assert_eq!(backend.hooks().probes(), [Provider::Agy], "asked once, not on every showing");
}
