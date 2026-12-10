//! Asking a CLI what it offers before any session of it runs: once per provider when a window shows a session no host
//! runs and nothing cached lists its provider's models, in the provider's own folder with a host's environment and
//! none of its flags; the answer fills only what no CLI reported, is saved, and reaches the windows as
//! `Event::ProviderInfo`. A provider that could not say is asked again only after a Settings change.

use ccm_core::driver::DriverError;
use ccm_core::hosts::Cli;
use ccm_core::persist::InfoStore;
use ccm_domain::Event;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, ModelChoice};
use ccm_domain::session::Provider;

use super::script::{Factory, next};
use super::{Harness, claude_info, snapshot};
use crate::MAIN;

fn agy_models() -> ChatInfo {
    let model = ModelChoice {
        id: "gemini-4-neon-high".into(),
        label: "Gemini 4 Neon (High)".into(),
        efforts: Vec::new(),
        description: None,
        resolved: None,
        default_effort: None,
    };
    ChatInfo { provider: Provider::Agy, models: vec![model], ..ChatInfo::default() }
}

fn provider_infos(h: &mut Harness) -> Vec<ChatInfo> {
    h.drain().iter().filter_map(|e| if let Event::ProviderInfo { info } = e { Some(info.clone()) } else { None }).collect()
}

#[test]
fn a_cold_snapshot_asks_each_provider_once_and_caches_what_it_says() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let (one, two, agy) = (h.session(Provider::Claude), h.session(Provider::Claude), h.session(Provider::Agy));
    assert_eq!(snapshot(&mut h, &one).info, None, "nothing cached yet");
    snapshot(&mut h, &two);
    let asked: Vec<Provider> = factory.probes().into_iter().map(|(p, _)| p).collect();
    assert_eq!(asked, [Provider::Claude], "one ask while it is out");

    factory.answer(Ok(ChatInfo { session: Some(one.clone()), ..claude_info() }));
    let said = h.until("the provider's info", |e| matches!(e, Event::ProviderInfo { .. }));
    assert_eq!(said, Event::ProviderInfo { info: claude_info() }, "without a session");
    let saved = InfoStore::new(h.dir.path().join("chat-info.rune.json")).load().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(saved.get(&Provider::Claude), Some(&claude_info()), "kept for the next run");
    assert_eq!(snapshot(&mut h, &two).info, Some(claude_info()));
    assert!(factory.probes().is_empty(), "a cache with models is never asked again");
    assert!(started.try_recv().is_err(), "asking starts no host");

    snapshot(&mut h, &agy);
    let asked: Vec<Provider> = factory.probes().into_iter().map(|(p, _)| p).collect();
    assert_eq!(asked, [Provider::Agy], "each provider is asked for itself");
}

#[test]
fn a_probe_fills_only_what_no_cli_reported() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let (cold, hosted) = (h.session(Provider::Claude), h.session(Provider::Claude));
    snapshot(&mut h, &cold);
    h.send(&hosted, MAIN, "hi");
    next(&started).say(ChatEvent::Info { info: claude_info() });
    h.until("the host's info for the rest", |e| *e == Event::ProviderInfo { info: claude_info() });
    let model = ModelChoice {
        id: "probed".into(),
        label: "Probed".into(),
        efforts: Vec::new(),
        description: None,
        resolved: None,
        default_effort: None,
    };
    factory.answer(Ok(ChatInfo { models: vec![model], ..claude_info() }));
    assert_eq!(snapshot(&mut h, &cold).info, Some(claude_info()), "the CLI's own list stays");
    assert_eq!(provider_infos(&mut h).len(), 1, "the late answer changed nothing");

    let (cold, hosted) = (h.session(Provider::Agy), h.session(Provider::Agy));
    h.send(&hosted, MAIN, "hi");
    let modes = ChatInfo { provider: Provider::Agy, modes: vec!["plan".into()], ..ChatInfo::default() };
    next(&started).say(ChatEvent::Info { info: modes.clone() });
    h.until("agy's modes", |e| *e == Event::ProviderInfo { info: modes.clone() });
    snapshot(&mut h, &cold);
    factory.answer(Ok(agy_models()));
    let filled = ChatInfo { modes: modes.modes, ..agy_models() };
    h.until("agy's models beside its modes", |e| *e == Event::ProviderInfo { info: filled.clone() });
}

