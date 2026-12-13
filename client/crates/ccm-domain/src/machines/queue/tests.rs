use super::*;
use crate::backend::chat::{ChatInfo, HostExit, ImageAttachment, PromptStage, ReturnedPrompt, RunState};
use crate::backend::transcript::{Turn, TurnKind};

fn id(raw: &str) -> PromptId {
    PromptId(raw.to_string())
}

fn submit(q: &mut Queue, raw: &str) -> Vec<QueueEffect> {
    q.apply(QueueInput::Submit { prompt: id(raw), text: format!("text {raw}"), images: Vec::new() }, 1)
}

fn event(q: &mut Queue, event: ChatEvent) -> Vec<QueueEffect> {
    q.apply(QueueInput::Event(event), 2)
}

fn stage(q: &mut Queue, raw: &str, stage: PromptStage) -> Vec<QueueEffect> {
    event(q, ChatEvent::Prompt { prompt: id(raw), stage })
}

fn turn_ended() -> ChatEvent {
    ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None }
}

fn exit() -> ChatEvent {
    ChatEvent::Exit {
        exit: HostExit { code: Some(1), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: true, spawn_failed: false },
    }
}

fn write(raw: &str, behind: bool) -> QueueEffect {
    QueueEffect::Write { prompt: id(raw), text: format!("text {raw}"), images: Vec::new(), behind }
}

fn returned(raws: &[&str]) -> QueueEffect {
    QueueEffect::ReturnToComposer {
        prompts: raws.iter().map(|r| id(r)).collect(),
        returned: raws.iter().map(|r| ReturnedPrompt::from(format!("text {r}"))).collect(),
    }
}

fn shot(n: &str) -> ImageAttachment {
    ImageAttachment { media_type: "image/png".into(), base64: n.into() }
}

#[test]
fn claude_writes_behind_a_running_turn() {
    let mut q = Queue::new(Capabilities::claude());
    assert_eq!(submit(&mut q, "a"), vec![write("a", false)]);
    assert_eq!(submit(&mut q, "b"), vec![write("b", true)], "a prompt not yet taken is ahead of it");
    stage(&mut q, "a", PromptStage::Started);
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(submit(&mut q, "c"), vec![write("c", true)]);
}

#[test]
fn stop_names_the_running_turns_newest_prompts_and_keeps_the_draft() {
    let mut q = Queue::new(Capabilities::claude());
    for n in 0..10 {
        let raw = format!("p{n}");
        submit(&mut q, &raw);
        stage(&mut q, &raw, PromptStage::Started);
    }
    submit(&mut q, "waiting");
    q.apply(QueueInput::EditDraft { text: "half typed".into() }, 3);
    let names: Vec<PromptId> = (2..10).map(|n| id(&format!("p{n}"))).collect();
    assert_eq!(q.apply(QueueInput::Stop, 4), vec![QueueEffect::Interrupt { for_prompts: names }]);
    assert_eq!(q.draft(), "half typed");
    assert!(!q.cancelling(), "Claude never waits for the stopped turn before writing");
}

#[test]
fn stop_after_a_turn_ended_still_names_that_turn_so_the_next_one_is_spared() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    submit(&mut q, "b");
    stage(&mut q, "a", PromptStage::Started);
    stage(&mut q, "b", PromptStage::Queued);
    event(&mut q, turn_ended());
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "nothing runs: b waits for its start");
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: vec![id("a")] }]);
    stage(&mut q, "b", PromptStage::Started);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: vec![id("b")] }]);
}

#[test]
fn idle_stop_does_nothing() {
    let mut q = Queue::new(Capabilities::claude());
    assert_eq!(q.apply(QueueInput::Stop, 1), Vec::new());
}

#[test]
fn send_now_fires_only_with_a_queued_prompt_and_an_armed_one_on_its_queued() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    assert_eq!(q.apply(QueueInput::SendNow, 2), Vec::new());
    submit(&mut q, "b");
    assert_eq!(q.apply(QueueInput::Arm { prompt: id("b") }, 2), Vec::new());
    assert_eq!(q.armed(), Some(&id("b")));
    assert_eq!(stage(&mut q, "b", PromptStage::Queued), vec![QueueEffect::SendNow]);
    assert_eq!(q.armed(), None);
    assert_eq!(q.apply(QueueInput::SendNow, 2), vec![QueueEffect::SendNow]);
    stage(&mut q, "b", PromptStage::Started);
    assert_eq!(q.apply(QueueInput::Arm { prompt: id("b") }, 2), Vec::new(), "a taken prompt never stops its own turn");

    submit(&mut q, "c");
    q.apply(QueueInput::Arm { prompt: id("c") }, 2);
    stage(&mut q, "c", PromptStage::Started);
    assert_eq!(q.armed(), None, "taken before Claude said it queued it");
    assert_eq!(stage(&mut q, "c", PromptStage::Queued), Vec::new(), "its put-back fires nothing");
}

