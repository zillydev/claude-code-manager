//! Asking a CLI what it offers before any session of it runs: once per provider when a window shows a session no host
//! runs and nothing this run listed its provider's models (a list read from disk is shown meanwhile), in the provider's
//! own folder with a host's environment and none of its flags; the answer fills only what no CLI reported this run, is
//! saved, and reaches the windows as `Event::ProviderInfo`. A provider that could not say is asked again only after a Settings change.

use ccm_core::driver::DriverError;
use ccm_core::hosts::Cli;
use ccm_core::opencode::Home;
use ccm_core::persist::InfoStore;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, ChatInfo, ModelChoice};
use ccm_domain::session::Provider;
use ccm_domain::{Command, Event};

use super::script::{Factory, next};
use super::{Harness, claude_info, snapshot};
use crate::MAIN;

fn agy_models() -> ChatInfo {
    let model = ModelChoice {
        id: "gemini-4-neon-high".into(),
        label: "Gemini 4 Neon (High)".into(),
        efforts: Vec::new(),
        ..ModelChoice::default()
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
    let saved = InfoStore::new(h.dir.path().join("chat-info.json")).load().unwrap_or_else(|e| panic!("{e}"));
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
    let model = ModelChoice { id: "probed".into(), label: "Probed".into(), efforts: Vec::new(), ..ModelChoice::default() };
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
        (launch.claude, launch.agy, launch.codex, launch.opencode) = (cli("claude"), cli("agy"), cli("codex"), cli("opencode"));
        let folders = dir.join("opencode");
        launch.opencode_home = Some(Home { db: folders.join("my.db"), data: folders.clone(), state: folders.clone(), config: folders });
        launch.codex_home = dir.join("codex");
        launch.home = Some(dir.join("home"));
        launch.claude_config_dir = Some(dir.join("claude"));
        launch.claude_skip_permissions = true;
        (launch.agy_config.auto_approve, launch.agy_config.sandbox, launch.agy_config.execution_mode) = (true, true, "plan".into());
    });
    h.window(MAIN);
    for provider in [Provider::Claude, Provider::Agy, Provider::Codex, Provider::OpenCode] {
        let session = h.session(provider);
        snapshot(&mut h, &session);
    }
    let dir = h.dir.path().to_path_buf();
    let specs = factory.probes();
    let [(Provider::Claude, claude), (Provider::Agy, agy), (Provider::Codex, codex), (Provider::OpenCode, opencode)] = specs.as_slice()
    else {
        panic!("{specs:?}")
    };
    assert_eq!((&claude.cwd, &agy.cwd), (&dir.join("claude"), &dir.join("agy")), "never a session's folder");
    let config = ("CLAUDE_CONFIG_DIR".to_owned(), dir.join("claude").display().to_string());
    assert_eq!(claude.env, [("A".to_owned(), "1".to_owned()), config], "a probe runs no tools, so it takes no bypass");
    assert_eq!(agy.env, [("A".to_owned(), "1".to_owned()), ("HOME".to_owned(), dir.join("agy").display().to_string())]);
    assert_eq!(codex.cwd, dir.join("codex"), "Codex's own home");
    assert_eq!(codex.env, [("A".to_owned(), "1".to_owned()), ("CODEX_HOME".to_owned(), dir.join("codex").display().to_string())]);
    assert_eq!(opencode.cwd, dir.join("home"), "OpenCode's own folders are missing until it first runs");
    assert_eq!(opencode.env, [("A".to_owned(), "1".to_owned())]);
    for spec in [claude, agy, codex, opencode] {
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

fn model(id: &str) -> ModelChoice {
    ModelChoice { id: id.into(), label: id.into(), efforts: Vec::new(), resolved: Some(id.into()), ..ModelChoice::default() }
}

fn codex_models(ids: &[&str]) -> ChatInfo {
    ChatInfo { provider: Provider::Codex, models: ids.iter().map(|id| model(id)).collect(), ..ChatInfo::default() }
}

/// A run that starts from `chat-info.json`: Claude's saved list (with `default_model` and a version beside it),
/// Agy's and Codex's, all read before the first window shows.
fn from_disk(factory: &std::sync::Arc<Factory>) -> (Harness, InfoStore, ChatInfo) {
    let h = Harness::new(factory.clone());
    let old = ChatInfo {
        models: vec![model("claude-opus-5-5")],
        default_model: Some("claude-opus-5-5".into()),
        version: Some("2.1.300".into()),
        ..claude_info()
    };
    let store = InfoStore::new(h.dir.path().join("chat-info.json"));
    let saved = [(Provider::Claude, old.clone()), (Provider::Agy, agy_models()), (Provider::Codex, codex_models(&["gpt-6.2"]))];
    store.save(&saved.into()).unwrap_or_else(|e| panic!("{e}"));
    h.hosts.load_infos();
    (h, store, old)
}

/// A list read from disk is a previous run's: it shows at once, and the first time a window needs its provider this
/// run that CLI is asked again, once, so a model released since appears; the answer's models replace the list and
/// the rest of the cache stays.
#[test]
fn a_cache_read_at_start_is_shown_then_asked_again_once_per_run() {
    let (factory, _started) = Factory::new();
    let (mut h, store, old) = from_disk(&factory);
    h.window(MAIN);
    let (s, other) = (h.session(Provider::Claude), h.session(Provider::Claude));
    assert_eq!(snapshot(&mut h, &s).info, Some(old.clone()), "the cached list shows meanwhile");
    snapshot(&mut h, &other);
    let asked: Vec<Provider> = factory.probes().into_iter().map(|(p, _)| p).collect();
    assert_eq!(asked, [Provider::Claude], "Claude is asked once; Agy is not needed yet");

    let new = ChatInfo { models: vec![model("claude-opus-5-5"), model("claude-opus-6")], ..claude_info() };
    factory.answer(Ok(new.clone()));
    let fresh = ChatInfo { models: new.models, ..old };
    h.until("the new model", |e| *e == Event::ProviderInfo { info: fresh.clone() });
    snapshot(&mut h, &s);
    assert!(factory.probes().is_empty(), "asked once per run");
    assert_eq!(store.load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude), Some(&fresh), "saved for the next start");

    let agy = h.session(Provider::Agy);
    assert!(snapshot(&mut h, &agy).info.is_some_and(|i| !i.models.is_empty()), "Agy's cached list shows meanwhile");
    let asked: Vec<Provider> = factory.probes().into_iter().map(|(p, _)| p).collect();
    assert_eq!(asked, [Provider::Agy], "each cached provider is asked when first needed");
}

