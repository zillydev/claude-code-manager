//! Agy's steps read as agy writes them: a prompt and the blocks a step holds settle once the step is in the database,
//! mid-turn and in detached work alike, so the transcript and the live fold never both draw them; a prompt sent as a
//! turn ends is named and classified with its own turn; a `refusal` carries the reset time its error step names. A
//! view's tail reading a user step names its prompt at once, a snapshot carries that name, and a live block settles on
//! the finished step that holds it, whichever read finds that step first.

use ccm_domain::backend::chat::{BlockKind, ChatCommand, ChatEvent, PromptId, PromptStage, RunState, StepBlock, TurnFailure};
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::machines::host::{LiveTurn, ViewItem};
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::agy::agy_step_uuid;

use super::Harness;
use super::agy::{ended, info, planner, step, steps_db};
use super::script::{Factory, Scripted, next};
use crate::{MAIN, field};

fn block(host: &Scripted, message_id: &str, index: u32, text: &str) {
    let m = message_id.to_string();
    host.say(ChatEvent::BlockStart { message_id: m.clone(), index, block: BlockKind::Text, tool_name: None, tool_id: None });
    host.say(ChatEvent::Delta { message_id: m.clone(), index, text: text.into() });
    host.say(ChatEvent::BlockStop { message_id: m, index });
}

fn uuid(s: &SessionId, idx: u64) -> String {
    agy_step_uuid(uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}")), idx).to_string()
}

/// The transcript agy's steps render as: a user step, then one reply of every answering step after it.
fn file(s: &SessionId, user: u64, answers: &[u64]) -> Vec<Turn> {
    let turn = |uuids: Vec<String>, kind: TurnKind| Turn {
        uuid: uuids[0].clone(),
        uuids,
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: None,
        kind,
    };
    let reply =
        TurnKind::Assistant { model: None, effort: None, fast: None, context_tokens: None, block_times: Vec::new(), blocks: Vec::new() };
    vec![
        turn(vec![uuid(s, user)], TurnKind::User { text: "go".into(), images: Vec::new() }),
        turn(answers.iter().map(|idx| uuid(s, *idx)).collect(), reply),
    ]
}

/// A window's fold of everything `s` heard, `prompt` sent from it.
fn fold(h: &mut Harness, s: &SessionId, prompt: &PromptId) -> LiveTurn {
    let mut live = LiveTurn::new();
    live.sent(prompt.clone(), "go".into(), Vec::new(), false);
    h.chats(s).iter().for_each(|e| live.apply(e));
    live
}

/// The step uuids `events` named `prompt` by.
fn named(events: &[ChatEvent], prompt: &PromptId) -> Vec<String> {
    let of = |e: &ChatEvent| if let ChatEvent::PromptSettled { prompt: p, uuid } = e { (p == prompt).then(|| uuid.clone()) } else { None };
    events.iter().filter_map(of).collect()
}

/// An Agy session whose database holds step 0, running `go`'s turn.
fn running(h: &mut Harness, started: &std::sync::mpsc::Receiver<Scripted>) -> (SessionId, rusqlite::Connection, PromptId, Scripted) {
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = steps_db(h, &s);
    step(&db, 0, 14, 3);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(started);
    host.say(info("1.5.22", None));
    host.say(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    host.say(ChatEvent::StreamStart {
        message_id: "agy-1".into(),
        model: None,
        effort: None,
        prompts: vec![prompt.clone()],
        settles_each: false,
    });
    (s, db, prompt, host)
}

#[test]
fn steps_agy_writes_mid_turn_settle_what_they_hold_before_the_turn_ends() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, prompt, host) = running(&mut h, &started);
    block(&host, "agy-1", 0, "looking");
    step(&db, 1, 14, 3);
    planner(&db, 2, &[StepBlock::Text]);
    host.say(ChatEvent::BlockStart { message_id: "agy-1".into(), index: 1, block: BlockKind::Text, tool_name: None, tool_id: None });
    let events = h.chats(&s);
    assert!(!events.iter().any(|e| matches!(e, ChatEvent::TurnEnded { .. })));
    assert!(events.contains(&ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: uuid(&s, 1) }), "{events:#?}");
    assert!(events.contains(&ChatEvent::Settled { message_id: "agy-1".into(), index: 0, uuid: uuid(&s, 2) }), "{events:#?}");
    let live = fold(&mut h, &s, &prompt);
    let file = file(&s, 1, &[2]);
    let view = live.view(&file);
    let drawn: Vec<u32> = view
        .iter()
        .flat_map(|i| if let ViewItem::Reply { blocks, .. } = i { blocks.clone() } else { Vec::new() })
        .map(|b| b.index)
        .collect();
    assert_eq!((view.len(), drawn), (3, vec![1]), "the two shown steps, then only the block still streaming: {view:#?}");
}