#[test]
fn a_withdrawn_prompt_returns_once_claude_cancels_it() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    submit(&mut q, "b");
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), Vec::new(), "still sending: not Claude's to give back");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.withdrawable(), vec![id("b")]);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), vec![QueueEffect::Withdraw { prompt: id("b") }]);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), Vec::new(), "one withdraw in flight");
    // Claude started it first (`cancelled: false`), then put it back: it can be withdrawn again.
    stage(&mut q, "b", PromptStage::Started);
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), vec![QueueEffect::Withdraw { prompt: id("b") }]);
    q.apply(QueueInput::EditDraft { text: "mine".into() }, 3);
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), vec![returned(&["b"])]);
    assert_eq!(q.draft(), "text b\n\nmine");
}

#[test]
fn a_crash_returns_every_untaken_prompt_in_order_including_a_put_back() {
    let mut q = Queue::new(Capabilities::claude());
    for raw in ["a", "b", "c"] {
        submit(&mut q, raw);
    }
    stage(&mut q, "a", PromptStage::Started);
    stage(&mut q, "b", PromptStage::Started);
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(event(&mut q, exit()), vec![returned(&["b", "c"])]);
    assert!(q.prompts().is_empty());
    assert_eq!(event(&mut q, exit()), Vec::new(), "returned exactly once");
}

/// A prompt goes back with its images beside its text; one with an image alone goes back too, leaving the draft as it was.
#[test]
fn a_returned_prompt_carries_its_images_and_an_image_alone_still_returns() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    q.apply(QueueInput::Submit { prompt: id("b"), text: "with a shot".into(), images: vec![shot("one"), shot("two")] }, 1);
    q.apply(QueueInput::Submit { prompt: id("c"), text: String::new(), images: vec![shot("alone")] }, 1);
    stage(&mut q, "b", PromptStage::Queued);
    stage(&mut q, "c", PromptStage::Queued);
    q.apply(QueueInput::EditDraft { text: "mine".into() }, 3);

    let back = ReturnedPrompt { text: "with a shot".into(), images: vec![shot("one"), shot("two")] };
    let withdrawn = QueueEffect::ReturnToComposer { prompts: vec![id("b")], returned: vec![back] };
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 4), vec![QueueEffect::Withdraw { prompt: id("b") }]);
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), vec![withdrawn]);
    assert_eq!(q.draft(), "with a shot\n\nmine");

    let alone = ReturnedPrompt { text: String::new(), images: vec![shot("alone")] };
    assert_eq!(event(&mut q, exit()), vec![QueueEffect::ReturnToComposer { prompts: vec![id("c")], returned: vec![alone] }]);
    assert_eq!(q.draft(), "with a shot\n\nmine", "a blank text leaves the draft alone");
}

#[test]
fn close_and_quit_return_waiting_prompts_synchronously() {
    for input in [QueueInput::Close, QueueInput::Quit] {
        let mut q = Queue::new(Capabilities::agy(Some("1.4.9")));
        submit(&mut q, "a");
        submit(&mut q, "b");
        assert_eq!(q.apply(input, 5), vec![returned(&["a", "b"])]);
        assert!(q.prompts().is_empty() && !q.turn_active());
    }
}

