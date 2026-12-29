use super::*;
use crate::backend::chat::{ChatInfo, HostExit, ImageAttachment, PromptStage, ReturnedPrompt, RunState, SendMode};
use crate::backend::transcript::{Turn, TurnKind};

fn id(raw: &str) -> PromptId {
    PromptId(raw.to_string())
}

fn send(q: &mut Queue, raw: &str, mode: SendMode) -> Vec<QueueEffect> {
    q.apply(QueueInput::Submit { prompt: id(raw), text: format!("text {raw}"), images: Vec::new(), mode }, 1)
}

fn submit(q: &mut Queue, raw: &str) -> Vec<QueueEffect> {
    send(q, raw, SendMode::Queue)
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

fn stopped() -> ChatEvent {
    ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None }
}

fn exit() -> ChatEvent {
    ChatEvent::Exit {
        exit: HostExit { code: Some(1), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: true, spawn_failed: false },
    }
}

fn write(raw: &str, place: Placement) -> QueueEffect {
    QueueEffect::Write { prompt: id(raw), text: format!("text {raw}"), images: Vec::new(), place }
}

fn announced(raw: &str, stage: PromptStage) -> QueueEffect {
    QueueEffect::Announce { prompt: id(raw), stage }
}

fn interrupt(names: &[&str], cancel_steers: bool, hold_queue: bool) -> QueueEffect {
    QueueEffect::Interrupt { for_prompts: names.iter().map(|r| id(r)).collect(), cancel_steers, hold_queue }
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

/// A queue with `a` running as its turn.
fn running(caps: Capabilities) -> Queue {
    let mut q = Queue::new(caps);
    assert_eq!(submit(&mut q, "a"), vec![write("a", Placement::Turn)]);
    stage(&mut q, "a", PromptStage::Started);
    q
}

fn shown(q: &Queue, raw: &str) -> Option<PromptStage> {
    q.prompts().iter().find(|p| p.id == id(raw)).and_then(|p| q.shown(p))
}

#[test]
fn idle_every_mode_starts_a_turn() {
    for mode in [SendMode::Queue, SendMode::Steer, SendMode::Interrupt] {
        let agy = [Capabilities::agy(Some("1.5.0")), Capabilities::agy(None)];
        for caps in agy.into_iter().chain([Capabilities::claude(), Capabilities::codex(), Capabilities::opencode()]) {
            let mut q = Queue::new(caps);
            assert_eq!(send(&mut q, "a", mode), vec![write("a", Placement::Turn)], "{mode:?} on {caps:?}");
        }
    }
}

/// Queue waits for the whole turn on every CLI: held by the client (Claude, Agy, OpenCode, a Codex with no queue), or on
/// Codex's own queue; each runs as a turn of its own, oldest first.
#[test]
fn a_queued_prompt_waits_for_the_whole_turn_then_runs_as_its_own() {
    for caps in [Capabilities::claude(), Capabilities::agy(Some("1.5.27")), Capabilities::agy(None), Capabilities::opencode()] {
        let mut q = running(caps);
        assert_eq!(submit(&mut q, "b"), vec![announced("b", PromptStage::Queued)], "held, shown queued: {caps:?}");
        assert_eq!(submit(&mut q, "c"), vec![announced("c", PromptStage::Queued)]);
        assert_eq!(shown(&q, "b"), Some(PromptStage::Queued));
        assert_eq!(q.withdrawable(), vec![id("b"), id("c")]);
        assert_eq!(
            event(
                &mut q,
                ChatEvent::StreamStart { message_id: "m".into(), model: None, effort: None, prompts: vec![id("a")], settles_each: false }
            ),
            Vec::new()
        );
        assert_eq!(event(&mut q, turn_ended()), vec![write("b", Placement::Turn)], "never folded into the running turn");
        stage(&mut q, "a", PromptStage::Completed);
        stage(&mut q, "b", PromptStage::Started);
        assert_eq!(event(&mut q, turn_ended()), vec![write("c", Placement::Turn)], "one turn each");
    }
    let mut q = running(Capabilities::codex());
    assert_eq!(submit(&mut q, "b"), vec![write("b", Placement::Queue)], "thread/queue/add");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.withdrawable(), vec![id("b")]);
}

/// Steer joins the running turn on every CLI that can, and is never given back on request; where the CLI cannot steer
/// (Agy before 1.5) it waits as a queued prompt.
#[test]
fn a_steer_joins_the_running_turn_and_is_never_withdrawable() {
    for caps in [Capabilities::claude(), Capabilities::agy(Some("1.5.27")), Capabilities::codex(), Capabilities::opencode()] {
        let mut q = running(caps);
        submit(&mut q, "queued");
        assert_eq!(send(&mut q, "b", SendMode::Steer), vec![write("b", Placement::Steer)], "passes what is queued: {caps:?}");
        assert_eq!(shown(&q, "b"), Some(PromptStage::Steering));
        stage(&mut q, "b", PromptStage::Steering);
        assert_eq!(shown(&q, "b"), Some(PromptStage::Steering));
        assert!(!q.withdrawable().contains(&id("b")));
        assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 3), Vec::new());
        stage(&mut q, "b", PromptStage::Steered);
        let b = |q: &Queue| q.prompts().iter().find(|p| p.id == id("b")).map(|p| p.stage);
        assert_eq!(b(&q), Some(Stage::Taken));
        stage(&mut q, "b", PromptStage::Queued);
        assert_eq!(b(&q), Some(Stage::Taken), "a late word never puts a steer back");
    }
    let mut old = running(Capabilities::agy(Some("1.4.2")));
    assert_eq!(send(&mut old, "b", SendMode::Steer), vec![announced("b", PromptStage::Queued)], "held as queued");
    assert_eq!(old.withdrawable(), vec![id("b")]);
    assert_eq!(event(&mut old, turn_ended()), vec![write("b", Placement::Turn)]);
}

