//! An Agy steer through the hosts layer, scripted as agy 1.5.27 runs one: the steered-over prompt RPC hands over at
//! once, agy streams the rest of its reply (or finishes the running tool), writes the steer's user step, and only then
//! answers it. The steer waits as agy's (`Steering`, never withdrawable) until a read finds the user step saying exactly
//! what it said; it is taken in there, between the reply it steered and its own. One agy never wrote goes back to the
//! box, after a last read, at the turn's end or a Close, and never takes another prompt's step; a step no prompt of a
//! turn took is never the next turn's.

use ccm_domain::backend::chat::{
    BlockKind, ChatCommand, ChatEvent, ImageAttachment, PromptId, PromptStage, RunState, SendMode, StepBlock, returned_texts,
};
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::machines::host::{LiveTurn, ViewItem};
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::agy::agy_step_uuid;

use super::Harness;
use super::agy::{ended, images_only, info, planner, step, steps_db, user};
use super::script::{Factory, Scripted, next};
use crate::MAIN;

const MESSAGE: &str = "agy-1";

fn start(host: &Scripted, index: u32, block: BlockKind, tool: Option<&str>) {
    let (tool_name, tool_id) = (tool.map(|_| "run_command".to_owned()), tool.map(str::to_owned));
    host.say(ChatEvent::BlockStart { message_id: MESSAGE.into(), index, block, tool_name, tool_id });
}

fn delta(host: &Scripted, index: u32, text: &str) {
    host.say(ChatEvent::Delta { message_id: MESSAGE.into(), index, text: text.into() });
}

fn stop(host: &Scripted, index: u32) {
    host.say(ChatEvent::BlockStop { message_id: MESSAGE.into(), index });
}

fn staged(prompt: &PromptId, stage: PromptStage) -> ChatEvent {
    ChatEvent::Prompt { prompt: prompt.clone(), stage }
}

fn uuid_of(s: &SessionId, idx: u64) -> String {
    agy_step_uuid(uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}")), idx).to_string()
}

fn named(s: &SessionId, prompt: &PromptId, idx: u64) -> ChatEvent {
    ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: uuid_of(s, idx) }
}

fn image() -> ImageAttachment {
    ImageAttachment { media_type: "image/png".into(), base64: "iVBORw0KGgo=".into() }
}

/// An Agy session whose database holds step 0, running `go`'s turn (its user step 1), and a steer sent into it.
struct Steered {
    h: Harness,
    s: SessionId,
    db: rusqlite::Connection,
    first: PromptId,
    steer: PromptId,
    host: Scripted,
}

fn steered() -> Steered {
    steered_as("stop counting", Vec::new())
}

/// `steered`, the steer saying `text` with `images`.
fn steered_as(text: &str, images: Vec<ImageAttachment>) -> Steered {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = steps_db(&h, &s);
    step(&db, 0, 14, 3);
    let first = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.27", None));
    host.say(staged(&first, PromptStage::Started));
    host.say(ChatEvent::Run { run: RunState::Running });
    host.say(ChatEvent::StreamStart {
        message_id: MESSAGE.into(),
        model: None,
        effort: None,
        prompts: vec![first.clone()],
        settles_each: false,
    });
    user(&db, 1, "go");
    let steer = PromptId(uuid::Uuid::new_v4().to_string());
    h.chat(&s, MAIN, ChatCommand::Send { prompt: steer.clone(), text: text.into(), images, mode: SendMode::Steer });
    assert_eq!(host.prompts(), [("go".to_owned(), false), (text.to_owned(), true)], "written at once, never held");
    Steered { h, s, db, first, steer, host }
}

impl Steered {
    /// A window's fold of everything the session heard, both prompts sent from it.
    fn fold(&mut self) -> LiveTurn {
        let mut live = LiveTurn::new();
        live.sent(self.first.clone(), "go".into(), Vec::new(), false);
        live.sent(self.steer.clone(), "stop counting".into(), Vec::new(), true);
        self.h.chats(&self.s).iter().for_each(|e| live.apply(e));
        live
    }

    fn position(&mut self, event: &ChatEvent) -> Option<usize> {
        self.h.chats(&self.s).iter().position(|e| e == event)
    }
}