/// A run whose refresh fails keeps the list it read, and asks again only after a Settings change.
#[test]
fn a_failed_refresh_keeps_the_cached_list_until_a_settings_change() {
    let (factory, _started) = Factory::new();
    let (mut h, _store, old) = from_disk(&factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    snapshot(&mut h, &s);
    let heard = provider_infos(&mut h).len();
    factory.answer(Err(DriverError::Spawn("Claude is signed out".into())));
    assert_eq!(snapshot(&mut h, &s).info, Some(old.clone()), "the cached list stays");
    assert!(factory.probes().is_empty(), "not asked again on every showing");
    assert_eq!(provider_infos(&mut h).len(), heard, "a failure changes nothing");

    h.hosts.configure(|launch| launch.claude_skip_permissions = true);
    snapshot(&mut h, &s);
    assert_eq!(factory.probes().len(), 1, "asked again once Settings changed");
    let new = ChatInfo { models: vec![model("claude-opus-6")], ..claude_info() };
    factory.answer(Ok(new.clone()));
    let fresh = ChatInfo { models: new.models, ..old };
    h.until("the refreshed list", |e| *e == Event::ProviderInfo { info: fresh.clone() });
}

/// A host that reports while the refresh is out is newer than the refresh's answer, which then changes nothing.
#[test]
fn a_late_refresh_never_replaces_a_hosts_newer_list() {
    let (factory, started) = Factory::new();
    let (mut h, _store, _old) = from_disk(&factory);
    h.window(MAIN);
    let (cold, hosted) = (h.session(Provider::Claude), h.session(Provider::Claude));
    snapshot(&mut h, &cold);
    assert_eq!(factory.probes().len(), 1);
    h.send(&hosted, MAIN, "hi");
    let live = ChatInfo { models: vec![model("claude-opus-6"), model("claude-sonnet-6")], ..claude_info() };
    next(&started).say(ChatEvent::Info { info: live.clone() });
    let kept = ChatInfo { default_model: Some("claude-opus-5-5".into()), ..live };
    h.until("the host's list", |e| *e == Event::ProviderInfo { info: kept.clone() });
    let heard = provider_infos(&mut h).len();

    factory.answer(Ok(ChatInfo { models: vec![model("claude-opus-5-5")], ..claude_info() }));
    assert_eq!(snapshot(&mut h, &cold).info, Some(kept), "the host's list stays");
    assert_eq!(provider_infos(&mut h).len(), heard, "the late answer changed nothing");
    assert!(factory.probes().is_empty(), "nor asks again");
}

/// A live Codex whose `model/list` failed reports no models and borrows the ones read from disk: that list is still a
/// previous run's, so the refresh still runs and its answer still shows, whether the host spoke before or after the ask.
#[test]
fn a_live_report_listing_no_models_leaves_the_refresh_to_run() {
    for asked_first in [false, true] {
        let (factory, started) = Factory::new();
        let (mut h, _store, _old) = from_disk(&factory);
        h.window(MAIN);
        let (cold, hosted) = (h.session(Provider::Codex), h.minted(Provider::Codex));
        if asked_first {
            snapshot(&mut h, &cold);
        }
        h.send(&hosted, MAIN, "hi");
        let bare = ChatInfo { version: Some("0.200.0".into()), ..codex_models(&[]) };
        next(&started).say(ChatEvent::Info { info: bare.clone() });
        let borrowed = ChatInfo { models: codex_models(&["gpt-6.2"]).models, ..bare };
        h.until("the host's version beside the cached list", |e| *e == Event::ProviderInfo { info: borrowed.clone() });
        snapshot(&mut h, &cold);
        let asked: Vec<Provider> = factory.probes().into_iter().map(|(p, _)| p).collect();
        assert_eq!(asked, [Provider::Codex], "asked once (asked first: {asked_first})");

        factory.answer(Ok(codex_models(&["gpt-6.2", "gpt-6.3-astra"])));
        let fresh = ChatInfo { models: codex_models(&["gpt-6.2", "gpt-6.3-astra"]).models, ..borrowed };
        h.until("the refreshed list", |e| *e == Event::ProviderInfo { info: fresh.clone() });
        assert_eq!(snapshot(&mut h, &cold).info, Some(fresh), "asked first: {asked_first}");
    }
}

/// A refresh's answer that names the default model (Claude's `get_settings` with no `--model`) brings it beside the
/// new list; one that names none keeps the cached default. A session's own pick is its own and stays.
#[test]
fn a_refresh_takes_the_default_it_names_and_leaves_a_sessions_pick() {
    let (factory, _started) = Factory::new();
    let (mut h, _store, old) = from_disk(&factory);
    h.window(MAIN);
    let (picked, cold) = (h.session(Provider::Claude), h.session(Provider::Claude));
    snapshot(&mut h, &picked);
    h.chat(&picked, MAIN, ChatCommand::SetModel { model: Some("claude-opus-5-5".into()) });
    let new = ChatInfo { models: vec![model("claude-opus-6")], default_model: Some("claude-opus-6".into()), ..claude_info() };
    factory.answer(Ok(new.clone()));
    let fresh = ChatInfo { models: new.models, default_model: new.default_model, ..old };
    h.until("the new list and default", |e| *e == Event::ProviderInfo { info: fresh.clone() });
    assert_eq!(snapshot(&mut h, &cold).info, Some(fresh.clone()), "an unpicked session's chip names the new default");
    let kept = snapshot(&mut h, &picked);
    assert_eq!((kept.settings.model.as_deref(), kept.info), (Some("claude-opus-5-5"), Some(fresh)), "the pick stays");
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

fn opencode_models() -> ChatInfo {
    ChatInfo { provider: Provider::OpenCode, models: vec![model("stub/m")], ..ChatInfo::default() }
}

fn on_opencode(factory: &std::sync::Arc<Factory>) -> Harness {
    let mut h = Harness::with(factory.clone(), |launch, dir| {
        let folders = dir.join("opencode");
        launch.opencode_home = Some(Home { db: folders.join("my.db"), data: folders.clone(), state: folders.clone(), config: folders });
        launch.home = Some(dir.join("home"));
    });
    h.window(MAIN);
    h
}

/// OpenCode's lists come from a background service of the user's, which runs old work as it starts: only their choice of
/// OpenCode may start it, and one that did not run may run by the next showing.
#[test]
fn only_choosing_opencode_may_start_its_service_and_a_session_shown_asks_again() {
    let (factory, _started) = Factory::new();
    let mut h = on_opencode(&factory);
    let asked = |factory: &Factory| factory.probes().into_iter().map(|(p, spec)| (p, spec.start_service)).collect::<Vec<_>>();
    let listed = h.session(Provider::OpenCode);
    for why in [DriverError::NotRunning, DriverError::Refused("OpenCode 2.6 or later is needed; its service runs 2.5.".into())] {
        snapshot(&mut h, &listed);
        snapshot(&mut h, &listed);
        assert_eq!(asked(&factory), [(Provider::OpenCode, false)], "one ask while it is out");
        factory.answer(Err(why));
    }
    snapshot(&mut h, &listed);
    h.cmd(Command::ChooseProvider { provider: Provider::OpenCode });
    assert_eq!(asked(&factory), [(Provider::OpenCode, false), (Provider::OpenCode, true)], "the ask that is out starts nothing");
    factory.answer(Err(DriverError::NotRunning));
    factory.answer(Ok(opencode_models()));
    h.until("the models", |e| *e == Event::ProviderInfo { info: opencode_models() });
    for provider in Provider::ALL {
        h.cmd(Command::ChooseProvider { provider });
    }
    assert_eq!(asked(&factory), [], "a list known needs no service, and no other CLI has one");
}

#[test]
fn a_list_saved_by_an_earlier_run_needs_no_service() {
    let (factory, _started) = Factory::new();
    let mut h = on_opencode(&factory);
    let store = InfoStore::new(h.dir.path().join("chat-info.json"));
    store.save(&[(Provider::OpenCode, opencode_models())].into()).unwrap();
    h.hosts.load_infos();
    let session = h.minted(Provider::OpenCode);
    h.cmd(Command::ChooseProvider { provider: Provider::OpenCode });
    assert!(factory.probes().is_empty());
    assert_eq!(snapshot(&mut h, &session).info, Some(opencode_models()));
    assert!(factory.probes().iter().all(|(_, spec)| !spec.start_service), "a running one is asked for a newer list");
}