/// Codex refuses a steer for a turn that takes none (a review, a compaction) and queues it: a normal queued row.
#[test]
fn a_steer_codex_queued_instead_is_a_queued_row() {
    let mut q = running(Capabilities::codex());
    send(&mut q, "b", SendMode::Steer);
    stage(&mut q, "b", PromptStage::Steering);
    assert!(q.withdrawable().is_empty());
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(shown(&q, "b"), Some(PromptStage::Queued));
    assert_eq!(q.withdrawable(), vec![id("b")]);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 3), vec![QueueEffect::Withdraw { prompt: id("b") }]);
}

/// Interrupt & send stops the turn and runs next, ahead of the queue, which keeps its prompts to run after it.
#[test]
fn an_interrupt_stops_the_turn_and_runs_ahead_of_the_queue() {
    for caps in [Capabilities::claude(), Capabilities::agy(Some("1.5.27")), Capabilities::agy(None), Capabilities::opencode()] {
        let mut q = running(caps);
        submit(&mut q, "b");
        assert_eq!(send(&mut q, "now", SendMode::Interrupt), vec![interrupt(&["a"], false, true)], "{caps:?}");
        assert!(q.cancelling());
        assert_eq!(shown(&q, "now"), Some(PromptStage::Sending));
        assert_eq!(q.withdrawable(), vec![id("b")], "an Interrupt's prompt is never taken back");
        let written = |effects: &[QueueEffect]| effects.iter().any(|e| matches!(e, QueueEffect::Write { .. }));
        assert!(!written(&send(&mut q, "steer", SendMode::Steer)), "nothing is written while the cancel settles");
        assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "one cancel");
        let ids: Vec<&str> = q.prompts().iter().map(|p| p.id.0.as_str()).collect();
        assert_eq!(ids, ["a", "b", "now", "steer"], "kept in send order, which the box gets them back in");
        let after = event(&mut q, stopped());
        assert_eq!(after[0], write("now", Placement::Turn), "{caps:?}");
        stage(&mut q, "a", PromptStage::Cancelled);
        stage(&mut q, "now", PromptStage::Started);
        assert!(q.prompts().iter().any(|p| p.id == id("b") && p.stage == Stage::Held), "the queue runs after it");
    }
}

/// On Codex the Interrupt's prompt goes ahead of the rows its stop left paused on Codex's queue.
#[test]
fn a_codex_interrupt_runs_ahead_of_its_paused_queue() {
    let mut q = running(Capabilities::codex());
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(send(&mut q, "now", SendMode::Interrupt), vec![interrupt(&["a"], false, true)]);
    assert_eq!(event(&mut q, stopped()), vec![write("now", Placement::Turn)], "b still waits on Codex's queue");
    assert_eq!(q.withdrawable(), vec![id("b")]);
}

/// A steer the CLI has not read when a stop lands is cancelled back to the box (Claude's `cancel_queued`; Agy and Codex
/// drop it themselves), so nothing runs ahead of an Interrupt's prompt.
#[test]
fn a_stop_cancels_unread_steers_back_to_the_box() {
    let mut q = running(Capabilities::claude());
    send(&mut q, "s", SendMode::Steer);
    stage(&mut q, "s", PromptStage::Steering);
    assert_eq!(send(&mut q, "now", SendMode::Interrupt), vec![interrupt(&["a"], true, true)]);
    assert_eq!(stage(&mut q, "s", PromptStage::Cancelled), vec![returned(&["s"])]);
    assert_eq!(event(&mut q, stopped()), vec![write("now", Placement::Turn)]);

    let mut q = running(Capabilities::claude());
    send(&mut q, "s", SendMode::Steer);
    submit(&mut q, "b");
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&["a"], true, false)]);
    assert!(!q.cancelling(), "Claude's plain Stop waits for nothing");
    stage(&mut q, "s", PromptStage::Cancelled);
    assert_eq!(event(&mut q, stopped()), vec![write("b", Placement::Turn)], "the queue runs after a Stop");
}

/// Send now is Interrupt & send for the oldest queued prompt: the client's own goes as an Interrupt's, and Codex's queue
/// starts once the stopped turn ends.
#[test]
fn send_now_interrupts_for_the_oldest_queued_prompt() {
    let mut q = running(Capabilities::claude());
    assert_eq!(q.apply(QueueInput::SendNow, 2), Vec::new(), "nothing queued");
    submit(&mut q, "b");
    submit(&mut q, "c");
    assert_eq!(q.apply(QueueInput::SendNow, 2), vec![interrupt(&["a"], false, true), announced("b", PromptStage::Sending)]);
    assert_eq!(q.withdrawable(), vec![id("c")]);
    assert_eq!(event(&mut q, stopped()), vec![write("b", Placement::Turn)]);

    let mut q = running(Capabilities::codex());
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.apply(QueueInput::SendNow, 2), vec![interrupt(&["a"], false, false)], "Codex starts its queue after the stop");
}