#[test]
fn a_user_step_a_views_tail_reads_names_its_prompt_before_any_block() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, prompt, _host) = running(&mut h, &started);
    step(&db, 1, 14, 3);
    assert!(named(&h.chats(&s), &prompt).is_empty(), "no wire event read the step yet");
    h.hosts.before_disk_delta(&s);
    h.hosts.before_disk_delta(&s);
    assert_eq!(named(&h.chats(&s), &prompt), [uuid(&s, 1)], "named once, by its step");
    let live = fold(&mut h, &s, &prompt);
    let shown = file(&s, 1, &[2]);
    let view = live.view(&shown[..1]);
    assert!(view.iter().all(|i| matches!(i, ViewItem::Turn(_))), "the step draws the prompt alone: {view:#?}");
}

#[test]
fn a_snapshot_mid_turn_carries_the_name_a_tails_read_gave_the_prompt() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, prompt, _host) = running(&mut h, &started);
    step(&db, 1, 14, 3);
    h.hosts.before_disk_delta(&s);
    h.chat(&s, MAIN, ChatCommand::Snapshot);
    let snap = h.chat_until(&s, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    let ChatEvent::Snapshot { snapshot } = snap.event else { panic!("not a snapshot") };
    let live = LiveTurn::from_snapshot(&snapshot);
    let names: Vec<_> = live.prompts().iter().map(|p| (p.prompt.clone(), p.settled_as.clone())).collect();
    assert_eq!(names, [(prompt, Some(uuid(&s, 1)))]);
    let shown = file(&s, 1, &[2]);
    let view = live.view(&shown[..1]);
    assert!(view.iter().all(|i| matches!(i, ViewItem::Turn(_))), "a window built from it draws the prompt once: {view:#?}");
}

/// The database can show a finished step before the wire stops its last block (a preamble streamed just before a
/// slow tool): the step settles the blocks it holds at once, open or not, on whichever read comes first, so the window
/// that draws the step never draws them live too.
#[test]
fn a_finished_step_settles_the_blocks_it_holds_even_before_they_stop() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, prompt, host) = running(&mut h, &started);
    host.say(text_start(0));
    host.say(ChatEvent::Delta { message_id: "agy-1".into(), index: 0, text: "Let me look.".into() });
    step(&db, 1, 14, 3);
    planner(&db, 2, &[StepBlock::Text, StepBlock::Call("c1".into())]);
    h.hosts.before_disk_delta(&s);
    assert!(h.chats(&s).contains(&settled(&s, 0, 2)), "the open preamble settles on the step that holds it");
    let (live, shown) = (fold(&mut h, &s, &prompt), file(&s, 1, &[2]));
    assert!(live.view(&shown).iter().all(|i| matches!(i, ViewItem::Turn(_))), "drawn once");
    host.say(ChatEvent::BlockStop { message_id: "agy-1".into(), index: 0 });
    host.say(call_start(1, "c1"));
    host.say(ChatEvent::BlockStop { message_id: "agy-1".into(), index: 1 });
    assert!(h.chats(&s).contains(&settled(&s, 1, 2)), "the call settles on its step as the wire shows it");
}

/// A read can find the step holding a call together with the newer result step agy just wrote: the call settles on
/// its own step, which the delta drawing it holds, never on the result step that delta may lack; a block no step
/// holds yet waits for the one that does.
#[test]
fn a_block_settles_on_the_step_that_holds_it_not_the_newest() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, _, host) = running(&mut h, &started);
    host.say(text_start(0));
    host.say(ChatEvent::BlockStop { message_id: "agy-1".into(), index: 0 });
    host.say(call_start(1, "c1"));
    host.say(ChatEvent::BlockStop { message_id: "agy-1".into(), index: 1 });
    step(&db, 1, 14, 3);
    planner(&db, 2, &[StepBlock::Text, StepBlock::Call("c1".into())]);
    step(&db, 3, 132, 1);
    host.say(text_start(2));
    h.hosts.before_disk_delta(&s);
    let events = h.chats(&s);
    let on: Vec<(u32, String)> = events
        .iter()
        .filter_map(|e| if let ChatEvent::Settled { index, uuid, .. } = e { Some((*index, uuid.clone())) } else { None })
        .collect();
    assert_eq!(on, [(0, uuid(&s, 2)), (1, uuid(&s, 2))], "the answer streaming now waits for its own step: {events:#?}");
    planner(&db, 4, &[StepBlock::Text]);
    host.say(ChatEvent::BlockStop { message_id: "agy-1".into(), index: 2 });
    assert!(h.chats(&s).contains(&settled(&s, 2, 4)));
}