/// What a window draws live, in order: each prompt's text and each reply's blocks' texts.
fn drawn(live: &LiveTurn) -> Vec<String> {
    let view = live.view(&[]);
    let item = |i: &ViewItem<'_>| match i {
        ViewItem::Prompt(p) => vec![format!("prompt {}", p.text())],
        ViewItem::Reply { blocks, .. } => blocks.iter().map(|b| format!("{:?} {}", b.kind, b.text)).collect(),
        other => vec![format!("{other:?}")],
    };
    view.iter().flat_map(item).collect()
}

#[test]
fn a_steer_sent_while_streaming_is_taken_in_below_the_rest_of_the_reply_and_above_its_own() {
    let mut t = steered();
    start(&t.host, 0, BlockKind::Text, None);
    delta(&t.host, 0, "1\n2\n");
    t.host.say(staged(&t.steer, PromptStage::Steering));
    // The handoff reply ends nothing; the old reply streams on.
    delta(&t.host, 0, "3\n4");
    let queued = t.fold();
    let pending = queued.prompts().iter().find(|p| p.prompt == t.steer).unwrap_or_else(|| panic!("the steer"));
    assert!(!pending.is_taken() && pending.stage == PromptStage::Steering, "a queue row until agy takes it in: {pending:?}");
    assert_eq!(drawn(&queued), ["prompt go", "Text 1\n2\n3\n4"], "the steer is not in the transcript yet");
    assert!(t.position(&staged(&t.steer, PromptStage::Steered)).is_none());

    // The old model call ends (agy's `usage_update` closes the block), its planner step and the steer's user step land.
    stop(&t.host, 0);
    planner(&t.db, 2, &[StepBlock::Text]);
    user(&t.db, 3, "stop counting");
    start(&t.host, 1, BlockKind::Text, None);
    delta(&t.host, 1, "\n\nsteered");
    stop(&t.host, 1);
    planner(&t.db, 4, &[StepBlock::Text]);
    t.host.say(ended());
    t.host.say(staged(&t.first, PromptStage::Completed));
    t.host.say(staged(&t.steer, PromptStage::Completed));

    let (s, steer) = (t.s.clone(), t.steer.clone());
    let taken = t.position(&staged(&steer, PromptStage::Steered)).unwrap_or_else(|| panic!("taken in"));
    let new_block = ChatEvent::BlockStart { message_id: MESSAGE.into(), index: 1, block: BlockKind::Text, tool_name: None, tool_id: None };
    assert!(Some(taken) < t.position(&new_block), "taken in before its reply's block opens: {:#?}", t.h.chats(&s));
    assert!(t.position(&named(&s, &steer, 3)).is_some_and(|at| at > taken), "named by its own step");
    assert!(t.position(&named(&s, &t.first.clone(), 1)).is_some());
    assert_eq!(drawn(&t.fold()), ["prompt go", "Text 1\n2\n3\n4", "prompt stop counting", "Text \n\nsteered"]);
    assert!(t.h.returned_texts(&s).is_empty());
}