/// What `ccm session wait` reads: a queued prompt and an Interrupt's still have a turn to run until the CLI starts
/// them, even once written; a steer joins the running turn.
#[test]
fn waiting_turns_count_queued_and_interrupt_prompts_until_they_start() {
    let mut q = running(Capabilities::claude());
    submit(&mut q, "b");
    send(&mut q, "s", SendMode::Steer);
    assert_eq!(q.waiting_turns(), 1, "b; the steer joins a's turn");
    send(&mut q, "now", SendMode::Interrupt);
    assert_eq!(q.waiting_turns(), 2);
    event(&mut q, stopped());
    stage(&mut q, "a", PromptStage::Cancelled);
    stage(&mut q, "s", PromptStage::Cancelled);
    assert_eq!(q.waiting_turns(), 2, "now is written but not started: its turn is still to come");
    stage(&mut q, "now", PromptStage::Started);
    assert_eq!(q.waiting_turns(), 1);
}

#[test]
fn stop_names_the_running_turns_newest_prompts_and_keeps_the_draft() {
    let mut q = Queue::new(Capabilities::claude());
    for n in 0..10 {
        let raw = format!("p{n}");
        send(&mut q, &raw, SendMode::Steer);
        stage(&mut q, &raw, PromptStage::Started);
    }
    submit(&mut q, "waiting");
    q.apply(QueueInput::EditDraft { text: "half typed".into() }, 3);
    let names: Vec<PromptId> = (2..10).map(|n| id(&format!("p{n}"))).collect();
    let stop = QueueEffect::Interrupt { for_prompts: names, cancel_steers: true, hold_queue: false };
    assert_eq!(q.apply(QueueInput::Stop, 4), vec![stop], "steers Claude took may be put back: cancelled too");
    assert_eq!(q.draft(), "half typed");
    assert!(!q.cancelling(), "Claude never waits for the stopped turn before writing");
}

#[test]
fn stop_after_a_turn_ended_still_names_that_turn_so_the_next_one_is_spared() {
    let mut q = running(Capabilities::claude());
    send(&mut q, "b", SendMode::Steer);
    stage(&mut q, "b", PromptStage::Steering);
    event(&mut q, turn_ended());
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "nothing runs: b waits for its start");
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&["a"], true, false)]);
    stage(&mut q, "b", PromptStage::Started);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&["b"], true, false)], "b may still be put back");
}

#[test]
fn idle_stop_does_nothing() {
    let mut q = Queue::new(Capabilities::claude());
    assert_eq!(q.apply(QueueInput::Stop, 1), Vec::new());
}

#[test]
fn a_withdrawn_queue_row_returns_once_codex_cancels_it() {
    let mut q = running(Capabilities::codex());
    submit(&mut q, "b");
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), Vec::new(), "still sending: not Codex's to give back");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), vec![QueueEffect::Withdraw { prompt: id("b") }]);
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), Vec::new(), "one withdraw in flight");
    q.apply(QueueInput::EditDraft { text: "mine".into() }, 3);
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), vec![returned(&["b"])]);
    assert_eq!(q.draft(), "text b\n\nmine");
}

#[test]
fn a_held_prompt_withdraws_at_once() {
    let mut q = running(Capabilities::claude());
    submit(&mut q, "b");
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("b") }, 2), vec![returned(&["b"])]);
    assert_eq!(q.draft(), "text b");
    assert_eq!(event(&mut q, turn_ended()), Vec::new(), "nothing left to write");
}

#[test]
fn a_crash_returns_every_untaken_prompt_in_order_including_a_put_back() {
    let mut q = running(Capabilities::claude());
    send(&mut q, "b", SendMode::Steer);
    submit(&mut q, "c");
    stage(&mut q, "b", PromptStage::Started);
    stage(&mut q, "b", PromptStage::Steering);
    assert_eq!(event(&mut q, exit()), vec![returned(&["b", "c"])]);
    assert!(q.prompts().is_empty());
    assert_eq!(event(&mut q, exit()), Vec::new(), "returned exactly once");
}

