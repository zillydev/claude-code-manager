//! Agy through the hosts layer, scripted: steer on agy >= 1.5.0, hold on older ones and while a cancel waits for its
//! reply; the rekey to agy's own id; and the settle against `conversations/<id>.db` (each prompt named by its user
//! step, live blocks settled, an `end_turn` that hides an upstream error turned into a `Failure`).

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{BlockKind, ChatCommand, ChatEvent, ChatInfo, PromptStage, RunState, StepBlock};
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::machines::host::{LiveTurn, ViewItem};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::{Command, Event};
use claude_code_manager_core::store::agy::agy_step_uuid;

use super::Harness;
use super::script::{Factory, Scripted, next};
use crate::MAIN;

pub fn info(version: &str, session: Option<&SessionId>) -> ChatEvent {
    let info = ChatInfo { provider: Provider::Agy, version: Some(version.into()), session: session.cloned(), ..ChatInfo::default() };
    ChatEvent::Info { info }
}

pub fn ended() -> ChatEvent {
    ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None }
}

/// An Agy host of `version` running `first`'s turn.
fn running(h: &mut Harness, started: &std::sync::mpsc::Receiver<Scripted>, version: &str) -> (SessionId, Scripted) {
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let first = h.send(&s, MAIN, "first");
    let host = next(started);
    host.say(info(version, None));
    host.say(ChatEvent::Prompt { prompt: first, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    (s, host)
}

#[test]
fn a_new_agy_steers_an_old_one_holds_and_a_cancel_holds_until_its_reply() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, host) = running(&mut h, &started, "1.5.22");
    let steer = h.steer(&s, MAIN, "steer");
    assert_eq!(host.prompts(), [("first".to_string(), false), ("steer".to_string(), true)]);
    host.say(ChatEvent::Prompt { prompt: steer, stage: PromptStage::Steered });

    let (t, old) = running(&mut h, &started, "1.4.9");
    h.send(&t, MAIN, "later");
    assert_eq!(old.prompts().len(), 1, "held while the turn runs");
    old.say(ended());
    assert_eq!(old.prompts()[1], ("later".to_string(), false), "written as the next turn once the reply came");

    host.say(ended());
    host.say(ChatEvent::Run { run: RunState::Idle });
    let third = h.send(&s, MAIN, "third");
    host.say(ChatEvent::Prompt { prompt: third.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    h.chat(&s, MAIN, ChatCommand::Stop);
    assert!(matches!(host.inputs().last(), Some(DriverInput::Interrupt { .. })));
    h.send(&s, MAIN, "after the stop");
    assert_eq!(host.prompts().len(), 3, "nothing is written while agy cancels");
    host.say(ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: None });
    assert_eq!(host.prompts()[3], ("after the stop".to_string(), false), "the reply ends the cancel");
}

#[test]
fn a_stop_reaches_agys_detached_work_and_one_before_the_session_opened_holds_nothing() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, host) = running(&mut h, &started, "1.5.22");
    host.say(ended());
    host.say(ChatEvent::Run { run: RunState::Idle });
    host.say(ChatEvent::Detached { active: true });
    h.chat(&s, MAIN, ChatCommand::Stop);
    assert_eq!(
        host.inputs().last(),
        Some(&DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }),
        "the background work is stopped"
    );
    h.send(&s, MAIN, "next");
    assert_eq!(host.prompts().len(), 2, "no prompt RPC was open, so nothing waits for a reply");

    let t = h.session(Provider::Agy);
    let early = h.send(&t, MAIN, "early");
    let fresh = next(&started);
    h.chat(&t, MAIN, ChatCommand::Stop);
    assert!(matches!(fresh.inputs().last(), Some(DriverInput::Interrupt { .. })));
    fresh.say(ChatEvent::Prompt { prompt: early, stage: PromptStage::Cancelled });
    assert_eq!(h.returned_texts(&t), ["early"]);
    h.send(&t, MAIN, "after");
    assert_eq!(fresh.prompts().len(), 2, "agy dropped the held prompt: no reply will end the cancel");
}

#[test]
fn a_fresh_session_follows_the_id_agy_minted() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let minted = h.minted(Provider::Agy);
    h.send(&minted, MAIN, "hi");
    let host = next(&started);
    assert_eq!((host.spec.session.clone(), host.spec.resume), (minted.clone(), false));
    let agys = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap_or_else(|e| panic!("{e}"));
    host.say(info("1.5.22", Some(&agys)));
    assert!(h.drain().contains(&Event::SessionRekeyed { from: minted.clone(), to: agys.clone() }));
    host.say(ChatEvent::Run { run: RunState::Running });
    let chats = h.chats(&agys);
    let last = chats.iter().rev().find(|e| !matches!(e, ChatEvent::Activity { .. }));
    assert_eq!(last, Some(&ChatEvent::Run { run: RunState::Running }), "later events name agy's id");
    assert!(matches!(chats.last(), Some(ChatEvent::Activity { activity }) if activity.turn_since_ms.is_some()), "the turn's clock");
    assert_eq!(h.hosts.activity()[0].session, agys);
    h.steer(&agys, MAIN, "steer");
    assert_eq!(host.prompts().len(), 2, "the queue moved with it");
    h.chat(&agys, MAIN, ChatCommand::Snapshot);
    let snap = h.chat_until(&agys, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    assert!(snap.host > 0 && snap.seq > 1, "stamped on the moved host: {snap:?}");
}

