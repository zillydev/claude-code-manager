//! A session `NewSession` minted runs on no provider until `SetProvider` names one: a send before that is refused with
//! its prompt handed back, `SetProvider` is taken only until a host has run for the session, and showing it asks both
//! providers what they offer. No host ever starts on a provider discovery or `SetProvider` did not give.

use std::collections::BTreeMap;

use ccm_core::hosts::{NO_PROVIDER, PROVIDER_FIXED};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::{Command, Event};
use proptest::prelude::*;

use super::script::{Factory, next};
use super::{Harness, claude_info, path, snapshot};
use crate::MAIN;

/// A session `NewSession` minted in the work folder, with no provider.
fn unborn(h: &mut Harness) -> SessionId {
    h.cmd(Command::NewSession { cwd: path(&h.work()), ask: 1 });
    let Event::SessionCreated { session, .. } = h.until("the new session", |e| matches!(e, Event::SessionCreated { .. })) else {
        panic!("not a SessionCreated")
    };
    session
}

fn set_provider(h: &mut Harness, s: &SessionId, provider: Provider) {
    h.chat(s, MAIN, ChatCommand::SetProvider { provider });
}

#[test]
fn a_send_before_any_provider_is_refused_and_its_prompt_comes_back() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = unborn(&mut h);
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("opus".into()) });
    h.send(&s, MAIN, "hello there");
    let refused = [("set model".to_owned(), NO_PROVIDER.to_owned()), ("send".to_owned(), NO_PROVIDER.to_owned())];
    assert_eq!(h.refusals(&s), refused);
    assert_eq!(h.returned_texts(&s), ["hello there"], "the prompt goes back to the box that sent it");
    assert!(started.try_recv().is_err(), "no host starts with no provider");

    set_provider(&mut h, &s, Provider::Claude);
    h.send(&s, MAIN, "hello again");
    let host = next(&started);
    assert_eq!((host.provider, &host.spec.session), (Provider::Claude, &s));
    assert_eq!(host.spec.cwd, h.work(), "the folder NewSession was given");
}

#[test]
fn the_provider_set_last_before_the_first_send_is_the_one_its_host_runs() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = unborn(&mut h);
    set_provider(&mut h, &s, Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("opus".into()) });
    set_provider(&mut h, &s, Provider::Agy);
    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("gemini-4-neon".into()) });
    h.send(&s, MAIN, "hi");
    let host = next(&started);
    assert_eq!(host.provider, Provider::Agy);
    assert_eq!(host.spec.model.as_deref(), Some("gemini-4-neon"), "what Claude was to run on went with it");
    assert!(h.refusals(&s).is_empty(), "{:?}", h.refusals(&s));
}

#[test]
fn a_provider_is_refused_once_a_host_ran_and_for_a_listed_session() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.minted(Provider::Claude);
    h.send(&s, MAIN, "hi");
    let host = next(&started);
    set_provider(&mut h, &s, Provider::Agy);
    assert_eq!(h.refusals(&s), [("set provider".to_owned(), PROVIDER_FIXED.to_owned())]);
    host.crash();
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    set_provider(&mut h, &s, Provider::Agy);
    assert_eq!(h.refusals(&s).len(), 2, "its CLI ran, so its provider stays after the host is gone");
    h.send(&s, MAIN, "again");
    assert_eq!(next(&started).provider, Provider::Claude);

    let listed = h.session(Provider::Agy);
    set_provider(&mut h, &listed, Provider::Claude);
    assert_eq!(h.refusals(&listed), [("set provider".to_owned(), PROVIDER_FIXED.to_owned())]);
    h.send(&listed, MAIN, "hi");
    assert_eq!(next(&started).provider, Provider::Agy);
}

#[test]
fn showing_an_unborn_session_hears_every_providers_offer() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let s = unborn(&mut h);
    assert_eq!(snapshot(&mut h, &s).info, None, "no provider, so no info of its own");
    let asked: Vec<Provider> = factory.probes().into_iter().map(|(p, _)| p).collect();
    assert_eq!(asked, Provider::ALL, "any may run it");
    factory.answer(Ok(claude_info()));
    h.until("Claude's offer", |e| *e == Event::ProviderInfo { info: claude_info() });

    let other = unborn(&mut h);
    snapshot(&mut h, &other);
    h.until("Claude's cached offer, again", |e| *e == Event::ProviderInfo { info: claude_info() });
    assert_eq!(factory.probes().len(), 2, "only agy and codex, still out, are asked: once");
    assert!(started.try_recv().is_err(), "asking starts no host");
}