/// A prompt goes back with its images beside its text; one with an image alone goes back too, leaving the draft as it was.
#[test]
fn a_returned_prompt_carries_its_images_and_an_image_alone_still_returns() {
    let mut q = running(Capabilities::codex());
    let mode = SendMode::Queue;
    q.apply(QueueInput::Submit { prompt: id("b"), text: "with a shot".into(), images: vec![shot("one"), shot("two")], mode }, 1);
    q.apply(QueueInput::Submit { prompt: id("c"), text: String::new(), images: vec![shot("alone")], mode }, 1);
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

/// Agy, Codex and OpenCode name each prompt of an ended turn in its own event, after `TurnEnded`: two steers it never took go back
/// as one hand-back, oldest first, ahead of the draft, also when an Interrupt's prompt is written as their fates arrive.
#[test]
fn steers_let_go_as_a_turn_ends_go_back_together_in_send_order() {
    let clis = [
        (Capabilities::agy(Some("1.5.27")), PromptStage::Cancelled),
        (Capabilities::codex(), PromptStage::Completed),
        (Capabilities::opencode(), PromptStage::Completed),
    ];
    for ((caps, ran), interrupt) in clis.into_iter().flat_map(|cli| [(cli, false), (cli, true)]) {
        let mut q = running(caps);
        for raw in ["first", "second"] {
            send(&mut q, raw, SendMode::Steer);
            stage(&mut q, raw, PromptStage::Steering);
        }
        q.apply(QueueInput::EditDraft { text: "typing".into() }, 3);
        if interrupt {
            send(&mut q, "now", SendMode::Interrupt);
            q.apply(QueueInput::EditDraft { text: "typing".into() }, 3);
        }
        let want = if interrupt { vec![write("now", Placement::Turn)] } else { Vec::new() };
        assert_eq!(event(&mut q, stopped()), want, "steers dropped with the turn never hold the Interrupt's prompt: {caps:?}");
        for (raw, fate) in [("a", ran), ("first", PromptStage::Cancelled)] {
            assert!(stage(&mut q, raw, fate).is_empty(), "{raw} on {caps:?}");
        }
        assert_eq!(stage(&mut q, "second", PromptStage::Cancelled), vec![returned(&["first", "second"])]);
        assert_eq!(q.draft(), "text first\n\ntext second\n\ntyping");
    }
}

/// Each CLI names what a Stop drops one prompt at a time, oldest first (Claude's `queue-stop`, lines 52 and 53).
#[test]
fn prompts_a_stop_drops_go_back_together_in_send_order() {
    let drop =
        |q: &mut Queue, raws: &[&str]| -> Vec<QueueEffect> { raws.iter().flat_map(|raw| stage(q, raw, PromptStage::Cancelled)).collect() };
    let steer = |q: &mut Queue, said: PromptStage| {
        for raw in ["first", "second"] {
            send(q, raw, SendMode::Steer);
            stage(q, raw, PromptStage::Steering);
            stage(q, raw, said);
        }
    };
    for caps in [Capabilities::claude(), Capabilities::agy(Some("1.5.27")), Capabilities::codex(), Capabilities::opencode()] {
        let mut q = Queue::new(caps);
        ["a", "first", "second"].into_iter().for_each(|raw| {
            send(&mut q, raw, SendMode::Steer);
        });
        q.apply(QueueInput::Stop, 3);
        assert_eq!(drop(&mut q, &["a", "first", "second"]), vec![returned(&["a", "first", "second"])], "before it opened: {caps:?}");
    }

    let mut q = running(Capabilities::claude());
    steer(&mut q, PromptStage::Steering);
    q.apply(QueueInput::Stop, 3);
    assert_eq!(drop(&mut q, &["first", "second"]), vec![returned(&["first", "second"])], "held unread by Claude");

    let mut q = running(Capabilities::claude());
    steer(&mut q, PromptStage::Started);
    q.apply(QueueInput::Stop, 3);
    let mut back = Vec::new();
    for raw in ["first", "second"] {
        back.extend(stage(&mut q, raw, PromptStage::Steering));
        back.extend(stage(&mut q, raw, PromptStage::Cancelled));
    }
    assert_eq!(back, vec![returned(&["first", "second"])], "taken by Claude and put back");
}

/// Only what is let go together waits for each other: a prompt sent since the Stop, or one the CLI goes on to run, holds
/// nothing back.
#[test]
fn a_dropped_prompt_waits_for_no_prompt_its_stop_did_not_reach() {
    let mut q = Queue::new(Capabilities::codex());
    submit(&mut q, "a");
    q.apply(QueueInput::Stop, 3);
    submit(&mut q, "since");
    assert_eq!(stage(&mut q, "a", PromptStage::Cancelled), vec![returned(&["a"])]);

    let mut q = running(Capabilities::codex());
    for raw in ["row", "steer"] {
        send(&mut q, raw, if raw == "row" { SendMode::Queue } else { SendMode::Steer });
    }
    q.apply(QueueInput::Stop, 3);
    stage(&mut q, "row", PromptStage::Queued);
    assert_eq!(stage(&mut q, "steer", PromptStage::Cancelled), vec![returned(&["steer"])], "the row runs after the Stop");

    let mut q = running(Capabilities::claude());
    for raw in ["refused", "unread"] {
        send(&mut q, raw, SendMode::Steer);
        stage(&mut q, raw, PromptStage::Steering);
    }
    assert_eq!(stage(&mut q, "refused", PromptStage::Cancelled), vec![returned(&["refused"])], "no Stop: unread is still to run");
}

/// The driver says `Steering` as it sends a steer into a running turn, so one unheard at `TurnEnded` came after its end.
#[test]
fn a_steer_that_crosses_the_turns_end_starts_the_next_turn_ahead_of_what_is_queued() {
    let codex = Capabilities { queues: false, ..Capabilities::codex() };
    for caps in [Capabilities::agy(Some("1.5.31")), codex, Capabilities::opencode()] {
        let mut q = running(caps);
        submit(&mut q, "queued");
        assert_eq!(send(&mut q, "crossed", SendMode::Steer), [write("crossed", Placement::Steer)]);
        assert_eq!(event(&mut q, turn_ended()), [], "the CLI starts crossed: queued waits for its turn to end");
        assert!(q.turn_active(), "Stop reaches the turn on its way");
        stage(&mut q, "a", PromptStage::Completed);
        assert_eq!(event(&mut q, ChatEvent::Run { run: RunState::Idle }), []);
        if caps.provider == Provider::Codex {
            assert_eq!(stage(&mut q, "crossed", PromptStage::Steering), [], "Codex says so even as it starts a turn for it");
        }
        stage(&mut q, "crossed", PromptStage::Started);
        assert_eq!(event(&mut q, turn_ended()), [write("queued", Placement::Turn)]);
    }
}

/// `queue-stale` (lines 71–75): `turn/steer` out, `turn/completed` in, then the refusal and the steer's own `turn/start`.
#[test]
fn a_steer_codex_left_unanswered_at_the_turns_end_keeps_its_place_ahead_of_what_is_queued() {
    for fate in [PromptStage::Started, PromptStage::Completed, PromptStage::Cancelled] {
        let mut q = running(Capabilities { queues: false, ..Capabilities::codex() });
        submit(&mut q, "queued");
        send(&mut q, "steer", SendMode::Steer);
        stage(&mut q, "steer", PromptStage::Steering);
        stage(&mut q, "steer", PromptStage::Sending);
        assert_eq!(event(&mut q, turn_ended()), [], "queued waits for Codex's answer");
        stage(&mut q, "a", PromptStage::Completed);
        assert_eq!(event(&mut q, ChatEvent::Run { run: RunState::Idle }), []);
        assert!(q.turn_active(), "Stop reaches the turn on its way");
        let after = stage(&mut q, "steer", fate);
        let next = write("queued", Placement::Turn);
        match fate {
            PromptStage::Started => assert_eq!(event(&mut q, turn_ended()), [next]),
            PromptStage::Completed => assert_eq!(after, [next], "the ended turn took it"),
            _ => assert_eq!(after, [returned(&["steer"]), next], "dropped with the ended turn"),
        }
    }
}

/// Codex drains its queue before it refuses the steer, so the row's turn runs with the Interrupt's prompt still held.
#[test]
fn stop_works_after_an_interrupt_that_met_an_unanswered_steer_and_a_queued_row() {
    let mut q = running(Capabilities::codex());
    submit(&mut q, "row");
    stage(&mut q, "row", PromptStage::Queued);
    send(&mut q, "steer", SendMode::Steer);
    stage(&mut q, "steer", PromptStage::Steering);
    stage(&mut q, "steer", PromptStage::Sending);
    event(&mut q, turn_ended());
    stage(&mut q, "a", PromptStage::Completed);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    send(&mut q, "now", SendMode::Interrupt);
    assert!(!q.cancelling(), "no turn runs whose end would come");
    stage(&mut q, "row", PromptStage::Started);
    stage(&mut q, "steer", PromptStage::Cancelled);
    assert_eq!(q.apply(QueueInput::Stop, 2), [interrupt(&["row"], false, true)]);
    assert_eq!(event(&mut q, turn_ended()), [write("now", Placement::Turn)]);
}

#[test]
fn an_unanswered_steer_codex_queues_after_all_is_a_queued_row() {
    let mut q = running(Capabilities::codex());
    send(&mut q, "steer", SendMode::Steer);
    stage(&mut q, "steer", PromptStage::Steering);
    stage(&mut q, "steer", PromptStage::Sending);
    event(&mut q, turn_ended());
    stage(&mut q, "a", PromptStage::Completed);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    let mut idle = q.clone();
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    stage(&mut q, "steer", PromptStage::Queued);
    assert_eq!(q.withdrawable(), vec![id("steer")]);
    send(&mut q, "now", SendMode::Interrupt);
    assert_eq!(event(&mut q, turn_ended()), [write("now", Placement::Turn)], "it waits for no row on Codex's paused queue");

    stage(&mut idle, "steer", PromptStage::Queued);
    assert_eq!(send(&mut idle, "now", SendMode::Interrupt), [write("now", Placement::Turn)], "nothing runs to wait for");
}

#[test]
fn a_steer_that_crosses_into_the_turn_codex_drained_from_its_queue_is_that_turns() {
    let mut q = running(Capabilities::codex());
    assert_eq!(submit(&mut q, "row"), [write("row", Placement::Queue)]);
    stage(&mut q, "row", PromptStage::Queued);
    assert_eq!(send(&mut q, "crossed", SendMode::Steer), [write("crossed", Placement::Steer)]);
    event(&mut q, turn_ended());
    stage(&mut q, "a", PromptStage::Completed);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    stage(&mut q, "row", PromptStage::Started);
    stage(&mut q, "crossed", PromptStage::Steering);
    let crossed = q.prompts().iter().find(|p| p.id == id("crossed")).unwrap();
    assert_eq!(q.shown(crossed), Some(PromptStage::Steering));
}

/// `queue-fold` (lines 120–134): a steer Claude took is put back on its queue by the stop and starts at once, ahead of
/// what the stop made way for, unless the stop cancels it too.
#[test]
fn a_claude_interrupt_cancels_a_steer_claude_may_put_back() {
    let mut q = running(Capabilities::claude());
    send(&mut q, "steer", SendMode::Steer);
    stage(&mut q, "steer", PromptStage::Steering);
    stage(&mut q, "steer", PromptStage::Started);
    assert_eq!(send(&mut q, "now", SendMode::Interrupt), vec![interrupt(&["a", "steer"], true, true)]);
    // Claude puts it back (`put_back`), stops a's turn, and the stop's `cancel_queued` cancels it.
    assert!(stage(&mut q, "steer", PromptStage::Steering).is_empty());
    assert!(event(&mut q, stopped()).is_empty(), "the put-back steer would run ahead of now");
    stage(&mut q, "a", PromptStage::Cancelled);
    assert_eq!(stage(&mut q, "steer", PromptStage::Cancelled), vec![returned(&["steer"]), write("now", Placement::Turn)]);
}

/// Two Interrupts in a row: the first goes `Ahead`, so Codex keeps its queue paused until the second has run.
#[test]
fn a_second_interrupt_keeps_codex_s_queue_paused_behind_the_first() {
    let mut q = running(Capabilities::codex());
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Queued);
    assert_eq!(send(&mut q, "one", SendMode::Interrupt), vec![interrupt(&["a"], false, true)]);
    assert!(send(&mut q, "two", SendMode::Interrupt).is_empty(), "one stop for both");
    assert_eq!(event(&mut q, stopped()), vec![write("one", Placement::Ahead)]);
    stage(&mut q, "a", PromptStage::Completed);
    stage(&mut q, "one", PromptStage::Started);
    assert_eq!(event(&mut q, turn_ended()), vec![write("two", Placement::Turn)], "the last goes as a plain turn");
    assert_eq!(q.withdrawable(), vec![id("b")], "b still waits on Codex's queue");
}