#[test]
fn a_steer_sent_during_a_tool_is_taken_in_after_the_tool_and_above_its_reply() {
    let mut t = steered();
    start(&t.host, 0, BlockKind::ToolUse, Some("call_1"));
    delta(&t.host, 0, r#"{"CommandLine":"sleep 6"}"#);
    stop(&t.host, 0);
    planner(&t.db, 2, &[StepBlock::Call("call_1".into())]);
    t.host.say(staged(&t.steer, PromptStage::Steering));
    // The tool finishes on the wire a moment before agy writes its result and the steer's step.
    t.host.say(ChatEvent::ToolDone { tool_id: "call_1".into(), is_error: false });
    assert!(t.position(&staged(&t.steer, PromptStage::Steered)).is_none(), "no user step yet");
    step(&t.db, 3, 132, 3);
    user(&t.db, 4, "stop counting");
    start(&t.host, 1, BlockKind::Text, None);
    delta(&t.host, 1, "slept\nsteered-tool");
    stop(&t.host, 1);
    planner(&t.db, 5, &[StepBlock::Text]);
    t.host.say(ended());
    t.host.say(staged(&t.first, PromptStage::Completed));
    t.host.say(staged(&t.steer, PromptStage::Completed));

    let (s, steer) = (t.s.clone(), t.steer.clone());
    assert!(t.position(&named(&s, &steer, 4)).is_some(), "{:#?}", t.h.chats(&s));
    let drawn = drawn(&t.fold());
    assert_eq!(drawn[0], "prompt go");
    assert!(drawn[1].starts_with("ToolUse"), "{drawn:?}");
    assert_eq!(drawn[2..], ["prompt stop counting", "Text slept\nsteered-tool"]);
}

#[test]
fn a_steer_agy_never_wrote_goes_back_and_never_takes_another_prompts_step() {
    // Stopped: agy cancels the steer before its next model call, so it never writes it.
    let mut t = steered();
    start(&t.host, 0, BlockKind::Text, None);
    delta(&t.host, 0, "1\n2");
    t.host.say(staged(&t.steer, PromptStage::Steering));
    t.h.chat(&t.s, MAIN, ChatCommand::Stop);
    stop(&t.host, 0);
    step(&t.db, 2, 15, 6);
    // A user step after it that holds other words is not its.
    user(&t.db, 3, "something else entirely");
    t.host.say(ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
    t.host.say(staged(&t.first, PromptStage::Cancelled));
    t.host.say(staged(&t.steer, PromptStage::Cancelled));
    t.host.say(ChatEvent::Run { run: RunState::Idle });
    let (s, steer) = (t.s.clone(), t.steer.clone());
    let events = t.h.chats(&s);
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::PromptSettled { prompt, .. } if *prompt == steer)), "{events:#?}");
    assert!(!events.contains(&staged(&steer, PromptStage::Steered)));
    assert_eq!(t.h.returned_texts(&s), ["stop counting"], "back to the box");

    // Ended as done with no step of its own: it never shares the turn's first, and the next turn's prompt takes its own.
    let mut t = steered();
    t.host.say(staged(&t.steer, PromptStage::Steering));
    start(&t.host, 0, BlockKind::Text, None);
    delta(&t.host, 0, "done");
    stop(&t.host, 0);
    planner(&t.db, 2, &[StepBlock::Text]);
    t.host.say(ended());
    t.host.say(staged(&t.first, PromptStage::Completed));
    t.host.say(staged(&t.steer, PromptStage::Completed));
    t.host.say(ChatEvent::Run { run: RunState::Idle });
    let (s, steer) = (t.s.clone(), t.steer.clone());
    let events = t.h.chats(&s);
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::PromptSettled { prompt, .. } if *prompt == steer)), "{events:#?}");
    assert!(events.contains(&staged(&steer, PromptStage::Cancelled)), "a steer no step holds never completes: {events:#?}");
    assert_eq!(t.h.returned_texts(&s), ["stop counting"]);
    assert!(t.fold().prompts().iter().all(|p| p.prompt != steer), "no row is left behind");
    let third = t.h.send(&s, MAIN, "third");
    t.host.say(staged(&third, PromptStage::Started));
    user(&t.db, 3, "third");
    t.host.say(ended());
    assert!(t.h.chats(&s).contains(&named(&s, &third, 3)), "{:#?}", t.h.chats(&s));
}

#[test]
fn a_pending_steer_is_agys_and_never_withdrawable_until_taken_in() {
    let mut t = steered();
    t.host.say(staged(&t.steer, PromptStage::Steering));
    let (s, steer) = (t.s.clone(), t.steer.clone());
    t.h.chat(&s, MAIN, ChatCommand::Withdraw { prompt: steer.clone() });
    let events = t.h.chats(&s);
    let offered = events.iter().any(|e| matches!(e, ChatEvent::Withdrawable { prompts, .. } if prompts.contains(&steer)));
    assert!(!offered, "agy gives no steer back: {events:#?}");
    assert!(t.h.returned_texts(&s).is_empty() && t.host.prompts().len() == 2, "a withdraw does nothing");
    user(&t.db, 2, "stop counting");
    start(&t.host, 0, BlockKind::Text, None);
    let live = t.fold();
    let taken = live.prompts().iter().find(|p| p.prompt == steer).unwrap_or_else(|| panic!("the steer"));
    assert!(taken.is_taken() && taken.stage == PromptStage::Steered, "{taken:?}");
}

/// Whether `steer` was taken in by user step `idx` (`Steered`, then named by it).
fn taken_by(t: &mut Steered, steer: &PromptId, idx: u64) -> bool {
    let s = t.s.clone();
    let steered = t.position(&staged(steer, PromptStage::Steered));
    steered.is_some() && steered < t.position(&named(&s, steer, idx))
}