fn text_start(index: u32) -> ChatEvent {
    ChatEvent::BlockStart { message_id: "agy-1".into(), index, block: BlockKind::Text, tool_name: None, tool_id: None }
}

fn call_start(index: u32, id: &str) -> ChatEvent {
    let (tool_name, tool_id) = (Some("run_command".into()), Some(id.into()));
    ChatEvent::BlockStart { message_id: "agy-1".into(), index, block: BlockKind::ToolUse, tool_name, tool_id }
}

fn settled(s: &SessionId, index: u32, step: u64) -> ChatEvent {
    ChatEvent::Settled { message_id: "agy-1".into(), index, uuid: uuid(s, step) }
}

#[test]
fn a_follow_up_with_an_earlier_prompts_text_is_named_by_its_own_step_on_a_tails_read() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, first, host) = running(&mut h, &started);
    step(&db, 1, 14, 3);
    step(&db, 2, 15, 3);
    host.say(ended());
    host.say(ChatEvent::Run { run: RunState::Idle });
    let next = h.send(&s, MAIN, "go");
    host.say(ChatEvent::Prompt { prompt: next.clone(), stage: PromptStage::Started });
    step(&db, 3, 14, 3);
    assert!(named(&h.chats(&s), &next).is_empty(), "the Started read ran before agy wrote the step");
    h.hosts.before_disk_delta(&s);
    let events = h.chats(&s);
    assert_eq!((named(&events, &first), named(&events, &next)), (vec![uuid(&s, 1)], vec![uuid(&s, 3)]), "{events:#?}");
}

#[test]
fn a_system_message_agy_writes_mid_turn_is_no_step_a_block_settles_on() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, _, host) = running(&mut h, &started);
    block(&host, "agy-1", 0, "running the build");
    step(&db, 1, 14, 3);
    planner(&db, 2, &[StepBlock::Text]);
    step(&db, 3, 101, 3);
    host.say(ChatEvent::BlockStart { message_id: "agy-1".into(), index: 1, block: BlockKind::Text, tool_name: None, tool_id: None });
    let settled: Vec<ChatEvent> = h.chats(&s).into_iter().filter(|e| matches!(e, ChatEvent::Settled { .. })).collect();
    assert_eq!(settled, [ChatEvent::Settled { message_id: "agy-1".into(), index: 0, uuid: uuid(&s, 2) }], "a notice holds no block");
}

#[test]
fn a_detached_stretch_settles_its_blocks_on_its_own_steps() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, prompt, host) = running(&mut h, &started);
    block(&host, "agy-1", 0, "started the build");
    step(&db, 1, 14, 3);
    step(&db, 2, 15, 3);
    host.say(ended());
    host.say(ChatEvent::Run { run: RunState::Idle });
    host.say(ChatEvent::Detached { active: true });
    host.say(ChatEvent::StreamStart { message_id: "agy-2".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    block(&host, "agy-2", 0, "build finished");
    step(&db, 3, 15, 3);
    host.say(ChatEvent::Detached { active: false });
    let events = h.chats(&s);
    assert!(events.contains(&ChatEvent::Settled { message_id: "agy-2".into(), index: 0, uuid: uuid(&s, 3) }), "{events:#?}");
    let live = fold(&mut h, &s, &prompt);
    assert!(!live.is_streaming(), "the stretch is over");
    let file = file(&s, 1, &[2, 3]);
    let view = live.view(&file);
    assert!(view.iter().all(|item| matches!(item, ViewItem::Turn(_))), "nothing draws twice: {view:#?}");
}

#[test]
fn a_prompt_sent_as_a_turn_ends_is_named_and_classified_with_its_own_turn() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, first, host) = running(&mut h, &started);
    step(&db, 1, 14, 3);
    step(&db, 2, 15, 3);
    let second = h.steer(&s, MAIN, "second");
    assert_eq!(host.prompts(), [("go".to_string(), false), ("second".to_string(), true)], "the queue saw the turn running");
    for event in [
        ended(),
        ChatEvent::Prompt { prompt: first.clone(), stage: PromptStage::Completed },
        ChatEvent::Run { run: RunState::Idle },
        ChatEvent::Prompt { prompt: second.clone(), stage: PromptStage::Started },
        ChatEvent::Run { run: RunState::Running },
    ] {
        host.say(event);
    }
    for (idx, step_type) in [(3, 14), (4, 15), (5, 17)] {
        step(&db, idx, step_type, 3);
    }
    host.say(ended());
    let events = h.chats(&s);
    let named = |p: &PromptId| named(&events, p);
    assert_eq!((named(&first), named(&second)), (vec![uuid(&s, 1)], vec![uuid(&s, 3)]), "{events:#?}");
    let failures: Vec<&TurnFailure> =
        events.iter().filter_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure) } else { None }).collect();
    assert_eq!(failures.iter().map(|f| f.prompts.clone()).collect::<Vec<_>>(), [vec![second]], "the error step is the second turn's");
    let oks: Vec<bool> = events.iter().filter_map(|e| if let ChatEvent::TurnEnded { ok, .. } = e { Some(*ok) } else { None }).collect();
    assert_eq!(oks, [true, false], "only the turn its error step ends failed");
}