/// A steer the turn took keeps its stage in a snapshot, so a window attaching mid-turn counts it steered in.
#[test]
fn a_snapshot_shows_a_taken_steer_steered() {
    let mut q = running(Capabilities::codex());
    send(&mut q, "s", SendMode::Steer);
    stage(&mut q, "s", PromptStage::Steered);
    assert_eq!((shown(&q, "a"), shown(&q, "s")), (Some(PromptStage::Started), Some(PromptStage::Steered)));
}

#[test]
fn agy_stop_writes_nothing_until_the_prompt_replies() {
    let mut q = running(Capabilities::agy(Some("1.5.0")));
    q.apply(QueueInput::EditDraft { text: "draft".into() }, 2);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&["a"], false, false)]);
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "one cancel per turn");
    assert_eq!(send(&mut q, "b", SendMode::Steer), Vec::new());
    assert_eq!(event(&mut q, ChatEvent::Run { run: RunState::Running }), Vec::new(), "the turn's card cancelled, its RPC still open");
    assert_eq!(event(&mut q, stopped()), vec![write("b", Placement::Turn)]);
    assert_eq!(q.draft(), "", "the submit emptied it; the stop left it");
}

#[test]
fn an_agy_stop_with_no_prompt_rpc_open_never_holds_the_next_prompt() {
    // Before the session opened: agy drops the held prompt and no RPC will reply.
    let mut q = Queue::new(Capabilities::agy(Some("1.6.0")));
    assert_eq!(submit(&mut q, "a"), vec![write("a", Placement::Turn)]);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&[], false, false)]);
    assert_eq!(stage(&mut q, "a", PromptStage::Cancelled), vec![returned(&["a"])]);
    assert!(!q.cancelling(), "nothing is left to reply");
    assert_eq!(submit(&mut q, "b"), vec![write("b", Placement::Turn)]);
    // A detached card: agy cancels it and goes idle with no `TurnEnded`.
    let mut q = Queue::new(Capabilities::agy(Some("1.6.0")));
    event(&mut q, ChatEvent::Run { run: RunState::RequiresAction });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&[], false, false)]);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    assert_eq!(submit(&mut q, "b"), vec![write("b", Placement::Turn)]);
}

