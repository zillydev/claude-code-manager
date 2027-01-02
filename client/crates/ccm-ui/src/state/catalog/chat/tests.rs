//! The app-wide chat fold: each envelope once, past its floor; prompts handed back wait for one box (a withdrawn queue
//! row's text goes to recall, its images to the box); a snapshot rebuilds the session; a host's exit hands back what its
//! cards kept and ends its phase and activity.

use ccm_domain::MachineId;
use ccm_domain::backend::chat::{
    Activity, Applied, AsyncQuestion, ChatEnvelope, ChatEvent, ChatInfo, ChatSnapshot, HeldPrompt, HostExit, HostPhase, ImageAttachment,
    ModelChoice, PromptId, PromptStage, ReturnedPrompt, RunState,
};
use ccm_domain::backend::composer::{ComposerCommand, Pick, session_key, start_key};
use ccm_domain::machines::host::LivePrompt;
use ccm_domain::machines::request::{ANSWER_UNKNOWN, LockEffect, LockInput, OpenAsk, RawQuestion, claude_question};
use ccm_domain::{Event, Provider, SessionId, WindowKey};

use crate::chat::activity::row_line;
use crate::state::catalog::{Data, Handed};

fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

fn at(host: u64, seq: u64, event: ChatEvent) -> Event {
    Event::Chat(ChatEnvelope { session: sid("s"), host, seq, event })
}

pub(in crate::state) fn question(id: &str) -> ChatEvent {
    let raw: RawQuestion = serde_json::from_value(serde_json::json!({"question": "Which?", "options": [{"label": "A"}, {"label": "B"}]}))
        .unwrap_or_else(|e| panic!("{e}"));
    let Some(card) = claude_question(id, vec![raw], None) else { panic!("no card") };
    ChatEvent::Request { card }
}

