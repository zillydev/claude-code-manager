//! A fork's quiet title (`screenshots/feat-auto-title-fork/target.md`'s state table): armed by `Event::Forked`, asked
//! once at its first model turn's end, silent while out and on failure, and ended by any other hand on its title.

use ccm_domain::backend::chat::{ChatEnvelope, ChatEvent, HostExit};
use ccm_domain::backend::{MetaCommand, TitleFailure};
use ccm_domain::{Event, SessionId};

use super::super::{Data, Retitle};
use crate::state::title_status;

fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

/// A catalog where `f` was just forked from `s`.
fn forked(f: &SessionId) -> Data {
    let mut data = Data::default();
    data.absorb(Event::Forked { from: sid("s"), ask: 1, made: Ok(f.clone()) });
    data
}

fn host(data: &mut Data, session: &SessionId, event: ChatEvent) {
    let seq = data.versions.chat + 1;
    assert_eq!(data.absorb(Event::Chat(ChatEnvelope { session: session.clone(), host: 0, seq, event })), None);
}

fn turn_ended(ok: bool, interrupted: bool, local: bool) -> ChatEvent {
    ChatEvent::TurnEnded { ok, interrupted, local, text: None }
}

/// What `Shared::title_forks` does after a fold: numbers each wanted ask from `next` and keeps those it sends.
fn send_quiet(data: &mut Data, next: u64) -> Vec<(SessionId, u64)> {
    let wanted = data.take_quiet();
    wanted.into_iter().zip(next..).filter(|(s, ask)| data.asking_quietly(s, *ask)).collect()
}

fn answer(data: &mut Data, session: &SessionId, ask: u64, title: Result<&str, TitleFailure>) {
    let title = title.map(str::to_owned);
    assert_eq!(data.absorb(Event::TitleRegenerated { session: session.clone(), ask, title }), None);
}

#[test]
fn a_fork_is_armed_until_its_first_model_turn_ends_then_asked_once_quietly() {
    let f = sid("f");
    let mut data = forked(&f);
    data.absorb(Event::Forked { from: sid("s"), ask: 2, made: Err("no such message".into()) });
    assert!(data.armed(&f), "row 1: a fork made here is armed");
    let exit = HostExit { code: Some(0), stderr_tail: Vec::new(), closed: true, at_start: false, during_turn: false, spawn_failed: false };
    for event in [turn_ended(true, false, true), ChatEvent::Detached { active: false }, ChatEvent::Exit { exit }] {
        host(&mut data, &f, event);
    }
    assert!(data.armed(&f) && data.take_quiet().is_empty(), "row 2: a local command, Detached or Exit asks nothing");

    host(&mut data, &f, turn_ended(true, false, false));
    assert!(!data.armed(&f), "row 3: disarmed at the model turn's end");
    assert_eq!(send_quiet(&mut data, 7), [(f.clone(), 7)], "one quiet ask");
    assert_eq!(data.retitle(&f), Some(&Retitle::Asking { ask: 7, quiet: true }));
    assert_eq!(title_status(&data, &f), None, "row 5: no row or header status line");
    assert!(!data.retitling(&f) && data.title_out(&f), "the row menu's Regenerate title stays enabled");

    host(&mut data, &f, turn_ended(true, false, false));
    assert!(data.take_quiet().is_empty(), "row 9: a later turn never asks again");
    answer(&mut data, &f, 7, Ok("Fork's own work"));
    assert_eq!(data.take_named(), [(f.clone(), "Fork's own work".to_owned())], "row 6: stored as the alias");
    assert_eq!(data.retitle(&f), None);
}

#[test]
fn a_failed_or_interrupted_model_turn_asks_too_and_a_stale_manual_failure_gives_way() {
    for (ok, interrupted) in [(false, false), (false, true)] {
        let f = sid("f");
        let mut data = forked(&f);
        data.asking_title(&f, 3);
        answer(&mut data, &f, 3, Err(TitleFailure::TimedOut));
        assert!(matches!(data.retitle(&f), Some(Retitle::Failed(_))));
        host(&mut data, &f, turn_ended(ok, interrupted, false));
        assert_eq!(send_quiet(&mut data, 4), [(f.clone(), 4)], "ok {ok}, interrupted {interrupted}");
        assert_eq!(data.retitle(&f), Some(&Retitle::Asking { ask: 4, quiet: true }), "the failure line went");
    }
}

#[test]
fn a_slice_too_short_to_name_rearms_the_fork_for_its_next_turn() {
    let f = sid("f");
    let mut data = forked(&f);
    host(&mut data, &f, turn_ended(true, false, false));
    send_quiet(&mut data, 1);
    answer(&mut data, &f, 1, Err(TitleFailure::TooShort));
    assert_eq!(data.retitle(&f), None, "no status line");
    assert!(data.armed(&f), "row 2: armed for its next turn");
    host(&mut data, &f, turn_ended(true, false, false));
    assert_eq!(send_quiet(&mut data, 2), [(f.clone(), 2)]);
    answer(&mut data, &f, 2, Ok("Named"));
    assert_eq!(data.take_named(), [(f, "Named".to_owned())]);
}