/// A refused send says `Cancelled` and `Idle` and ends no turn, so a Stop sent before the client heard has none to wait for.
#[test]
fn a_stop_that_crosses_a_refused_send_settles() {
    let agy = [Capabilities::agy(Some("1.5.27")), Capabilities::agy(None)];
    for caps in agy.into_iter().chain([Capabilities::claude(), Capabilities::codex(), Capabilities::opencode()]) {
        for urgent in [false, true] {
            let mut q = Queue::new(caps);
            submit(&mut q, "a");
            if urgent {
                send(&mut q, "now", SendMode::Interrupt);
            } else {
                assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&[], false, false)], "{caps:?}");
            }
            let mut after = stage(&mut q, "a", PromptStage::Cancelled);
            after.extend(event(&mut q, ChatEvent::Run { run: RunState::Idle }));
            let next = if urgent { vec![write("now", Placement::Turn)] } else { Vec::new() };
            assert_eq!(after, [vec![returned(&["a"])], next].concat(), "{caps:?}");
            assert!(!q.cancelling(), "nothing is left to end: {caps:?}");
        }
    }
}

/// A turn's `Idle` can be heard once the next turn's prompt is written and stopped: only that turn's end settles its Stop.
#[test]
fn a_late_idle_never_settles_the_next_turns_stop() {
    let mut q = running(Capabilities::agy(Some("1.5.27")));
    submit(&mut q, "b");
    assert_eq!(event(&mut q, turn_ended()), vec![write("b", Placement::Turn)]);
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&[], false, false)]);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    assert_eq!(send(&mut q, "c", SendMode::Steer), Vec::new(), "b's stop still settles");
    stage(&mut q, "b", PromptStage::Started);
    assert_eq!(event(&mut q, stopped()), vec![write("c", Placement::Turn)]);
}

/// OpenCode gives back what a Stop reached before any turn took it with no `TurnEnded`, so nothing marks it again after
/// the last turn's `Idle`.
#[test]
fn a_late_idle_never_splits_what_the_next_turns_stop_drops() {
    let mut q = running(Capabilities::opencode());
    submit(&mut q, "b");
    assert_eq!(event(&mut q, turn_ended()), vec![write("b", Placement::Turn)]);
    assert_eq!(send(&mut q, "c", SendMode::Steer), vec![write("c", Placement::Steer)]);
    q.apply(QueueInput::Stop, 3);
    event(&mut q, ChatEvent::Run { run: RunState::Idle });
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), Vec::new(), "c was let go with it");
    assert_eq!(stage(&mut q, "c", PromptStage::Cancelled), vec![returned(&["b", "c"])]);
    assert!(!q.cancelling(), "nothing is left to end");
}