#[test]
fn a_failed_probe_waits_for_a_settings_change() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    snapshot(&mut h, &s);
    factory.answer(Err(DriverError::Spawn("Antigravity is signed out".into())));
    snapshot(&mut h, &s);
    assert!(factory.probes().is_empty(), "not asked again on every showing");
    assert!(provider_infos(&mut h).is_empty());

    h.hosts.configure(|launch| launch.agy_config.binary_path = "/opt/agy".into());
    snapshot(&mut h, &s);
    assert_eq!(factory.probes().len(), 1, "asked again once Settings changed");
    factory.answer(Ok(agy_models()));
    h.until("the models", |e| *e == Event::ProviderInfo { info: agy_models() });
}

#[test]
fn an_answer_listing_no_models_is_asked_once() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    snapshot(&mut h, &s);
    factory.answer(Ok(ChatInfo { models: Vec::new(), ..claude_info() }));
    snapshot(&mut h, &s);
    assert!(factory.probes().is_empty(), "an empty list fails like no answer, so showing it again asks nothing");
    assert!(provider_infos(&mut h).is_empty(), "nothing cached");
}

#[test]
fn a_hosted_session_and_a_quit_never_probe() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let (hosted, cold) = (h.session(Provider::Claude), h.session(Provider::Claude));
    h.send(&hosted, MAIN, "hi");
    let _host = next(&started);
    snapshot(&mut h, &hosted);
    assert!(factory.probes().is_empty(), "a running host says what it offers itself");

    snapshot(&mut h, &cold);
    assert_eq!(factory.probes().len(), 1);
    h.hosts.shutdown();
    factory.answer(Ok(claude_info()));
    assert!(provider_infos(&mut h).is_empty(), "an answer after the quit is dropped");
}

#[test]
fn the_probe_spec_is_scrubbed_and_runs_in_the_providers_own_folder() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::with(factory.clone(), |launch, dir| {
        let cli = |program: &str| Cli {
            program: program.into(),
            args: vec!["--stand-in".into()],
            env: vec![("A".into(), "1".into())],
            env_remove: vec!["CLAUDECODE".into()],
        };
        (launch.claude, launch.agy, launch.codex) = (cli("claude"), cli("agy"), cli("codex"));
        launch.codex_home = dir.join("codex");
        launch.claude_config_dir = Some(dir.join("claude"));
        launch.claude_skip_permissions = true;
        (launch.agy_config.auto_approve, launch.agy_config.sandbox, launch.agy_config.execution_mode) = (true, true, "plan".into());
    });
    h.window(MAIN);
    let (claude, agy, codex) = (h.session(Provider::Claude), h.session(Provider::Agy), h.session(Provider::Codex));
    snapshot(&mut h, &claude);
    snapshot(&mut h, &agy);
    snapshot(&mut h, &codex);
    let dir = h.dir.path().to_path_buf();
    let specs = factory.probes();
    let [(Provider::Claude, claude), (Provider::Agy, agy), (Provider::Codex, codex)] = specs.as_slice() else { panic!("{specs:?}") };
    assert_eq!((&claude.cwd, &agy.cwd), (&dir.join("claude"), &dir.join("agy")), "never a session's folder");
    let config = ("CLAUDE_CONFIG_DIR".to_owned(), dir.join("claude").display().to_string());
    assert_eq!(claude.env, [("A".to_owned(), "1".to_owned()), config], "a probe runs no tools, so it takes no bypass");
    assert_eq!(agy.env, [("A".to_owned(), "1".to_owned()), ("HOME".to_owned(), dir.join("agy").display().to_string())]);
    assert_eq!(codex.cwd, dir.join("codex"), "Codex's own home");
    assert_eq!(codex.env, [("A".to_owned(), "1".to_owned()), ("CODEX_HOME".to_owned(), dir.join("codex").display().to_string())]);
    for spec in [claude, agy, codex] {
        assert_eq!((&spec.program_args, &spec.env_remove), (&vec!["--stand-in".to_owned()], &vec!["CLAUDECODE".to_owned()]));
        assert_eq!((spec.resume, &spec.model, &spec.effort, &spec.mode), (false, &None, &None, &None), "no host's flags");
    }
}