pub fn steps_db(h: &Harness, s: &SessionId) -> rusqlite::Connection {
    let path = h.agy_db(s);
    std::fs::create_dir_all(path.parent().unwrap_or_else(|| panic!("a folder"))).unwrap_or_else(|e| panic!("{e}"));
    let db = rusqlite::Connection::open(path).unwrap_or_else(|e| panic!("{e}"));
    let schema = "CREATE TABLE steps (idx integer PRIMARY KEY, step_type integer, status integer, error_details blob, step_payload blob)";
    db.execute(schema, []).unwrap_or_else(|e| panic!("{e}"));
    db
}

pub fn step(db: &rusqlite::Connection, idx: i64, step_type: i64, status: i64) {
    db.execute("INSERT INTO steps (idx, step_type, status) VALUES (?1, ?2, ?3)", [idx, step_type, status])
        .unwrap_or_else(|e| panic!("{e}"));
}

/// A user step holding `words`, as agy writes one for each prompt it takes (`step_payload` 19 → 2).
pub fn user(db: &rusqlite::Connection, idx: i64, words: &str) {
    let payload = crate::field(19, &crate::field(2, words.as_bytes()));
    db.execute("INSERT INTO steps (idx, step_type, status, step_payload) VALUES (?1, 14, 3, ?2)", rusqlite::params![idx, payload])
        .unwrap_or_else(|e| panic!("{e}"));
}

/// A user step of `images` images and no text, as agy writes an image-only prompt (19 → 9 per image, no 2).
pub fn images_only(db: &rusqlite::Connection, idx: i64, images: usize) {
    let image = crate::field(9, &crate::field(1, b"image/png"));
    let payload = crate::field(19, &image.repeat(images));
    db.execute("INSERT INTO steps (idx, step_type, status, step_payload) VALUES (?1, 14, 3, ?2)", rusqlite::params![idx, payload])
        .unwrap_or_else(|e| panic!("{e}"));
}