#[test]
fn agy_steers_from_1_5_0_and_holds_before() {
    let mut new = Queue::new(Capabilities::agy(None));
    event(&mut new, ChatEvent::Info { info: ChatInfo { provider: Provider::Agy, version: Some("1.5.21".into()), ..ChatInfo::default() } });
    submit(&mut new, "a");
    assert_eq!(submit(&mut new, "b"), vec![write("b", true)]);
    stage(&mut new, "b", PromptStage::Steered);
    assert_eq!(new.prompts()[1].stage, Stage::Taken);

    let mut old = Queue::new(Capabilities::agy(Some("1.4.2")));
    submit(&mut old, "a");
    assert_eq!(submit(&mut old, "b"), Vec::new());
    assert_eq!(submit(&mut old, "c"), Vec::new());
    stage(&mut old, "a", PromptStage::Started);
    assert_eq!(event(&mut old, turn_ended()), vec![write("b", false)], "one turn at a time");
    stage(&mut old, "a", PromptStage::Completed);
    stage(&mut old, "b", PromptStage::Started);
    assert_eq!(event(&mut old, turn_ended()), vec![write("c", false)]);
}

/// A steer is agy's from its send: nothing takes it back while agy holds it, and one agy never took in (`Cancelled`
/// before `Steered`) returns to the box.
#[test]
fn an_agy_steer_agy_holds_is_never_withdrawable_and_comes_back_if_never_taken_in() {
    let mut q = Queue::new(Capabilities::agy(Some("1.5.27")));
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    assert_eq!(submit(&mut q, "b"), vec![write("b", true)], "written mid-turn at once");
    stage(&mut q, "b", PromptStage::Queued);
    assert!(q.withdrawable().is_empty());
    assert!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 3).is_empty(), "no withdraw reaches agy");
    stage(&mut q, "b", PromptStage::Steered);
    assert!(q.withdrawable().is_empty());

    submit(&mut q, "c");
    stage(&mut q, "c", PromptStage::Queued);
    event(&mut q, turn_ended());
    stage(&mut q, "a", PromptStage::Cancelled);
    stage(&mut q, "b", PromptStage::Cancelled);
    assert!(stage(&mut q, "c", PromptStage::Cancelled).is_empty(), "back with the rest of its turn's, once idle");
    assert_eq!(event(&mut q, ChatEvent::Run { run: RunState::Idle }), vec![returned(&["c"])], "only the steer agy never took");
}

/// A `Queued` heard after a prompt's `Steered` (the reconciler took the steer in on the read its queuing ran) never puts
/// it back: it is the turn's.
#[test]
fn a_steer_heard_queued_after_it_was_steered_stays_the_turns() {
    let mut q = Queue::new(Capabilities::agy(Some("1.5.27")));
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Steered);
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.prompts()[1].stage, Stage::Taken);
    event(&mut q, turn_ended());
    stage(&mut q, "a", PromptStage::Completed);
    assert!(event(&mut q, ChatEvent::Run { run: RunState::Idle }).is_empty());
    assert!(q.prompts().is_empty(), "nothing of the turn is left waiting: {:?}", q.prompts());

    // Claude still puts a started prompt back behind the turn.
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Started);
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.prompts()[1].stage, Stage::Queued);
}

/// Agy names each prompt of an ended turn in its own event: two steers it never took go back as one hand-back, oldest
/// first, ahead of the draft, never the later one first.
#[test]
fn agy_steers_let_go_as_a_turn_ends_go_back_together_in_send_order() {
    let mut q = Queue::new(Capabilities::agy(Some("1.5.27")));
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    for raw in ["first", "second"] {
        submit(&mut q, raw);
        stage(&mut q, raw, PromptStage::Queued);
    }
    q.apply(QueueInput::EditDraft { text: "typing".into() }, 3);
    event(&mut q, ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
    for raw in ["a", "first", "second"] {
        assert!(stage(&mut q, raw, PromptStage::Cancelled).is_empty(), "{raw}");
    }
    assert_eq!(event(&mut q, ChatEvent::Run { run: RunState::Idle }), vec![returned(&["first", "second"])]);
    assert_eq!(q.draft(), "text first\n\ntext second\n\ntyping");
    assert!(q.prompts().is_empty());
}

#[test]
fn agy_stop_writes_nothing_until_the_prompt_replies() {
    let mut q = Queue::new(Capabilities::agy(Some("1.5.0")));
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    q.apply(QueueInput::EditDraft { text: "draft".into() }, 2);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: vec![id("a")] }]);
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "one cancel per turn");
    assert_eq!(submit(&mut q, "b"), Vec::new());
    assert_eq!(event(&mut q, ChatEvent::Run { run: RunState::Running }), Vec::new(), "the turn's card cancelled, its RPC still open");
    assert_eq!(event(&mut q, ChatEvent::TurnEnded { ok: false, interrupted: true, local: false, text: None }), vec![write("b", false)]);
    assert_eq!(q.draft(), "", "the submit emptied it; the stop left it");
}