#[test]
fn a_cached_default_model_outlives_a_report_that_names_none() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let (cold, first, second) = (h.session(Provider::Claude), h.session(Provider::Claude), h.session(Provider::Claude));
    h.send(&first, MAIN, "hi");
    let said = ChatInfo { default_model: Some("claude-opus-5-5".into()), ..claude_info() };
    next(&started).say(ChatEvent::Info { info: said.clone() });
    h.until("the default", |e| *e == Event::ProviderInfo { info: said.clone() });
    h.send(&second, MAIN, "hi");
    let commands = ChatInfo { version: Some("2.1.337".into()), ..claude_info() };
    next(&started).say(ChatEvent::Info { info: commands.clone() });
    let kept = ChatInfo { default_model: said.default_model.clone(), ..commands };
    h.until("the new version beside the default", |e| *e == Event::ProviderInfo { info: kept.clone() });
    assert_eq!(snapshot(&mut h, &cold).info.and_then(|i| i.default_model), said.default_model, "a never-hosted session's chip names it");
}

/// An upgrade's first run: the cache a previous version saved lists Claude's aliases without the model they run, so
/// the chip would read a bare `Opus`. It shows until Claude is asked again, once, and the answer's models replace it.
#[test]
fn a_cache_from_before_resolved_aliases_is_shown_then_asked_again_once() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    let alias = |resolved: Option<&str>| ModelChoice {
        id: "opus".into(),
        label: "Opus".into(),
        efforts: vec!["high".into()],
        description: None,
        resolved: resolved.map(Into::into),
        default_effort: None,
    };
    let old = ChatInfo { models: vec![alias(None)], default_model: Some("claude-opus-5-5".into()), ..claude_info() };
    let store = InfoStore::new(h.dir.path().join("chat-info.rune.json"));
    store.save(&[(Provider::Claude, old.clone()), (Provider::Agy, agy_models())].into()).unwrap_or_else(|e| panic!("{e}"));
    h.hosts.load_infos();
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    assert_eq!(snapshot(&mut h, &s).info, Some(old.clone()), "the old list shows meanwhile");
    let asked: Vec<Provider> = factory.probes().into_iter().map(|(p, _)| p).collect();
    assert_eq!(asked, [Provider::Claude], "Claude is asked again; Agy's cache stands");

    let new = ChatInfo { models: vec![alias(Some("claude-opus-5-5"))], ..claude_info() };
    factory.answer(Ok(new.clone()));
    let fresh = ChatInfo { models: new.models, ..old };
    h.until("the resolved rows", |e| *e == Event::ProviderInfo { info: fresh.clone() });
    snapshot(&mut h, &s);
    assert!(factory.probes().is_empty(), "asked once");
    assert_eq!(store.load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude), Some(&fresh), "saved for the next start");
}

/// A host whose CLI could not list its models (Codex's `model/list` failed) reports none: the models known for its
/// provider stay, for its own windows, the cache and every session standing in with it.
#[test]
fn a_report_that_lists_no_models_keeps_the_ones_known() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let (cold, first, second) = (h.session(Provider::Claude), h.session(Provider::Claude), h.session(Provider::Claude));
    h.send(&first, MAIN, "hi");
    next(&started).say(ChatEvent::Info { info: claude_info() });
    h.until("the models", |e| *e == Event::ProviderInfo { info: claude_info() });
    h.send(&second, MAIN, "hi");
    let bare = ChatInfo { models: Vec::new(), version: Some("2.1.337".into()), ..claude_info() };
    next(&started).say(ChatEvent::Info { info: bare.clone() });
    let heard = h.chat_until(&second, "the host's info", |e| matches!(e, ChatEvent::Info { .. }));
    let ChatEvent::Info { info } = heard.event else { panic!("not info") };
    assert_eq!(info.models, claude_info().models, "the session's windows keep the models");
    assert_eq!(snapshot(&mut h, &second).info.map(|i| i.models), Some(claude_info().models));
    assert_eq!(snapshot(&mut h, &cold).info.map(|i| i.models), Some(claude_info().models), "the cache keeps them");
}