#[test]
fn an_envelope_at_or_below_the_floor_is_dropped_and_a_newer_host_supersedes() {
    let mut data = Data::default();
    data.absorb(at(1, 2, ChatEvent::Run { run: RunState::Running }));
    let rev = data.chat_of(&sid("s")).map(|c| c.rev);
    data.absorb(at(1, 2, ChatEvent::Run { run: RunState::Idle }));
    data.absorb(at(1, 1, ChatEvent::Run { run: RunState::Idle }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert_eq!((chat.run, Some(chat.rev)), (RunState::Running, rev), "a replayed or older event changes nothing");
    data.absorb(at(2, 1, ChatEvent::Run { run: RunState::Idle }));
    assert_eq!(data.chat_of(&sid("s")).map(|c| c.run), Some(RunState::Idle), "a new host's first event applies");
}

fn pid(raw: &str) -> PromptId {
    PromptId(raw.into())
}

fn returned(texts: &[&str], prompts: &[&str]) -> ChatEvent {
    let returned = texts.iter().map(|t| ReturnedPrompt::from((*t).to_owned())).collect();
    ChatEvent::Returned { owner: None, returned, prompts: prompts.iter().map(|p| pid(p)).collect() }
}

fn shot(n: &str) -> ImageAttachment {
    ImageAttachment { media_type: "image/png".into(), base64: n.into() }
}

#[test]
fn returned_texts_wait_for_the_box_that_asked_and_a_withdrawn_one_goes_to_recall() {
    let mut data = Data { now_ms: 42, ..Data::default() };
    let window = WindowKey::parse("main#1").unwrap_or_else(|| panic!("a key"));
    data.chat_mut(&sid("s")).away.insert(pid("p2"));
    data.chat_mut(&sid("s")).asked.insert(pid("p1"), window.clone());
    data.absorb(at(0, 0, returned(&["first", "later"], &["p1", "p2"])));
    data.absorb(at(0, 0, returned(&["second"], &[])));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    let to: Vec<(&str, Option<&WindowKey>)> = chat.unclaimed.iter().map(|h| (h.text.as_str(), h.to.as_ref())).collect();
    assert_eq!(to, [("first", Some(&window)), ("second", None)], "out-of-band envelopes always apply, once each");
    assert_eq!(chat.timed.iter().map(|t| (t.text.as_str(), t.at_ms)).collect::<Vec<_>>(), [("later", 42)]);
    assert!(chat.away.is_empty() && chat.asked.is_empty());
    assert_eq!(chat.returns, 2);
}

#[test]
fn a_withdraw_the_cli_beat_leaves_no_trap_for_a_later_return_of_the_same_text() {
    let mut data = Data::default();
    data.chat_mut(&sid("s")).away.insert(pid("p1"));
    data.chat_mut(&sid("s")).live.sent(pid("p1"), "continue".into(), Vec::new(), true);
    data.absorb(at(1, 1, ChatEvent::Prompt { prompt: pid("p1"), stage: PromptStage::Started }));
    data.absorb(at(1, 2, returned(&["continue"], &["p9"])));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert!(chat.away.is_empty() && chat.timed.is_empty(), "the CLI took it: nothing of it waits to go to recall");
    assert_eq!(chat.unclaimed_texts(), ["continue"], "another prompt with the same text goes to the box");
}

#[test]
fn a_refused_send_drops_its_row_and_its_text_waits_for_the_box_that_sent_it() {
    let mut data = Data::default();
    let window = WindowKey::parse("window#2").unwrap_or_else(|| panic!("a key"));
    let chat = data.chat_mut(&sid("s"));
    chat.live.sent(pid("p1"), "refactor X".into(), Vec::new(), false);
    chat.asked.insert(pid("p1"), window.clone());
    data.absorb(at(0, 0, ChatEvent::Prompt { prompt: pid("p1"), stage: PromptStage::Cancelled }));
    data.absorb(at(0, 0, returned(&["refactor X"], &["p1"])));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert!(chat.live.prompts().is_empty(), "no ghost row in any window");
    assert_eq!(chat.unclaimed, [Handed { text: "refactor X".into(), images: Vec::new(), to: Some(window) }]);
}

/// Images wait for the box beside their text; an image alone waits too; a withdrawn row's text goes to recall while its
/// images, which recall cannot hold, wait for the box that withdrew it.
#[test]
fn returned_images_wait_for_the_box_and_a_withdrawn_rows_images_are_not_lost_to_recall() {
    let mut data = Data { now_ms: 42, ..Data::default() };
    let window = WindowKey::parse("main#1").unwrap_or_else(|| panic!("a key"));
    data.chat_mut(&sid("s")).away.insert(pid("p3"));
    data.chat_mut(&sid("s")).asked.insert(pid("p3"), window.clone());
    let returned = vec![
        ReturnedPrompt { text: "look".into(), images: vec![shot("a")] },
        ReturnedPrompt { text: String::new(), images: vec![shot("b")] },
        ReturnedPrompt { text: "withdrawn".into(), images: vec![shot("c")] },
    ];
    data.absorb(at(0, 0, ChatEvent::Returned { owner: None, returned, prompts: vec![pid("p1"), pid("p2"), pid("p3")] }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    let expected = [
        Handed { text: "look".into(), images: vec![shot("a")], to: None },
        Handed { text: String::new(), images: vec![shot("b")], to: None },
        Handed { text: String::new(), images: vec![shot("c")], to: Some(window) },
    ];
    assert_eq!(chat.unclaimed, expected);
    assert_eq!(chat.timed.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["withdrawn"]);
}

/// A draft whose machine stores text alone takes the texts, and the images wait on for the next box; any other takes both.
#[test]
fn a_stored_draft_takes_the_images_handed_back_only_where_they_are_stored() {
    let mut data = Data::default();
    let returned = vec![ReturnedPrompt { text: "look".into(), images: vec![shot("a")] }, ReturnedPrompt::from("plain".to_owned())];
    data.absorb(at(0, 0, ChatEvent::Returned { owner: None, returned, prompts: Vec::new() }));
    let chat = data.chat_mut(&sid("s"));
    assert!(chat.orphaned(false));
    assert_eq!(chat.take_unclaimed(false).into_iter().map(|h| h.text).collect::<Vec<_>>(), ["look", "plain"]);
    let image = Handed { text: String::new(), images: vec![shot("a")], to: None };
    assert_eq!(chat.unclaimed, std::slice::from_ref(&image));
    assert!(!chat.orphaned(false), "nothing left for a draft of text");
    assert!(chat.orphaned(true));
    assert_eq!(chat.take_unclaimed(true), [image]);
    assert!(chat.unclaimed.is_empty());
}

#[test]
fn an_answer_refused_after_its_card_left_clears_the_flight_and_says_so() {
    let mut data = Data::default();
    data.absorb(at(1, 1, question("q1")));
    let lock = &mut data.chat_mut(&sid("s")).lock;
    lock.step(LockInput::Shown { now_ms: 0, box_text: String::new() });
    let step = lock.step(LockInput::Submit { text: "my own answer".into(), at_ms: 1_000 });
    assert!(step.effects.iter().any(|e| matches!(e, LockEffect::Answer { .. })), "{step:?}");
    data.absorb(at(1, 2, ChatEvent::RequestCancelled { request: "q1".into() }));
    let error = Some(ANSWER_UNKNOWN.to_owned());
    data.absorb(at(1, 3, ChatEvent::RequestSettled { request: "q1".into(), ok: false, error }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert!(chat.lock.may_close_idle(), "no flight is left to swallow the next Enter");
    assert!(chat.line.is_some(), "the line says the answer did not reach Claude; the box still holds its text");
}

#[test]
fn a_snapshot_rebuilds_the_session_and_keeps_what_the_composer_owes() {
    let mut data = Data::default();
    data.absorb(at(0, 0, returned(&["kept"], &[])));
    let prompt = HeldPrompt { prompt: pid("p"), text: "Hello.".into(), images: Vec::new(), stage: PromptStage::Queued };
    let exit = HostExit { code: Some(1), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: true, spawn_failed: false };
    let snapshot = ChatSnapshot {
        phase: HostPhase::Live,
        run: RunState::Running,
        prompts: vec![prompt],
        exit: Some(exit),
        withdrawable: vec![pid("p")],
        ..ChatSnapshot::default()
    };
    data.absorb(at(3, 7, ChatEvent::Snapshot { snapshot: Box::new(snapshot) }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert_eq!((chat.phase, chat.run, chat.exit.is_some()), (HostPhase::Live, RunState::Running, true));
    assert_eq!(chat.queued().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["Hello."]);
    assert_eq!(chat.withdrawable(), [PromptId("p".into())]);
    assert_eq!(chat.unclaimed_texts(), ["kept"]);
    data.absorb(at(3, 7, ChatEvent::Run { run: RunState::Idle }));
    assert_eq!(data.chat_of(&sid("s")).map(|c| c.run), Some(RunState::Running), "the snapshot covered seq 7");
}

/// Every event folds into a copy of the session's fold while a window still holds the old one: the copy shares a live
/// prompt's images with it, never copies their bytes.
#[test]
fn a_fold_shares_a_sent_prompts_image_bytes_with_the_windows_copy() {
    let mut data = Data::default();
    let shot = ImageAttachment { media_type: "image/png".into(), base64: "iVBORw0KGgo".repeat(1_000) };
    data.chat_mut(&sid("s")).live.sent(pid("p"), "Look.".into(), vec![shot], false);
    let window = data.clone();
    data.absorb(at(0, 1, ChatEvent::Prompt { prompt: pid("p"), stage: PromptStage::Started }));
    let prompt = |d: &Data| d.chat_of(&sid("s")).and_then(|c| c.live.prompts().first().cloned()).unwrap_or_else(|| panic!("the prompt"));
    let (folded, held) = (prompt(&data), prompt(&window));
    assert_ne!(folded.stage, held.stage, "the event folded into a copy of the window's fold");
    let bytes = |p: &LivePrompt| p.images.first().map(|i| i.base64.as_ptr());
    assert_eq!(bytes(&folded), bytes(&held), "LivePrompt::images must be shared storage (an Arc), not copied on every fold");
}

#[test]
fn a_snapshot_made_before_a_new_sessions_first_send_leaves_its_texts_the_folders() {
    let mut data = Data::default();
    data.first_send(&sid("s"), "/w", Provider::Claude);
    data.chat_mut(&sid("s")).live.sent(pid("p"), "Go.".into(), Vec::new(), false);
    data.absorb(at(0, 0, ChatEvent::Snapshot { snapshot: Box::default() }));
    let folder = |data: &Data| data.chat_of(&sid("s")).and_then(|c| c.folder.clone());
    assert_eq!(folder(&data), Some("/w".into()), "drawn taken as it was sent, but no host said its CLI took it");
    let held = HeldPrompt { prompt: pid("p"), text: "Go.".into(), images: Vec::new(), stage: PromptStage::Started };
    let taken = ChatSnapshot { prompts: vec![held], ..ChatSnapshot::default() };
    data.absorb(at(1, 3, ChatEvent::Snapshot { snapshot: Box::new(taken) }));
    assert_eq!(folder(&data), None, "the host's snapshot says its CLI took it: the session's own");
}

#[test]
fn an_exit_drops_the_cards_and_a_new_host_clears_the_exit() {
    let mut data = Data::default();
    data.absorb(at(1, 1, question("q1")));
    assert!(data.chat_of(&sid("s")).is_some_and(|c| c.lock.head().is_some()));
    let exit = HostExit { code: None, stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: true, spawn_failed: false };
    data.absorb(at(1, 2, ChatEvent::Exit { exit }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert!(chat.lock.head().is_none() && chat.exit.is_some());
    let notice = chat.notice_at;
    data.absorb(at(2, 1, ChatEvent::Phase { phase: HostPhase::Starting }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert!(chat.exit.is_none());
    assert_eq!(chat.notice_at, notice, "only a new failure or exit is a new notice");
}

#[test]
fn a_crash_mid_reply_ends_the_phase_and_activity_so_no_row_says_writing_under_its_notice() {
    let mut data = Data::default();
    data.absorb(at(1, 1, ChatEvent::Phase { phase: HostPhase::Live }));
    data.absorb(at(1, 2, ChatEvent::Run { run: RunState::Running }));
    let writing = Activity { label: Some("responding".into()), since_ms: Some(0), turn_since_ms: Some(0), ..Activity::default() };
    data.absorb(at(1, 3, ChatEvent::Activity { activity: writing }));
    let row = |data: &Data| {
        let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
        row_line(chat.activity.as_ref(), chat.phase, chat.run, Provider::Claude, 1_000)
    };
    assert!(row(&data).is_some_and(|r| r.writing), "the reply is being written");
    let exit =
        HostExit { code: Some(134), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: true, spawn_failed: false };
    data.absorb(at(1, 4, ChatEvent::Exit { exit }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert_eq!((chat.phase, chat.run, chat.activity.as_ref()), (HostPhase::Exited, RunState::Idle, None));
    assert!(chat.exit.is_some() && !chat.hosted() && !chat.busy(), "the crash notice shows over a host that is gone");
    assert_eq!(row(&data), None, "no activity row beside the crash notice");
}

#[test]
fn a_rekey_moves_the_fold_and_the_draft_and_pick() {
    let mut data = Data::default();
    data.compose(ComposerCommand::SetDraft { key: session_key(&sid("s")), text: "typed".into(), attachments: Vec::new() });
    data.take_writes();
    data.absorb(at(1, 1, ChatEvent::Run { run: RunState::Running }));
    data.absorb(Event::SessionRekeyed { from: sid("s"), to: sid("t") });
    assert!(data.chat_of(&sid("s")).is_none());
    assert_eq!(data.chat_of(&sid("t")).map(|c| c.run), Some(RunState::Running));
    assert_eq!(data.composer.draft("t"), "typed");
    let writes = data.take_writes();
    assert!(writes.is_empty(), "only HostEngine writes rekey migrations");
}

#[test]
fn a_rekey_moves_the_pick_onto_an_unpicked_session() {
    let mut data = Data::default();
    let opus = Pick { model: Some("opus".into()), ..Pick::default() };
    data.compose(ComposerCommand::SetPick { key: session_key(&sid("s")), pick: Some(opus.clone()) });
    data.absorb(Event::SessionRekeyed { from: sid("s"), to: sid("t") });
    assert_eq!(data.composer.picks.get("t"), Some(&opus));
    assert!(!data.composer.picks.contains_key("s"));
}

#[test]
fn the_first_send_makes_the_tabs_choice_the_sessions_over_any_older_pick() {
    let mut data = Data::default();
    let pick = |model: &str| Some(Pick { model: Some(model.into()), ..Pick::default() });
    let older = |data: &mut Data, s: &str| data.compose(ComposerCommand::SetPick { key: s.into(), pick: pick("gemini-4-neon-high") });
    older(&mut data, "s");
    data.compose(ComposerCommand::SetPick { key: start_key("/w", Provider::Claude), pick: pick("opus") });
    data.first_send(&sid("s"), "/w", Provider::Claude);
    assert_eq!(data.composer.picks.get("s").and_then(|p| p.model.as_deref()), Some("opus"), "what the tab showed");
    assert!(!data.composer.picks.contains_key(&start_key("/w", Provider::Claude)), "spent");

    older(&mut data, "t");
    data.first_send(&sid("t"), "/w", Provider::Claude);
    assert_eq!(data.composer.picks.get("t"), None, "no tab choice: the provider's default, as the tab showed");
}

/// Another program may switch an OpenCode session at any time, so what was picked here is spent once its host has it: a
/// later run's replay would undo the switch.
#[test]
fn a_hosts_settings_spend_the_pick_of_a_session_that_keeps_them_itself() {
    let picked = |provider: Provider, hosted: bool| {
        let mut data = Data::default();
        let row = ccm_domain::SessionRow { id: sid("s"), provider, ..crate::state::catalog::tests::row("s") };
        data.absorb(Event::Sessions(vec![row]));
        let pick = Pick { model: Some("a/one".into()), ultracode: Some(false), ..Pick::default() };
        data.compose(ComposerCommand::SetPick { key: session_key(&sid("s")), pick: Some(pick) });
        if hosted {
            data.absorb(at(1, 1, ChatEvent::Phase { phase: HostPhase::Live }));
        }
        let applied = Applied { model: Some("a/two".into()), ultracode: Some(true), ..Applied::default() };
        data.absorb(at(1, 2, ChatEvent::Settings(applied)));
        data.composer.picks.get("s").map(|p| (p.model.clone(), p.ultracode))
    };
    assert_eq!(picked(Provider::OpenCode, true), None);
    let kept = Some((Some("a/one".to_owned()), Some(false)));
    assert_eq!(picked(Provider::OpenCode, false), kept, "no host has it yet");
    let followed = Some((Some("a/one".to_owned()), Some(true)));
    assert_eq!(picked(Provider::Claude, true), followed, "a run of Claude's is told the pick again");
}

/// A take-back is one ask app-wide, claimed against the fold as it is now: a second ask for the same prompt, from any
/// window, is refused while the host has not answered. The host's own events release it: a prompt Claude takes and then
/// puts back is the user's to ask for again, whatever a window last drew.
#[test]
fn a_take_back_is_claimed_once_and_released_by_the_hosts_events() {
    let mut data = Data::default();
    let (main, other) = (WindowKey::parse("main#1"), WindowKey::parse("main#2"));
    let (Some(main), Some(other)) = (main, other) else { panic!("keys") };
    data.chat_mut(&sid("s")).live.sent(pid("p1"), "later".into(), Vec::new(), true);
    data.absorb(at(0, 1, ChatEvent::Prompt { prompt: pid("p1"), stage: PromptStage::Queued }));
    data.absorb(at(0, 2, ChatEvent::Withdrawable { prompts: vec![pid("p1")], waiting: 1 }));
    let chat = data.chat_mut(&sid("s"));
    assert!(chat.claim(&pid("p1"), &main, false), "the first ask");
    assert!(!chat.claim(&pid("p1"), &other, true), "a second window's ask meets the first");
    assert!(chat.away.is_empty(), "the refused Withdraw does not send the Edit's text to recall");
    assert!(chat.withdrawable().is_empty(), "nothing more to take back");
    for (seq, stage) in [(3, PromptStage::Started), (4, PromptStage::Queued)] {
        data.absorb(at(0, seq, ChatEvent::Prompt { prompt: pid("p1"), stage }));
    }
    data.absorb(at(0, 5, ChatEvent::Withdrawable { prompts: vec![pid("p1")], waiting: 1 }));
    let chat = data.chat_of(&sid("s")).unwrap_or_else(|| panic!("folded"));
    assert_eq!(chat.withdrawable(), [pid("p1")], "taken, then put back: the user's to ask for again");

    assert!(data.chat_mut(&sid("s")).claim(&pid("p1"), &main, true), "asked back once more");
    data.absorb(Event::Reattached { epoch_changed: false });
    let chat = data.chat_mut(&sid("s"));
    assert_eq!(chat.withdrawable(), [pid("p1")], "the connection that would have answered is gone");
    let mut late = chat.clone();
    let returned = vec![ReturnedPrompt { text: "later".into(), images: Vec::new() }];
    late.apply(ChatEvent::Returned { owner: None, returned, prompts: vec![pid("p1")] }, 0);
    assert!(late.unclaimed.is_empty() && late.timed.len() == 1, "withdrawn before the drop: its text still goes to recall");
    assert!(chat.claim(&pid("p1"), &main, false), "an Edit asks for it");
    assert!(chat.away.is_empty(), "so its text goes to the box");
}

#[test]
fn a_change_the_host_has_not_answered_shows_until_its_settings_or_a_refusal() {
    let mut data = Data::default();
    let pick = Pick { effort: Some("max".into()), ..Pick::default() };
    let refused = ChatEvent::Refused { what: "set effort".into(), reason: "no".into() };
    for (seq, answer) in [(2, ChatEvent::Settings(Applied::default())), (4, refused)] {
        data.chat_mut(&sid("s")).chosen = Some(pick.clone());
        data.absorb(at(1, seq, ChatEvent::Run { run: RunState::Running }));
        assert_eq!(data.chat_of(&sid("s")).and_then(|c| c.chosen.clone()), Some(pick.clone()), "kept until the host answers");
        data.absorb(at(1, seq + 1, answer));
        assert_eq!(data.chat_of(&sid("s")).and_then(|c| c.chosen.clone()), None);
    }
}

/// A quick second step (`high` then `max`), or ultracode flipped back off: the earlier change's reply lands after the
/// later press and must not show the stale value, or the next step and ⌘↵ build on it.
#[test]
fn an_earlier_changes_settings_leave_a_newer_change_showing_until_its_own() {
    let mut data = Data::default();
    let applied = |effort: &str, ultracode: bool| Applied {
        model: Some("claude-opus-5-5".into()),
        effort: Some(effort.into()),
        ultracode: Some(ultracode),
        ..Applied::default()
    };
    let newer = Pick { model: Some("opus".into()), effort: Some("max".into()), ultracode: Some(false), ..Pick::default() };
    let alias = |id: &str, resolved: &str| ModelChoice {
        id: id.into(),
        label: id.into(),
        efforts: Vec::new(),
        resolved: Some(resolved.into()),
        ..ModelChoice::default()
    };
    let models = vec![alias("opus", "claude-opus-5-5"), alias("haiku", "claude-haiku-4-5")];
    data.chat_mut(&sid("s")).info = Some(ChatInfo { models, ..ChatInfo::default() });
    data.chat_mut(&sid("s")).chosen = Some(newer.clone());
    let haiku = Applied { model: Some("claude-haiku-4-5".into()), ..applied("max", false) };
    data.absorb(at(1, 1, ChatEvent::Settings(haiku)));
    assert_eq!(data.chat_of(&sid("s")).and_then(|c| c.chosen.clone()), Some(newer.clone()), "Haiku answered the model before");
    data.absorb(at(1, 2, ChatEvent::Settings(applied("high", false))));
    assert_eq!(data.chat_of(&sid("s")).and_then(|c| c.chosen.clone()), Some(newer.clone()), "high answered the earlier step");
    data.absorb(at(1, 3, ChatEvent::Settings(applied("max", true))));
    assert_eq!(data.chat_of(&sid("s")).and_then(|c| c.chosen.clone()), Some(newer.clone()), "ultracode is still on");
    data.absorb(at(1, 4, ChatEvent::Settings(applied("max", false))));
    assert_eq!(data.chat_of(&sid("s")).and_then(|c| c.chosen.clone()), None, "the newer change's own reply");
}

#[test]
fn reconnect_accepts_authoritative_documents_and_only_a_new_epoch_resets_floors() {
    let mut data = Data::default();
    data.absorb(at(7, 99, ChatEvent::Run { run: RunState::Running }));
    for changed in [false, true] {
        data.settings_pending = 2;
        let local = data.docs_mut(&MachineId::Local);
        (local.meta_pending, local.composer_pending, local.meta_rev) = (2, 2, Some(88));
        data.absorb(Event::Reattached { epoch_changed: changed });
        let local = data.docs_mut(&MachineId::Local);
        assert_eq!((local.meta_pending, local.composer_pending), (0, 0));
        assert_eq!(local.meta_rev, (!changed).then_some(88));
        assert_eq!(data.settings_pending, 0);
        data.absorb(at(1, 1, ChatEvent::Snapshot { snapshot: Default::default() }));
        assert_eq!(data.chat_of(&sid("s")).map(|c| c.run), Some(if changed { RunState::Idle } else { RunState::Running }));
    }
}

#[test]
fn a_card_the_cli_is_parked_on_goes_ahead_of_codex_s_open_question_which_a_returned_prompt_reopens() {
    let mut data = Data::default();
    let ask = OpenAsk { id: "call".into(), questions: vec![AsyncQuestion { title: "Which?".into(), options: vec!["A".into()] }] };
    let chat = data.chat_mut(&sid("s"));
    chat.asks.follow(vec![ask]);
    let shown = |data: &Data| data.chat_of(&sid("s")).and_then(|c| c.card()).map(|(card, _)| card.id.clone());
    assert_eq!(shown(&data).as_deref(), Some("call"));
    assert!(data.chat_of(&sid("s")).is_some_and(|c| c.lock.may_close_idle()), "Codex waits on nothing");

    data.absorb(at(1, 1, question("approval")));
    assert_eq!(shown(&data).as_deref(), Some("approval"));
    data.absorb(at(1, 2, ChatEvent::RequestCancelled { request: "approval".into() }));
    assert_eq!(shown(&data).as_deref(), Some("call"), "it comes back once nothing is ahead of it");

    data.chat_mut(&sid("s")).asks.sent(&pid("p"));
    assert_eq!(shown(&data), None);
    data.absorb(at(1, 3, ChatEvent::Prompt { prompt: pid("p"), stage: PromptStage::Cancelled }));
    assert_eq!(shown(&data).as_deref(), Some("call"), "a Stop handed the answer back");
}