#[test]
fn an_agy_stop_with_no_prompt_rpc_open_never_holds_the_next_prompt() {
    // Before the session opened: agy drops the held prompt and no RPC will reply.
    let mut q = Queue::new(Capabilities::agy(Some("1.6.0")));
    assert_eq!(submit(&mut q, "a"), vec![write("a", false)]);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: Vec::new() }]);
    assert_eq!(stage(&mut q, "a", PromptStage::Cancelled), vec![returned(&["a"])]);
    assert!(!q.cancelling(), "nothing is left to reply");
    assert_eq!(submit(&mut q, "b"), vec![write("b", false)]);
    // A detached card: agy cancels it and goes idle with no `TurnEnded`.
    let mut q = Queue::new(Capabilities::agy(Some("1.6.0")));
    event(&mut q, ChatEvent::Run { run: RunState::RequiresAction });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: Vec::new() }]);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    assert_eq!(submit(&mut q, "b"), vec![write("b", false)]);
}

#[test]
fn a_stop_reaches_agys_detached_work_and_waits_for_no_reply() {
    let mut q = Queue::new(Capabilities::agy(Some("1.6.0")));
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "nothing runs");
    event(&mut q, ChatEvent::Detached { active: true });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: Vec::new() }]);
    assert!(!q.cancelling(), "no prompt RPC will reply");
    assert_eq!(submit(&mut q, "a"), vec![write("a", false)]);
    event(&mut q, ChatEvent::Detached { active: false });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: Vec::new() }], "the prompt's own turn");
    event(&mut q, ChatEvent::Detached { active: true });
    assert_eq!(event(&mut q, exit()), vec![returned(&["a"])]);
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "the host that worked is gone");
}

#[test]
fn agy_send_now_stops_the_turn_and_sends_the_held_prompt_after() {
    let mut q = Queue::new(Capabilities::agy(Some("1.2.0")));
    submit(&mut q, "a");
    assert_eq!(q.apply(QueueInput::SendNow, 2), Vec::new(), "nothing held");
    submit(&mut q, "b");
    stage(&mut q, "a", PromptStage::Started);
    assert_eq!(q.apply(QueueInput::Arm { prompt: id("a") }, 2), Vec::new(), "⌃Enter on the running prompt stops nothing");
    assert_eq!(q.apply(QueueInput::Arm { prompt: id("b") }, 2), vec![QueueEffect::Interrupt { for_prompts: vec![id("a")] }]);
    assert_eq!(event(&mut q, turn_ended()), vec![write("b", false)]);
}

#[test]
fn claudes_next_prompt_is_never_armed_withdrawn_or_named_before_it_starts() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    // Claude says `queued` for every prompt it reads, the one it runs next included.
    stage(&mut q, "a", PromptStage::Queued);
    assert!(q.turn_active(), "Stop still has a's turn to stop");
    assert_eq!(q.apply(QueueInput::Arm { prompt: id("a") }, 2), Vec::new(), "Send now would stop its own turn");
    assert_eq!(q.armed(), None);
    assert_eq!(q.withdrawable(), Vec::<PromptId>::new());
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("a") }, 2), Vec::new());
    assert_eq!(q.apply(QueueInput::Stop, 2), vec![QueueEffect::Interrupt { for_prompts: Vec::new() }]);
}

#[test]
fn a_turn_claude_runs_of_its_own_does_not_take_the_prompt_waiting_for_it() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    assert_eq!(q.apply(QueueInput::Stop, 2), vec![QueueEffect::Interrupt { for_prompts: Vec::new() }], "naming a would spare it");
    event(&mut q, turn_ended());
    assert_eq!(q.prompts()[0].stage, Stage::Sending);
    assert_eq!(event(&mut q, exit()), vec![returned(&["a"])]);
}

#[test]
fn a_held_agy_prompt_withdraws_at_once() {
    let mut q = Queue::new(Capabilities::agy(None));
    submit(&mut q, "a");
    submit(&mut q, "b");
    assert_eq!(q.withdrawable(), vec![id("b")]);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), vec![returned(&["b"])]);
    assert_eq!(q.draft(), "text b");

    // Agy has no queue to withdraw from: a written prompt is never the driver's to cancel.
    let mut steer = Queue::new(Capabilities::agy(Some("1.5.0")));
    submit(&mut steer, "a");
    submit(&mut steer, "b");
    stage(&mut steer, "b", PromptStage::Queued);
    assert_eq!(steer.apply(QueueInput::Withdraw { prompt: id("b") }, 2), Vec::new());
}