#[test]
fn a_steer_whose_step_landed_before_agy_said_it_holds_it_is_heard_queued_then_steered_and_stays_taken() {
    let mut t = steered();
    start(&t.host, 0, BlockKind::Text, None);
    user(&t.db, 2, "stop counting");
    t.host.say(staged(&t.steer, PromptStage::Steering));
    let steer = t.steer.clone();
    let queued = t.position(&staged(&steer, PromptStage::Steering));
    assert!(queued.is_some() && queued < t.position(&staged(&steer, PromptStage::Steered)), "{:#?}", t.h.chats(&t.s.clone()));
    assert!(taken_by(&mut t, &steer, 2));
    let live = t.fold();
    let p = live.prompts().iter().find(|p| p.prompt == steer).unwrap_or_else(|| panic!("the steer"));
    assert!(p.is_taken() && p.stage == PromptStage::Steered, "{p:?}");
    t.host.say(ended());
    t.host.say(staged(&t.first, PromptStage::Completed));
    t.host.say(staged(&steer, PromptStage::Completed));
    t.host.say(ChatEvent::Run { run: RunState::Idle });
    assert!(t.h.returned_texts(&t.s.clone()).is_empty(), "a steer agy took never comes back");
}

#[test]
fn a_steer_is_taken_in_only_by_a_step_saying_exactly_what_it_said() {
    let mut t = steered_as("continue", Vec::new());
    t.host.say(staged(&t.steer, PromptStage::Steering));
    user(&t.db, 2, "do not continue");
    start(&t.host, 0, BlockKind::Text, None);
    let steer = t.steer.clone();
    assert!(t.position(&staged(&steer, PromptStage::Steered)).is_none(), "a step saying more is not its");
    user(&t.db, 3, "continue");
    start(&t.host, 1, BlockKind::Text, None);
    assert!(taken_by(&mut t, &steer, 3));

    // agy keeps a prompt's text as sent: line ends and edge spaces compare as the same words.
    let mut t = steered_as("  line one\r\nline two  \n", Vec::new());
    t.host.say(staged(&t.steer, PromptStage::Steering));
    user(&t.db, 2, "line one\nline two");
    start(&t.host, 0, BlockKind::Text, None);
    let steer = t.steer.clone();
    assert!(taken_by(&mut t, &steer, 2));
}

#[test]
fn an_image_only_steer_is_taken_in_only_by_a_step_of_as_many_images_and_no_text() {
    let mut t = steered_as("", vec![image()]);
    t.host.say(staged(&t.steer, PromptStage::Steering));
    user(&t.db, 2, "look at this");
    images_only(&t.db, 3, 2);
    start(&t.host, 0, BlockKind::Text, None);
    let steer = t.steer.clone();
    assert!(t.position(&staged(&steer, PromptStage::Steered)).is_none(), "neither a step of words nor of two images is its");
    images_only(&t.db, 4, 1);
    start(&t.host, 1, BlockKind::Text, None);
    assert!(taken_by(&mut t, &steer, 4));

    // agy may write two steers' steps in either order: each takes its own.
    let mut t = steered_as("", vec![image()]);
    t.host.say(staged(&t.steer, PromptStage::Steering));
    let (s, pictured) = (t.s.clone(), t.steer.clone());
    let worded = t.h.steer(&s, MAIN, "and this");
    t.host.say(staged(&worded, PromptStage::Steering));
    user(&t.db, 2, "and this");
    images_only(&t.db, 3, 1);
    start(&t.host, 0, BlockKind::Text, None);
    assert!(taken_by(&mut t, &worded, 2) && taken_by(&mut t, &pictured, 3), "{:#?}", t.h.chats(&s));
}

/// The file as agy's steps render it: one user turn per `(idx, text)`.
fn file(s: &SessionId, users: &[(u64, &str)]) -> Vec<Turn> {
    let turn = |idx: u64, text: &str| Turn {
        uuid: uuid_of(s, idx),
        uuids: vec![uuid_of(s, idx)],
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: None,
        kind: TurnKind::User { text: text.into(), images: Vec::new() },
    };
    users.iter().map(|(idx, text)| turn(*idx, text)).collect()
}