#[test]
fn a_stop_reaches_agys_detached_work_and_waits_for_no_reply() {
    let mut q = Queue::new(Capabilities::agy(Some("1.6.0")));
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "nothing runs");
    event(&mut q, ChatEvent::Detached { active: true });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&[], false, false)]);
    assert!(!q.cancelling(), "no prompt RPC will reply");
    assert_eq!(send(&mut q, "now", SendMode::Interrupt), vec![write("now", Placement::Turn)], "detached work is no turn to stop");
    event(&mut q, ChatEvent::Detached { active: false });
    assert_eq!(q.apply(QueueInput::Stop, 3), vec![interrupt(&[], false, false)], "the prompt's own turn");
    event(&mut q, ChatEvent::Detached { active: true });
    assert_eq!(event(&mut q, exit()), vec![returned(&["now"])]);
    assert_eq!(q.apply(QueueInput::Stop, 3), Vec::new(), "the host that worked is gone");
}

#[test]
fn claudes_next_prompt_is_never_withdrawn_or_named_before_it_starts() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    // Claude says `queued` for every prompt it reads, the one it runs next included.
    stage(&mut q, "a", PromptStage::Queued);
    assert!(q.turn_active(), "Stop still has a's turn to stop");
    assert_eq!(q.apply(QueueInput::SendNow, 2), Vec::new(), "Send now would stop its own turn");
    assert_eq!(q.withdrawable(), Vec::<PromptId>::new());
    assert_eq!(q.apply(QueueInput::Withdraw { prompt: id("a") }, 2), Vec::new());
    assert_eq!(q.apply(QueueInput::Stop, 2), vec![interrupt(&[], false, false)]);
}

#[test]
fn a_turn_claude_runs_of_its_own_does_not_take_the_prompt_waiting_for_it() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    event(&mut q, ChatEvent::Run { run: RunState::Running });
    assert_eq!(q.apply(QueueInput::Stop, 2), vec![interrupt(&[], false, false)], "naming a would spare it");
    event(&mut q, turn_ended());
    assert_eq!(q.prompts()[0].stage, Stage::Sending);
    assert_eq!(event(&mut q, exit()), vec![returned(&["a"])]);
}

#[test]
fn a_stop_names_no_stale_turn_once_idle_or_a_stream_of_claudes_own_begins() {
    let mut q = running(Capabilities::claude());
    let bare = vec![interrupt(&[], false, false)];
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
    send(&mut q, "b", SendMode::Steer);
    stage(&mut q, "a", PromptStage::Started);
    event(
        &mut q,
        ChatEvent::StreamStart { message_id: "m".into(), model: None, effort: None, prompts: vec![id("a"), id("b")], settles_each: false },
    );
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), vec![returned(&["b"])]);
    assert_eq!(q.apply(QueueInput::Stop, 2), vec![interrupt(&["a"], false, false)]);
}

#[test]
fn a_cli_cancelled_prompt_that_never_started_returns_and_a_started_one_does_not() {
    let mut q = Queue::new(Capabilities::claude());
    submit(&mut q, "a");
    send(&mut q, "b", SendMode::Steer);
    stage(&mut q, "a", PromptStage::Started);
    assert_eq!(stage(&mut q, "a", PromptStage::Cancelled), Vec::new());
    assert_eq!(stage(&mut q, "b", PromptStage::Cancelled), vec![returned(&["b"])]);
}