#[test]
fn a_refusal_reads_its_reset_time_and_text_from_the_error_step() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, db, prompt, host) = running(&mut h, &started);
    step(&db, 1, 14, 3);
    let text = r#"API error (attempt 1): {"error":{"code":429,"message":"You have exhausted your capacity. Resets in 3h","status":"RESOURCE_EXHAUSTED"}}"#;
    let payload = field(24, &field(3, &field(2, text.as_bytes())));
    db.execute("INSERT INTO steps (idx, step_type, status, step_payload) VALUES (2, 17, 3, ?1)", [payload])
        .unwrap_or_else(|e| panic!("{e}"));
    let generic = TurnFailure {
        kind: "quota_exhausted".into(),
        status: None,
        message: "agy refused the turn: the model's quota is exhausted".into(),
        resets_at: None,
        action_url: None,
        prompts: vec![prompt.clone()],
        texts: Vec::new(),
        stop_reason: None,
        limit: None,
    };
    host.say(ChatEvent::Failure { failure: generic });
    host.say(ChatEvent::TurnEnded { ok: false, interrupted: false, local: false, text: None });
    let events = h.chats(&s);
    let failures: Vec<&TurnFailure> =
        events.iter().filter_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure) } else { None }).collect();
    let [failure] = failures[..] else { panic!("one failure: {failures:#?}") };
    assert_eq!((failure.kind.as_str(), failure.status, failure.prompts.clone()), ("quota_exhausted", Some(429), vec![prompt]));
    assert!(failure.message.contains("Resets in 3h") && failure.resets_at.is_some(), "{failure:#?}");
}

#[test]
fn a_resumed_session_retries_only_with_a_completed_answer_or_tool_step() {
    for (kind, status, retry) in [(15, 3, true), (132, 3, true), (15, 6, false), (15, 7, false), (15, 8, false)] {
        let (factory, started) = Factory::new();
        let mut h = Harness::new(factory);
        h.window(MAIN);
        let s = h.session(Provider::Agy);
        let db = steps_db(&h, &s);
        for (idx, ty) in [(0, 14), (1, 17), (2, 23), (3, 101)] {
            step(&db, idx, ty, 3);
        }
        step(&db, 4, kind, status);
        let prompt = h.send(&s, MAIN, "go");
        let host = next(&started);
        assert!(host.spec.resume);
        host.say(info("1.5.22", None));
        host.say(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started });
        host.say(ChatEvent::Run { run: RunState::Running });
        step(&db, 5, 14, 3);
        let api = br#"{"error":{"code":404,"message":"Requested entity was not found."}}"#;
        db.execute("INSERT INTO steps (idx, step_type, status, error_details) VALUES (6, 15, 7, ?1)", [field(2, api)]).unwrap();
        host.say(ended());
        host.say(ChatEvent::Prompt { prompt, stage: PromptStage::Completed });
        host.say(ChatEvent::Run { run: RunState::Idle });
        host.say(ChatEvent::Activity { activity: Default::default() });
        let snap = super::snapshot(&mut h, &s);
        if retry {
            assert_eq!(snap.run, RunState::Running);
            assert!(snap.failure.is_none() && snap.activity.ended.is_none());
            assert_eq!(snap.activity.retry, Some((1, 2)));
            assert_eq!(snap.prompts[0].text, "go");
            h.chat(&s, MAIN, ChatCommand::Stop);
            h.chat_until(&s, "interrupted", |e| matches!(e, ChatEvent::TurnEnded { interrupted: true, .. }));
        } else {
            assert_eq!(snap.run, RunState::Idle);
            assert_eq!(snap.failure.unwrap().texts, ["go"]);
            assert!(snap.activity.retry.is_none());
        }
    }
}