#[test]
fn a_stop_names_no_stale_turn_once_idle_or_a_stream_of_claudes_own_begins() {
    let mut q = Queue::new(Capabilities::claude());
    let bare = vec![QueueEffect::Interrupt { for_prompts: Vec::new() }];
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    assert_eq!(q.apply(QueueInput::Stop, 2), bare, "idle ended a's turn though no TurnEnded came");

    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Started);
    event(&mut q, turn_ended());
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    event(&mut q, ChatEvent::StreamStart { message_id: "own".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    assert_eq!(q.apply(QueueInput::Stop, 2), bare, "a stream naming no prompt after b's end is not b's turn");
}

#[test]
fn a_streamed_prompt_the_cli_cancels_before_it_starts_leaves_the_turn() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    submit(&mut q, "b");
    stage(&mut q, "a", PromptStage::Started);
    event(
        &mut q,
        ChatEvent::StreamStart { message_id: "m".into(), model: None, effort: None, prompts: vec![id("a"), id("b")], settles_each: false },
    );
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), vec![returned(&["b"])]);
    assert_eq!(q.apply(QueueInput::Stop, 2), vec![QueueEffect::Interrupt { for_prompts: vec![id("a")] }]);
}

#[test]
fn a_cli_cancelled_prompt_that_never_started_returns_and_a_started_one_does_not() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    submit(&mut q, "b");
    stage(&mut q, "a", PromptStage::Started);
    assert_eq!(stage(&mut q, "a", PromptStage::Cancelled), Vec::new());
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), vec![returned(&["b"])]);
}

#[test]
fn versions_compare_by_major_and_minor() {
    let steers = |v: &str| Capabilities::agy(Some(v)).writes_mid_turn;
    assert!(steers("1.5.0") && steers("1.5.21") && steers("agy 1.6") && steers("v2.0.0") && steers("1.10.0-beta"));
    assert!(!steers("1.4.99") && !steers("0.9") && !steers("") && !steers("dev"));
    assert!(!Capabilities::agy(None).writes_mid_turn && Capabilities::claude().writes_mid_turn);
}

#[test]
fn returned_texts_join_ahead_of_the_draft() {
    let texts = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(return_to_box("draft", &texts(&["one", " ", "two"])), "one\n\ntwo\n\ndraft");
    assert_eq!(return_to_box("  ", &texts(&["one"])), "one");
    assert_eq!(return_to_box("draft", &texts(&["", "\n"])), "draft");
}

#[test]
fn history_collapses_repeats_and_slots_taken_back_texts_by_time() {
    assert_eq!(history_entries([" a ", "a", "", "b", "a"]), vec!["a", "b", "a"]);
    let turn = |text: &str, at_ms: i64| Turn {
        uuid: text.into(),
        uuids: Vec::new(),
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: Some(at_ms),
        kind: TurnKind::User { text: text.into(), images: Vec::new() },
    };
    let timed = [Timed { text: "late".into(), at_ms: 99 }, Timed { text: "early".into(), at_ms: 15 }];
    let entries = session_prompts(&[turn("one", 10), turn("two", 20)], &["pending".into()], &timed);
    assert_eq!(entries, vec!["one", "early", "two", "pending", "late"]);
}