#[test]
fn versions_compare_by_major_and_minor() {
    let steers = |v: &str| Capabilities::agy(Some(v)).steers;
    assert!(steers("1.5.0") && steers("1.5.21") && steers("agy 1.6") && steers("v2.0.0") && steers("1.10.0-beta"));
    assert!(!steers("1.4.99") && !steers("0.9") && !steers("") && !steers("dev"));
    assert!(!Capabilities::agy(None).steers && Capabilities::claude().steers && Capabilities::codex().steers);
    assert!(Capabilities::codex().queues && !Capabilities::claude().queues && !Capabilities::agy(Some("1.6")).queues);
    let opencode = Capabilities::for_provider(Provider::OpenCode, None);
    assert!(opencode.steers && !opencode.queues, "its own queue starts by itself after a failed turn");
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
fn a_codex_withdraw_that_lost_to_the_drain_is_taken_not_returned() {
    let mut q = running(Capabilities::codex());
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
fn a_codex_without_a_queue_holds_queued_prompts_and_still_steers() {
    let mut q = running(Capabilities::codex());
    let info = ChatInfo { provider: Provider::Codex, mid_turn: Some(false), ..ChatInfo::default() };
    event(&mut q, ChatEvent::Info { info });
    assert!(!q.capabilities().queues && q.capabilities().steers);
    assert_eq!(submit(&mut q, "b"), vec![announced("b", PromptStage::Queued)], "held");
    assert_eq!(send(&mut q, "s", SendMode::Steer), vec![write("s", Placement::Steer)], "turn/steer needs no queue");
    assert_eq!(q.withdrawable(), vec![id("b")]);
    stage(&mut q, "s", PromptStage::Steered);
    assert_eq!(event(&mut q, turn_ended()), vec![write("b", Placement::Turn)], "sent as the next turn once the turn ends");
}

#[test]
fn a_detached_agy_card_does_not_hold_back_a_new_turn() {
    let mut q = Queue::new(Capabilities::agy(Some("1.5.30")));
    event(&mut q, ChatEvent::Detached { active: true });
    event(&mut q, ChatEvent::Run { run: RunState::RequiresAction });
    assert_eq!(submit(&mut q, "next"), vec![write("next", Placement::Turn)], "no turn runs: starts immediately");
}

#[test]
fn codex_queue_rows_return_to_the_box_when_its_host_exits() {
    let mut q = running(Capabilities::codex());
    submit(&mut q, "b");
    stage(&mut q, "b", PromptStage::Queued);
    submit(&mut q, "c");
    assert_eq!(event(&mut q, exit()), vec![returned(&["b", "c"])]);
}

#[test]
fn a_send_during_turn_release_passes_queued_prompts_without_stopping_the_task() {
    let info = ChatInfo { provider: Provider::Agy, version: Some("1.5.31".into()), ..ChatInfo::default() };
    let mut q = running(Capabilities::of(&info));
    let work = |label: &str| Activity { label: Some(label.into()), background: 2, ..Activity::default() };
    let turn = |a: &Activity| ComposerTurn::of(RunState::Running, true, Some(a), Some(&info));
    for label in ["responding", "thinking", "tool:run_command", "requesting", "retrying"] {
        assert_eq!(turn(&work(label)), ComposerTurn::Foreground, "{label} with background work still has a foreground turn");
    }
    let wait = work(WAITING_TASKS);
    assert_eq!(turn(&wait), ComposerTurn::WaitingOnTasks);
    for mode in [SendMode::Queue, SendMode::Steer, SendMode::Interrupt] {
        let mut branch = q.clone();
        assert_eq!(event(&mut branch, ChatEvent::Activity { activity: wait.clone() }), []);
        assert_eq!(send(&mut branch, "next", turn(&wait).send_mode(mode)), [write("next", Placement::Steer)]);
        stage(&mut branch, "next", PromptStage::Steered);
        assert_eq!(event(&mut branch, turn_ended()), []);
    }
    assert_eq!(ComposerTurn::of(RunState::RequiresAction, true, Some(&wait), Some(&info)), ComposerTurn::Foreground);
    let old = ChatInfo { version: Some("1.4.9".into()), ..info };
    assert_eq!(ComposerTurn::of(RunState::Running, true, Some(&wait), Some(&old)), ComposerTurn::Foreground);
    // Even without an explicit Activity rewrite, Queue itself drains on WAITING_TASKS, one prompt at a time.
    assert_eq!(submit(&mut q, "first"), [announced("first", PromptStage::Queued)]);
    assert_eq!(submit(&mut q, "second"), [announced("second", PromptStage::Queued)]);
    assert_eq!(event(&mut q, ChatEvent::Activity { activity: wait.clone() }), [write("first", Placement::Steer)]);
    assert_eq!(q.withdrawable(), [id("second")], "only the oldest queued prompt drains; the rest stay withdrawable");
    assert_eq!(q.shown(&q.prompts()[1]), Some(PromptStage::Steering));
    assert_eq!(submit(&mut q, "third"), [announced("third", PromptStage::Queued)]);
    assert_eq!(event(&mut q, ChatEvent::Activity { activity: wait.clone() }), [], "a second wait tick never double-drains while in flight");
    stage(&mut q, "first", PromptStage::Steering);
    stage(&mut q, "first", PromptStage::Steered);
    assert_eq!(event(&mut q, ChatEvent::Activity { activity: work("responding") }), []);
    assert_eq!(event(&mut q, ChatEvent::Activity { activity: wait.clone() }), [write("second", Placement::Steer)]);
    assert_eq!(q.withdrawable(), [id("third")]);
    stage(&mut q, "second", PromptStage::Steered);
    assert_eq!(event(&mut q, turn_ended()), [write("third", Placement::Turn)]);
}

#[test]
fn waiting_tasks_never_drains_queued_prompts_during_a_card_cancel_or_old_agy() {
    let wait = ChatEvent::Activity { activity: Activity { label: Some(WAITING_TASKS.into()), background: 1, ..Activity::default() } };
    // A pending permission/question card holds queued prompts back.
    let mut card = running(Capabilities::agy(Some("1.5.31")));
    assert_eq!(submit(&mut card, "q1"), [announced("q1", PromptStage::Queued)]);
    event(&mut card, ChatEvent::Run { run: RunState::RequiresAction });
    assert_eq!(event(&mut card, wait.clone()), []);
    assert_eq!(card.withdrawable(), [id("q1")]);
    // A Stop in flight holds queued prompts until the cancelled RPC replies.
    let mut stopping = running(Capabilities::agy(Some("1.5.31")));
    assert_eq!(submit(&mut stopping, "q1"), [announced("q1", PromptStage::Queued)]);
    let _ = stopping.apply(QueueInput::Stop, 0);
    assert_eq!(event(&mut stopping, wait.clone()), []);
    // Agy < 1.5 cannot steer concurrently, so queued prompts wait for TurnEnded.
    let mut old = running(Capabilities::agy(Some("1.4.9")));
    assert_eq!(submit(&mut old, "q1"), [announced("q1", PromptStage::Queued)]);
    assert_eq!(event(&mut old, wait), []);
    assert_eq!(old.withdrawable(), [id("q1")]);
}

#[test]
fn detached_tasks_do_not_hold_the_next_turn_on_any_provider() {
    for provider in Provider::ALL {
        let info = ChatInfo { provider, version: Some("1.5.31".into()), ..ChatInfo::default() };
        let mut q = running(Capabilities::of(&info));
        event(&mut q, turn_ended());
        event(&mut q, ChatEvent::Run { run: RunState::Idle });
        if provider == Provider::Agy {
            event(&mut q, ChatEvent::Detached { active: true });
        }
        let work = Activity { background: 1, ..Activity::default() };
        let turn = ComposerTurn::of(RunState::Idle, false, Some(&work), Some(&info));
        assert_eq!(turn, ComposerTurn::Idle);
        assert_eq!(send(&mut q, "next", turn.send_mode(SendMode::Queue)), [write("next", Placement::Turn)]);
        assert_eq!(ComposerTurn::of(RunState::Idle, true, Some(&work), Some(&info)), ComposerTurn::Foreground);
    }
}