#[test]
fn a_user_step_no_prompt_of_a_stopped_turn_took_is_never_the_next_turns() {
    let mut t = steered();
    t.host.say(staged(&t.steer, PromptStage::Steering));
    t.h.chat(&t.s.clone(), MAIN, ChatCommand::Stop);
    user(&t.db, 2, "something else entirely");
    t.host.say(ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
    t.host.say(staged(&t.first, PromptStage::Cancelled));
    t.host.say(staged(&t.steer, PromptStage::Cancelled));
    t.host.say(ChatEvent::Run { run: RunState::Idle });
    let s = t.s.clone();
    let third = t.h.send(&s, MAIN, "third");
    t.host.say(staged(&third, PromptStage::Started));
    t.host.say(ChatEvent::Run { run: RunState::Running });
    let named_third =
        |t: &mut Steered| t.h.chats(&s).iter().any(|e| matches!(e, ChatEvent::PromptSettled { prompt, .. } if *prompt == third));
    assert!(!named_third(&mut t), "the stopped turn's stray step is not the third's: {:#?}", t.h.chats(&s));
    // Until the file holds the third's own step, its bubble draws live.
    let mut live = LiveTurn::new();
    live.sent(third.clone(), "third".into(), Vec::new(), false);
    t.h.chats(&s).iter().for_each(|e| live.apply(e));
    let shown = file(&s, &[(1, "go"), (2, "something else entirely")]);
    let view = live.view(&shown);
    assert!(view.iter().any(|i| matches!(i, ViewItem::Prompt(p) if p.text() == "third")), "{view:#?}");
    user(&t.db, 3, "third");
    start(&t.host, 0, BlockKind::Text, None);
    assert!(t.h.chats(&s).contains(&named(&s, &third, 3)), "{:#?}", t.h.chats(&s));
}

#[test]
fn a_steer_whose_step_lands_as_its_turn_ends_is_taken_in_not_handed_back() {
    let mut t = steered();
    t.host.say(staged(&t.steer, PromptStage::Steering));
    t.host.say(ended());
    t.host.say(staged(&t.first, PromptStage::Completed));
    user(&t.db, 2, "stop counting");
    t.host.say(staged(&t.steer, PromptStage::Completed));
    t.host.say(ChatEvent::Run { run: RunState::Idle });
    let steer = t.steer.clone();
    assert!(taken_by(&mut t, &steer, 2), "{:#?}", t.h.chats(&t.s.clone()));
    assert!(t.h.returned_texts(&t.s.clone()).is_empty());
}

#[test]
fn a_close_or_quit_takes_in_a_steer_agy_already_wrote_rather_than_handing_it_back() {
    let mut t = steered();
    t.host.say(staged(&t.steer, PromptStage::Steering));
    user(&t.db, 2, "stop counting");
    let s = t.s.clone();
    t.h.chat(&s, MAIN, ChatCommand::Close { force: true });
    let steer = t.steer.clone();
    assert!(taken_by(&mut t, &steer, 2), "{:#?}", t.h.chats(&s));
    assert!(t.h.returned_texts(&s).is_empty(), "the file holds it: it is not handed back too");

    let mut t = steered();
    t.host.say(staged(&t.steer, PromptStage::Steering));
    user(&t.db, 2, "stop counting");
    let s = t.s.clone();
    t.h.hosts.shutdown();
    let steer = t.steer.clone();
    assert!(taken_by(&mut t, &steer, 2), "{:#?}", t.h.chats(&s));
    assert!(t.h.returned.take(&s).unwrap_or_else(|e| panic!("{e}")).is_empty(), "nothing kept for the next launch");
    assert!(t.h.returned_texts(&s).is_empty());
}

#[test]
fn steers_agy_never_took_go_back_together_in_the_order_they_were_sent() {
    let mut t = steered_as("first", Vec::new());
    let s = t.s.clone();
    let second = t.h.steer(&s, MAIN, "second");
    t.host.say(staged(&t.steer, PromptStage::Steering));
    t.host.say(staged(&second, PromptStage::Steering));
    t.h.chat(&s, MAIN, ChatCommand::Stop);
    t.host.say(ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
    t.host.say(staged(&t.first, PromptStage::Cancelled));
    t.host.say(staged(&t.steer, PromptStage::Cancelled));
    t.h.drain();
    t.host.say(staged(&second, PromptStage::Cancelled));
    t.host.say(ChatEvent::Run { run: RunState::Idle });
    let returned: Vec<Vec<String>> =
        t.h.chats(&s)
            .into_iter()
            .filter_map(|e| if let ChatEvent::Returned { returned, .. } = e { Some(returned_texts(&returned)) } else { None })
            .collect();
    assert_eq!(returned, [vec!["first".to_owned(), "second".to_owned()]], "one hand-back, in send order");
}
