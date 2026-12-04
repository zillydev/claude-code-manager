//! What a `FakeBackend` keeps across a restart, as the real stores keep it on disk: drafts and picks, the prompts a quit
//! handed back, and the prompts a crash left pending (handed back on the next start), each read by a second backend
//! built from the first's stores. And a Stop while Claude starts handing the prompt back with the host kept.

use ccm_core::Backend;
use ccm_core::fake::hooks::LIVE;
use ccm_core::fake::{FakeBackend, SESSION_IDS};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase, PromptStage};
use ccm_domain::backend::composer::{ComposerCommand, Pick};
use ccm_domain::{Command, Event, SessionId};

use super::{Fb, MAIN, data};
use crate::{NEVER, ended};

fn busy() -> SessionId {
    SessionId::new(SESSION_IDS[0]).unwrap_or_else(|e| panic!("{e}"))
}

fn take_returned(fb: &mut Fb, session: &SessionId) -> Vec<String> {
    fb.chat(session, ChatCommand::TakeReturned);
    let back = fb.chat_until(session, "the returned prompts", |e| matches!(e, ChatEvent::Returned { .. }));
    let ChatEvent::Returned { texts, .. } = back.event else { panic!() };
    texts
}

#[test]
fn drafts_and_picks_survive_a_restart() {
    let mut fb = Fb::new("idle");
    let s = busy();
    fb.send(Command::Composer(ComposerCommand::SetDraft { key: s.to_string(), text: "unsent".into() }));
    let pick = Pick { model: Some("claude-haiku-4-5".into()), effort: None, mode: None, at_ms: fb.backend.now_ms() };
    fb.send(Command::Composer(ComposerCommand::SetPick { key: s.to_string(), pick: Some(pick.clone()) }));
    fb.until("the second write", |e| matches!(e, Event::Composer { rev: 2, .. }));

    let mut again = Fb::on(FakeBackend::from_data(fb.backend.restart_seed(data("idle"))));
    again.send(Command::Composer(ComposerCommand::Load));
    let Event::Composer { doc, .. } = again.until("the load", |e| matches!(e, Event::Composer { .. })) else { panic!() };
    assert_eq!((doc.draft(s.as_str()), doc.picks.get(s.as_str())), ("unsent", Some(&pick)));
}

#[test]
fn a_quit_keeps_the_queued_prompts_for_the_next_start() {
    let mut fb = Fb::new("busy");
    let s = busy();
    fb.prompt(&s, "queued one");
    fb.prompt(&s, "queued two");
    fb.settle(&s);
    let pending: Vec<String> = fb.backend.pending().get(&s).into_iter().flatten().map(|(_, t)| t.clone()).collect();
    assert_eq!(pending, ["queued one", "queued two"], "written ahead");
    fb.backend.shutdown();
    assert!(fb.backend.pending().is_empty(), "handed back, so no longer pending");

    let mut again = Fb::on(FakeBackend::from_data(fb.backend.restart_seed(data("busy"))));
    assert_eq!(take_returned(&mut again, &s), ["queued one", "queued two"]);
}

#[test]
fn a_crash_of_the_app_hands_the_pending_prompts_back_on_the_next_start() {
    let mut fb = Fb::new("busy");
    let s = busy();
    fb.prompt(&s, "sent before the crash");
    fb.settle(&s);
    // No shutdown: the app died with the prompt in Claude's queue.
    let seed = fb.backend.restart_seed(data("busy"));
    assert!(seed.returned.is_empty() && !seed.pending.is_empty(), "{:?}", seed.pending);
    let mut again = Fb::on(FakeBackend::from_data(seed));
    assert_eq!(take_returned(&mut again, &s), ["sent before the crash"]);
    assert!(!again.backend.pending().contains_key(&s), "a restart's own pending starts empty");
}

#[test]
fn a_stop_while_claude_starts_hands_the_prompt_back_and_keeps_the_host() {
    let mut fb = Fb::new("idle");
    fb.send(Command::WindowOpened { key: MAIN.into(), window_number: None });
    let s = busy();
    fb.hooks.hold(&s, LIVE);
    let prompt = fb.prompt(&s, "never mind");
    assert!(fb.hooks.wait_parked(&s, LIVE, NEVER));
    fb.chat(&s, ChatCommand::Stop);
    fb.hooks.release(&s, LIVE);
    let back = fb.chat_until(&s, "the prompt back", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(matches!(&back.event, ChatEvent::Returned { texts, .. } if *texts == ["never mind"]), "{back:?}");
    let events = fb.chats(&s);
    assert!(events.contains(&ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Cancelled }), "{events:#?}");
    assert!(!events.contains(&ChatEvent::Prompt { prompt, stage: PromptStage::Started }), "the turn never ran");
    assert!(events.contains(&ChatEvent::Phase { phase: HostPhase::Live }), "the host stays");
    fb.prompt(&s, "go on");
    fb.chat_until(&s, "the next turn", ended);
    assert!(fb.backend.pending().is_empty());
}