/// A finished planner row holding `blocks`, its payload as agy writes it: 20 holds 3 the thinking, 1 the text and 7[]
/// the calls, each by its id (1).
pub fn planner(db: &rusqlite::Connection, idx: i64, blocks: &[StepBlock]) {
    use claude_code_manager_core::store::agy::proto::{Field, Value, encode};
    let bytes = |number, b: &[u8]| encode(&[Field { number, value: Value::Bytes(b) }]);
    let mut body = Vec::new();
    for b in blocks {
        body.extend(match b {
            StepBlock::Thinking => bytes(3, b"weighing it"),
            StepBlock::Text => bytes(1, b"said so"),
            StepBlock::Call(id) => bytes(7, &bytes(1, id.as_bytes())),
        });
    }
    let payload = bytes(20, &body);
    db.execute("INSERT INTO steps (idx, step_type, status, step_payload) VALUES (?1, 15, 3, ?2)", rusqlite::params![idx, payload])
        .unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_settled_turn_names_its_steps_and_reports_the_error_agy_hid() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = steps_db(&h, &s);
    step(&db, 0, 14, 3);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    assert!(host.spec.resume, "its database exists");
    host.say(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::StreamStart {
        message_id: "agy-1".into(),
        model: None,
        effort: None,
        prompts: vec![prompt.clone()],
        settles_each: false,
    });
    host.say(ChatEvent::BlockStart { message_id: "agy-1".into(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None });
    host.say(ChatEvent::Delta { message_id: "agy-1".into(), index: 0, text: "partial".into() });
    host.say(ChatEvent::BlockStop { message_id: "agy-1".into(), index: 0 });
    for (idx, step_type, status) in [(1, 14, 3), (2, 15, 3), (3, 17, 3)] {
        step(&db, idx, step_type, status);
    }
    host.say(ended());
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let (user, answer) = (agy_step_uuid(cid, 1).to_string(), agy_step_uuid(cid, 2).to_string());
    let events = h.chats(&s);
    let at = |what: &str, f: &dyn Fn(&ChatEvent) -> bool| events.iter().position(f).unwrap_or_else(|| panic!("no {what}: {events:#?}"));
    let settled = at("settled block", &|e| matches!(e, ChatEvent::Settled { uuid, .. } if *uuid == answer));
    let named = at("prompt's step", &|e| *e == ChatEvent::PromptSettled { prompt: prompt.clone(), uuid: user.clone() });
    let end = at("end", &|e| matches!(e, ChatEvent::TurnEnded { .. }));
    let failed = at("failure", &|e| matches!(e, ChatEvent::Failure { failure } if failure.prompts == [prompt.clone()]));
    assert!(settled < failed && named < failed && failed < end, "settle the turn, then report its failure before TurnEnded");
    assert!(matches!(events[end], ChatEvent::TurnEnded { ok: false, .. }), "agy's end_turn ends a failed turn: {:?}", events[end]);

    let mut live = LiveTurn::new();
    live.sent(prompt.clone(), "go".into(), Vec::new(), false);
    events.iter().for_each(|e| live.apply(e));
    let turn = |uuid: &str, kind: TurnKind| Turn {
        uuid: uuid.into(),
        uuids: vec![uuid.into()],
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: None,
        kind,
    };
    let file = [
        turn(&user, TurnKind::User { text: "go".into(), images: Vec::new() }),
        turn(
            &answer,
            TurnKind::Assistant {
                model: None,
                effort: None,
                fast: None,
                context_tokens: None,
                block_times: Vec::new(),
                blocks: Vec::new(),
            },
        ),
    ];
    assert_eq!(live.view(&[]).len(), 2, "until the file shows it, the prompt and its reply draw live");
    assert!(live.view(&file).iter().all(|item| matches!(item, ViewItem::Turn(_))), "once it does, nothing draws twice");
}

#[test]
fn a_steer_is_named_by_its_own_user_step_and_a_crash_still_names_what_ran() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = steps_db(&h, &s);
    step(&db, 0, 14, 3);
    let first = h.send(&s, MAIN, "first");
    let host = next(&started);
    host.say(info("1.5.22", None));
    host.say(ChatEvent::Prompt { prompt: first.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    let steer = h.steer(&s, MAIN, "steer");
    host.say(ChatEvent::Prompt { prompt: steer.clone(), stage: PromptStage::Steering });
    user(&db, 1, "first");
    step(&db, 2, 15, 3);
    user(&db, 3, "steer");
    step(&db, 4, 15, 3);
    host.say(ended());
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let named = |prompt: &ccm_domain::backend::chat::PromptId, idx| ChatEvent::PromptSettled {
        prompt: prompt.clone(),
        uuid: agy_step_uuid(cid, idx).to_string(),
    };
    let events = h.chats(&s);
    assert!(events.contains(&named(&first, 1)) && events.contains(&named(&steer, 3)), "{events:#?}");
    let steered = events.iter().position(|e| *e == ChatEvent::Prompt { prompt: steer.clone(), stage: PromptStage::Steered });
    assert!(steered.is_some() && steered < events.iter().position(|e| *e == named(&steer, 3)), "taken in, then named: {events:#?}");

    let next_prompt = h.send(&s, MAIN, "cut short");
    host.say(ChatEvent::Prompt { prompt: next_prompt.clone(), stage: PromptStage::Started });
    step(&db, 5, 14, 3);
    host.crash();
    let events = h.chats(&s);
    let (named_at, exit) = (events.iter().position(|e| *e == named(&next_prompt, 5)), events.iter().position(is_exit));
    assert!(named_at.is_some() && named_at < exit, "named before the exit reaches a window: {events:#?}");
}

fn is_exit(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::Exit { .. })
}

#[test]
fn a_rekeyed_host_stays_its_windows_and_its_session_starts_again_under_the_new_id() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let minted = h.minted(Provider::Agy);
    h.send(&minted, MAIN, "hi");
    let host = next(&started);
    let agys = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap_or_else(|e| panic!("{e}"));
    host.say(info("1.5.22", Some(&agys)));
    host.say(ChatEvent::Run { run: RunState::Running });
    assert!(matches!(h.hosts.guard(Some(MAIN)), ccm_domain::CloseDecision::Block(_)), "MAIN, the only window, guards the running host");
    host.crash();
    h.send(&agys, MAIN, "again");
    let again = next(&started);
    assert_eq!((again.spec.session.clone(), again.spec.cwd.clone()), (agys.clone(), h.work()), "the catalog moved too");
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    assert!(!again.closed());
    h.chat(&agys, MAIN, ChatCommand::Close { force: true });
    h.chat_until(&agys, "the host closing", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    assert!(again.closed(), "an explicit close ended the rekeyed session's host");
}

/// A transcript of a hosted session leaves agy's still-generating reply to the live fold only while a turn streams: once
/// it ends or stops, and once the host is gone, the reply draws from the database however far agy wrote it.
#[test]
fn a_host_streams_from_its_turns_start_to_its_end_and_never_once_gone() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    let (s, host) = running(&mut h, &started, "1.5.25");
    assert!(h.hosts.streams(&s), "the turn runs");
    host.say(ended());
    host.say(ChatEvent::Run { run: RunState::Idle });
    assert!(!h.hosts.streams(&s), "the turn ended");
    let next_turn = h.send(&s, MAIN, "again");
    host.say(ChatEvent::Prompt { prompt: next_turn, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    assert!(h.hosts.streams(&s), "the next turn runs");
    host.crash();
    h.until("the host's end", |e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Exit { .. })));
    assert!(!h.hosts.streams(&s), "a host gone streams nothing");
}