/// One step a window or discovery takes, on session `at` of those made so far.
#[derive(Clone, Debug)]
enum Step {
    Mint,
    SetProvider { at: usize, provider: Provider },
    SetModel { at: usize },
    Send { at: usize },
    Snapshot { at: usize },
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let provider = prop_oneof![Just(Provider::Claude), Just(Provider::Agy)];
    let step = prop_oneof![
        Just(Step::Mint),
        (0..4usize, provider).prop_map(|(at, provider)| Step::SetProvider { at, provider }),
        (0..4usize).prop_map(|at| Step::SetModel { at }),
        (0..4usize).prop_map(|at| Step::Send { at }),
        (0..4usize).prop_map(|at| Step::Snapshot { at }),
    ];
    prop::collection::vec(step, 1..24)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Every host starts on the provider discovery or the last `SetProvider` before the session's first host gave it,
    /// and none starts for a session no provider was given.
    #[test]
    fn a_host_runs_only_on_a_provider_discovery_or_set_provider_gave(steps in steps()) {
        let (factory, started) = Factory::new();
        let mut h = Harness::new(factory);
        h.window(MAIN);
        let listed = h.session(Provider::Agy);
        let mut sessions = vec![listed.clone()];
        // The model: the provider each session was given, and those a host started for (whose provider is fixed).
        let mut given = BTreeMap::from([(listed, Provider::Agy)]);
        let mut hosted = std::collections::BTreeSet::new();
        for step in steps {
            match step {
                Step::Mint => sessions.push(unborn(&mut h)),
                Step::SetProvider { at, provider } => {
                    let Some(s) = sessions.get(at).cloned() else { continue };
                    set_provider(&mut h, &s, provider);
                    if !hosted.contains(&s) && sessions[0] != s {
                        given.insert(s, provider);
                    }
                }
                Step::SetModel { at } => {
                    let Some(s) = sessions.get(at).cloned() else { continue };
                    h.chat(&s, MAIN, ChatCommand::SetModel { model: Some("m".into()) });
                }
                Step::Snapshot { at } => {
                    let Some(s) = sessions.get(at).cloned() else { continue };
                    snapshot(&mut h, &s);
                }
                Step::Send { at } => {
                    let Some(s) = sessions.get(at).cloned() else { continue };
                    h.send(&s, MAIN, "hi");
                    let host = started.try_recv().ok();
                    match (given.get(&s), hosted.contains(&s)) {
                        (Some(provider), false) => {
                            let host = host.unwrap_or_else(|| panic!("no host started for {s}"));
                            prop_assert_eq!((host.provider, &host.spec.session), (*provider, &s));
                            hosted.insert(s);
                        }
                        (_, true) => prop_assert!(host.is_none(), "its running host takes the prompt"),
                        (None, false) => {
                            prop_assert!(host.is_none(), "a host started for {s}, which no provider was given");
                            let refusals = h.refusals(&s);
                            prop_assert_eq!(refusals.last().map(|(_, why)| why.as_str()), Some(NO_PROVIDER));
                        }
                    }
                }
            }
        }
        prop_assert!(started.try_recv().is_err(), "every host started on a send");
        for s in sessions.iter().filter(|s| !given.contains_key(*s)) {
            let kept = h.chats(s).into_iter().filter(|e| matches!(e, ChatEvent::Settings(_))).count();
            prop_assert_eq!(kept, 0, "a setting for a session with no provider is refused, never kept");
        }
    }
}

/// A window that sent the first prompt under the minted id may still name it after the CLI rekeyed the session to its
/// own id (Codex's `thread/start`, agy's `session/new`): every command it sends under the minted id reaches the host.
#[test]
fn commands_under_the_minted_id_reach_the_host_after_its_rekey() {
    use ccm_core::driver::DriverInput;
    use ccm_domain::backend::chat::{ChatInfo, PromptStage, RunState};

    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let minted = h.minted(Provider::Codex);
    let first = h.send(&minted, MAIN, "first");
    let host = next(&started);
    let codex = SessionId::new("01a25fdd-62ae-7000-8000-000000000001").unwrap_or_else(|e| panic!("{e}"));
    host.say(ChatEvent::Info { info: ChatInfo { provider: Provider::Codex, session: Some(codex.clone()), ..ChatInfo::default() } });
    h.until("the rekey", |e| matches!(e, Event::SessionRekeyed { to, .. } if *to == codex));
    host.say(ChatEvent::Prompt { prompt: first, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    h.chat(&minted, MAIN, ChatCommand::SetModel { model: Some("gpt-6.2-astra".into()) });
    h.chat(&minted, MAIN, ChatCommand::Stop);
    let inputs = host.inputs();
    assert!(inputs.iter().any(|i| matches!(i, DriverInput::SetModel { model: Some(m) } if m == "gpt-6.2-astra")), "{inputs:?}");
    assert!(matches!(inputs.last(), Some(DriverInput::Interrupt { .. })), "the Stop reached the rekeyed host: {inputs:?}");
    let refused = h.drain().iter().any(|e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Refused { .. })));
    assert!(!refused, "nothing was refused");
}