#[test]
fn recall_steps_through_history_until_the_text_is_edited() {
    let entries: Vec<String> = ["one", "two"].iter().map(|s| s.to_string()).collect();
    let mut q = Queue::new(Capabilities::claude());
    assert!(q.recall(Direction::Up, (0, 0), &entries));
    assert_eq!(q.draft(), "two");
    assert!(q.recall(Direction::Up, (0, 0), &entries));
    assert_eq!(q.draft(), "one");
    assert!(!q.recall(Direction::Up, (0, 0), &entries), "the oldest stops");
    assert!(q.recall(Direction::Down, (3, 3), &entries));
    assert!(q.recall(Direction::Down, (3, 3), &entries));
    assert_eq!(q.draft(), "", "past the newest empties the box");
    q.recall(Direction::Up, (0, 0), &entries);
    q.apply(QueueInput::EditDraft { text: "two!".into() }, 1);
    assert!(!q.recall(Direction::Up, (0, 0), &entries), "an edited recall is the user's draft");
    assert!(!q.recall(Direction::Down, (4, 4), &entries));
    assert_eq!(q.draft(), "two!");
    assert_eq!(recall_step(Direction::Up, "", (0, 1), &entries, None), None, "a selection keeps the key");
    let lines: Vec<String> = ["one", "two\nlines"].iter().map(|s| s.to_string()).collect();
    let at = |index: usize| Recall { index, text: lines[index].clone() };
    assert_eq!(recall_step(Direction::Up, "two\nlines", (9, 9), &lines, Some(&at(1))), None, "↑ only from the first line");
    assert_eq!(recall_step(Direction::Down, "two\nlines", (0, 0), &lines, Some(&at(1))), None, "↓ only from the last line");
    assert!(recall_step(Direction::Up, "two\nlines", (2, 2), &lines, Some(&at(1))).is_some());
}

#[test]
fn codex_queues_behind_steers_on_send_now_and_keeps_its_queue_across_a_stop() {
    let mut q = Queue::new(Capabilities::codex());
    assert_eq!(submit(&mut q, "a"), vec![write("a", false)]);
    stage(&mut q, "a", PromptStage::Started);
    assert_eq!(submit(&mut q, "b"), vec![write("b", true)], "thread/queue/add");
    assert_eq!(q.apply(QueueInput::Arm { prompt: id("c") }, 2), Vec::new());
    submit(&mut q, "c");
    assert_eq!(q.apply(QueueInput::Arm { prompt: id("c") }, 2), Vec::new(), "armed until Codex names its queue row");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(stage(&mut q, "c", PromptStage::Queued), vec![QueueEffect::SendNow], "⌃Enter steers what waits");
    stage(&mut q, "b", PromptStage::Steered);
    stage(&mut q, "c", PromptStage::Steered);
    assert_eq!(q.withdrawable(), Vec::<PromptId>::new(), "a steered prompt is the turn's");

    submit(&mut q, "d");
    stage(&mut q, "d", PromptStage::Queued);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![QueueEffect::Interrupt { for_prompts: vec![id("a"), id("b"), id("c")] }]);
    event(&mut q, ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
    for raw in ["a", "b", "c"] {
        stage(&mut q, raw, PromptStage::Completed);
    }
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    assert_eq!(q.withdrawable(), vec![id("d")], "a Stop leaves the queue to run next");
    assert_eq!(stage(&mut q, "d", PromptStage::Started), Vec::new());
}

#[test]
fn a_codex_withdraw_that_lost_to_the_drain_is_taken_not_returned() {
    let mut q = Queue::new(Capabilities::codex());
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), vec![QueueEffect::Withdraw { prompt: id("b") }]);
    event(&mut q, turn_ended());
    stage(&mut q, "a", PromptStage::Completed);
    // `thread/queue/delete` answered `deleted: false`: the drained turn carries it.
    assert_eq!(stage(&mut q, "b", PromptStage::Started), Vec::new());
    assert_eq!(event(&mut q, exit()), Vec::new(), "b was taken: nothing returns");
}

#[test]
fn a_codex_without_a_queue_holds_mid_turn_prompts_until_the_turn_ends() {
    let mut q = Queue::new(Capabilities::codex());
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    let info = ChatInfo { provider: Provider::Codex, mid_turn: Some(false), ..ChatInfo::default() };
    event(&mut q, ChatEvent::Info { info });
    assert!(!q.capabilities().writes_mid_turn);
    assert_eq!(submit(&mut q, "b"), Vec::new(), "held");
    assert_eq!(q.withdrawable(), vec![id("b")]);
    assert_eq!(event(&mut q, turn_ended()), vec![write("b", false)], "sent as the next turn once the turn ends");
}

#[test]
fn codex_queue_rows_return_to_the_box_when_its_host_exits() {
    let mut q = Queue::new(Capabilities::codex());
    submit(&mut q, "a");
    stage(&mut q, "a", PromptStage::Started);
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Queued);
    submit(&mut q, "c");
    assert_eq!(event(&mut q, exit()), vec![returned(&["b", "c"])]);
}