#[test]
fn a_quiet_failure_or_opt_out_shows_nothing_and_never_retries() {
    for failure in
        [TitleFailure::Missing, TitleFailure::SignedOut, TitleFailure::TimedOut, TitleFailure::Failed("429".into()), TitleFailure::OptedOut]
    {
        let f = sid("f");
        let mut data = forked(&f);
        host(&mut data, &f, turn_ended(true, false, false));
        send_quiet(&mut data, 1);
        answer(&mut data, &f, 1, Err(failure.clone()));
        assert_eq!((data.retitle(&f), title_status(&data, &f)), (None, None), "rows 7 and 10: {failure:?} shows nothing");
        assert!(!data.armed(&f), "{failure:?} stays disarmed");
        host(&mut data, &f, turn_ended(true, false, false));
        assert!(data.take_quiet().is_empty(), "{failure:?} is never retried");
    }
}

#[test]
fn an_alias_or_a_manual_ask_at_the_turn_end_disarms_without_asking() {
    let (f, g) = (sid("f"), sid("g"));
    let mut data = forked(&f);
    data.absorb(Event::Forked { from: sid("s"), ask: 2, made: Ok(g.clone()) });
    data.sending_meta(&MetaCommand::SetAlias { session: f.clone(), alias: Some("Mine".into()) });
    data.asking_title(&g, 5);
    host(&mut data, &f, turn_ended(true, false, false));
    host(&mut data, &g, turn_ended(true, false, false));
    assert!(data.take_quiet().is_empty(), "row 4: nothing asked");
    assert!(!data.armed(&f) && !data.armed(&g), "both disarmed");
    assert_eq!(data.retitle(&g), Some(&Retitle::Asking { ask: 5, quiet: false }), "the manual ask stands");

    data.sending_meta(&MetaCommand::SetAlias { session: f.clone(), alias: None });
    host(&mut data, &f, turn_ended(true, false, false));
    assert!(data.take_quiet().is_empty(), "row 9: an alias cleared later never asks");
}

#[test]
fn a_rename_a_manual_regenerate_or_a_delete_ends_the_quiet_ask_and_drops_its_answer() {
    let f = sid("f");
    let quiet = |data: &mut Data| {
        data.arm_title(f.clone());
        host(data, &f, turn_ended(true, false, false));
        send_quiet(data, 1);
        assert!(data.title_out(&f));
    };
    let mut data = Data::default();
    quiet(&mut data);
    data.sending_meta(&MetaCommand::SetAlias { session: f.clone(), alias: Some("Mine".into()) });
    answer(&mut data, &f, 1, Ok("Late"));
    assert_eq!(data.retitle(&f), None);
    assert_eq!(data.take_named(), Vec::new(), "row 8: a Rename stands");

    let mut data = Data::default();
    quiet(&mut data);
    data.asking_title(&f, 2);
    assert!(data.retitling(&f), "a manual ask shows as one");
    answer(&mut data, &f, 1, Ok("Late"));
    assert_eq!(data.take_named(), Vec::new(), "the quiet answer is dropped");
    answer(&mut data, &f, 2, Ok("Manual"));
    assert_eq!(data.take_named(), [(f.clone(), "Manual".to_owned())]);

    let mut data = Data::default();
    quiet(&mut data);
    data.absorb(Event::Deleted { sessions: vec![f.clone()], refused: Vec::new(), warnings: Vec::new() });
    answer(&mut data, &f, 1, Err(TitleFailure::TooShort));
    assert!(data.retitle(&f).is_none() && !data.armed(&f), "a late answer to a deleted fork arms nothing");

    let mut data = forked(&f);
    data.absorb(Event::Deleted { sessions: vec![f.clone()], refused: Vec::new(), warnings: Vec::new() });
    assert!(!data.armed(&f), "a delete disarms");
}

#[test]
fn a_rekey_carries_the_armed_mark_and_the_quiet_ask() {
    let (f, g, h) = (sid("f"), sid("g"), sid("h"));
    let mut data = forked(&f);
    data.absorb(Event::SessionRekeyed { from: f.clone(), to: g.clone() });
    assert!(!data.armed(&f) && data.armed(&g), "the armed mark follows");
    host(&mut data, &g, turn_ended(true, false, false));
    assert_eq!(send_quiet(&mut data, 3), [(g.clone(), 3)]);
    data.absorb(Event::SessionRekeyed { from: g.clone(), to: h.clone() });
    assert_eq!(data.retitle(&h), Some(&Retitle::Asking { ask: 3, quiet: true }), "and so does the ask");
    answer(&mut data, &h, 3, Ok("Followed"));
    assert_eq!(data.take_named(), [(h, "Followed".to_owned())]);
}
