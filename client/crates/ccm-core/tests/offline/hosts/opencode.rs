//! OpenCode's hosts over the real `Clis`, on a service that plays what ccm's own driver once asked the real one: whose
//! turns are whose, what the client holds back, and what outlives a daemon, a connection and the service itself.

use std::sync::Arc;

use ccm_core::hosts::{Clis, wall_clock};
use ccm_core::store::Generating::{Draw, Leave};
use ccm_core::timing::{SERVICE_LOOK, poll_until};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase, PromptId, PromptStage, RunState};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard};
use ccm_domain::machines::host::LiveTurn;
use ccm_domain::session::{SessionId, SessionState};
use ccm_domain::{Event, Provider};

use super::Harness;
use super::shim::setup;
use crate::opencode::stage::{Stage, known, said, unsettled};
use crate::{MAIN, NEVER, ended};

fn hosts(stage: &Stage) -> Harness {
    hosts_that(stage, true)
}

fn hosts_that(stage: &Stage, auto_approve: bool) -> Harness {
    let mut h = Harness::with(Arc::new(Clis { clock: wall_clock() }), stage.launch(auto_approve));
    known(&h.dir.path().join("chat-info.json"));
    h.hosts.load_infos();
    h.window(MAIN);
    h
}

/// Sends the first prompt of a new session; the id OpenCode knows it by.
fn first_send(h: &mut Harness, text: &str) -> (SessionId, PromptId) {
    let launched = h.minted(Provider::OpenCode);
    let prompt = h.send(&launched, MAIN, text);
    let Event::SessionRekeyed { from, to } = h.until("its own id", |e| matches!(e, Event::SessionRekeyed { .. })) else { panic!() };
    assert!(from == launched && to.as_str().starts_with("ses_"));
    (to, prompt)
}

fn hears(h: &mut Harness, s: &SessionId, said: &str) {
    h.chat_until(s, said, |e| matches!(e, ChatEvent::Delta { text, .. } if text.contains(said)));
}

/// The end of the turn that ends next: whether it was stopped, and its last words.
fn turn(h: &mut Harness, s: &SessionId) -> (bool, String) {
    let ChatEvent::TurnEnded { ok, interrupted, text, .. } = h.chat_until(s, "the turn's end", ended).event else { panic!() };
    assert!(ok, "{:?}", h.chats(s));
    (interrupted, text.unwrap_or_default().trim_end().to_owned())
}

fn stages(h: &mut Harness, s: &SessionId, prompt: &PromptId) -> Vec<PromptStage> {
    let of = |e| if let ChatEvent::Prompt { prompt: p, stage } = e { (p == *prompt).then_some(stage) } else { None };
    h.chats(s).into_iter().filter_map(of).collect()
}

fn state(h: &Harness, s: &SessionId) -> Option<SessionState> {
    h.hosts.activity().iter().find(|a| a.session == *s).map(|a| a.state)
}

fn retries(h: &mut Harness, s: &SessionId, cause: &str) {
    h.chat_until(s, cause, |e| matches!(e, ChatEvent::Activity { activity } if activity.retry_cause.as_deref() == Some(cause)));
}

/// Closes the chat, of which all that was live is stored; what a window then shows.
fn close(mut h: Harness, s: &SessionId, stage: Stage) -> Vec<String> {
    h.chat(s, MAIN, ChatCommand::Close { force: false });
    let exit = h.chat_until(s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(&exit.event, ChatEvent::Exit { exit } if exit.closed && !exit.during_turn), "{exit:?}");
    settled(&h.chats(s), stage)
}

/// All that was live in what a window `heard` is stored, once.
fn settled(heard: &[ChatEvent], stage: Stage) -> Vec<String> {
    let mut live = LiveTurn::new();
    for event in heard {
        if let ChatEvent::Prompt { prompt, .. } | ChatEvent::PromptSettled { prompt, .. } = event {
            live.sent(prompt.clone(), String::new(), Vec::new(), false);
        }
        live.apply(event);
    }
    let stored = stage.transcript(Draw);
    assert!(!live.blocks().is_empty() && !live.prompts().is_empty(), "{heard:#?}");
    assert_eq!(unsettled(&live, &stored), Vec::<String>::new());
    stage.done();
    said(&stored)
}

#[test]
fn a_first_send_starts_the_service_a_steer_joins_its_turn_and_queued_prompts_wait_here() {
    let stage = Stage::down("queue");
    let mut h = hosts(&stage);
    let end = stage.hold("Seventy-eight.");
    let (s, first) = first_send(&mut h, "Count to twelve");
    hears(&mut h, &s, "part2");
    let steer = h.steer(&s, MAIN, "And add them up");
    let queued = h.send(&s, MAIN, "Then say done");
    h.chat_until(&s, "it waits", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    drop(end);
    assert_eq!(turn(&mut h, &s), (false, "Seventy-eight.".into()));
    assert_eq!(turn(&mut h, &s), (false, "Done.".into()));
    h.chat_until(&s, "idle", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    use PromptStage::{Completed, Queued, Started, Steered, Steering};
    assert_eq!(stages(&mut h, &s, &first), [Started, Completed]);
    assert_eq!(stages(&mut h, &s, &steer), [Steering, Steered, Completed]);
    assert_eq!(stages(&mut h, &s, &queued), [Queued, Started, Completed]);

    h.send(&s, MAIN, "Count to a thousand");
    hears(&mut h, &s, "part3");
    let steer = h.steer(&s, MAIN, "Stop at ten");
    h.chat_until(&s, "the steer", |e| matches!(e, ChatEvent::Prompt { prompt, stage: Steering } if *prompt == steer));
    let queued = h.send(&s, MAIN, "Say where you were");
    h.chat(&s, MAIN, ChatCommand::Stop);
    assert!(turn(&mut h, &s).0);
    assert_eq!(turn(&mut h, &s), (false, "At four.".into()));
    assert_eq!(h.returned_texts(&s), ["Stop at ten"]);
    assert_eq!(stages(&mut h, &s, &queued), [Queued, Started, Completed]);
    h.chat_until(&s, "idle", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    assert_eq!((state(&h, &s), stage.starts()), (Some(SessionState::Idle), 1));
    assert_eq!(h.refusals(&s), []);
    let said = close(h, &s, stage);
    let prompts: Vec<&str> = said.iter().filter_map(|s| s.strip_prefix("> ")).collect();
    assert_eq!(prompts, ["Count to twelve", "And add them up", "Then say done", "Count to a thousand", "Say where you were"]);
}

#[test]
fn a_turn_goes_on_over_a_dropped_connection_and_over_a_crash_after_which_ccm_starts_the_service() {
    let stage = Stage::new("dropped");
    let mut h = hosts(&stage);
    let (s, _) = first_send(&mut h, "Count to ten");
    turn(&mut h, &s);
    assert!(said(&stage.transcript(Leave))[1].ends_with("part8 part9"), "it ended unheard, and what is told of it is stored");
    h.send(&s, MAIN, "Count to forty");
    turn(&mut h, &s);
    assert_eq!(stage.starts(), 0, "a drop is no crash");
    let crash = stage.end();
    let prompt = h.send(&s, MAIN, "Count on");
    hears(&mut h, &s, "part3");
    let running = h.chats(&s).len();
    drop(crash);
    retries(&mut h, &s, "service_restarting");
    assert_eq!(state(&h, &s), Some(SessionState::Running));
    assert_eq!(turn(&mut h, &s), (false, "Where was I?".into()));
    assert!(!h.chats(&s)[running..].contains(&ChatEvent::Run { run: RunState::Running }), "it is the same turn");
    h.chat_until(&s, "its prompt", |e| *e == ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Completed });
    assert_eq!(stage.starts(), 1);
    let said = close(h, &s, stage);
    assert!(said[3].ends_with("part38 part39") && said.last().is_some_and(|s| s == "Where was I?"), "{said:?}");
}

/// The next message starts it though that waits here for the turn's end, and also one sent before it was clear that the
/// service had not crashed.
#[test]
fn a_service_somebody_stopped_stays_so_until_the_next_send_and_then_its_turn_goes_on() {
    for early in [false, true] {
        let stage = Stage::new("stopped");
        let mut h = hosts(&stage);
        let stop = stage.end();
        let (s, first) = first_send(&mut h, "Count to two in the shell");
        h.chat_until(&s, "the first line", |e| matches!(e, ChatEvent::ToolOutputDelta { text, .. } if text.contains("one")));
        drop(stop);
        retries(&mut h, &s, "service_restarting");
        if !early {
            retries(&mut h, &s, "service_stopped");
            assert!(!poll_until(SERVICE_LOOK * 4, || stage.starts() > 0), "ccm leaves it stopped");
        }
        assert_eq!(state(&h, &s), Some(SessionState::Running), "the turn is not over");
        let queued = h.send(&s, MAIN, "Then say done");
        assert_eq!(turn(&mut h, &s), (false, "Went on.".into()));
        assert_eq!(turn(&mut h, &s), (false, "Done.".into()));
        h.chat_until(&s, "idle", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
        use PromptStage::{Completed, Queued, Started};
        assert_eq!(stages(&mut h, &s, &first), [Started, Completed]);
        assert_eq!(stages(&mut h, &s, &queued), [Queued, Started, Completed]);
        assert_eq!(stage.starts(), 1);
        let said = close(h, &s, stage);
        assert_eq!((said.len(), said[3..].join(" ")), (6, "Went on. > Then say done Done.".into()), "{said:?}");
    }
}

#[test]
fn a_send_into_another_programs_turn_goes_back_to_the_box_with_the_reason() {
    let stage = Stage::new("beside");
    let mut h = hosts(&stage);
    let s = stage.stored();
    h.hosts.learn(&[stage.row()]);
    let program = stage.place.program("run", true);
    h.send(&s, MAIN, "Say two");
    let why = h.chat_until(&s, "the refusal", |e| matches!(e, ChatEvent::Refused { .. }));
    let named = format!("in another program (opencode run, pid {}). Send again when it has finished.", program.pid());
    assert!(matches!(&why.event, ChatEvent::Refused { what, reason } if what == "send" && reason.ends_with(&named)), "{why:?}");
    assert!(poll_until(NEVER, || state(&h, &s) == Some(SessionState::Idle)));
    assert_eq!(h.returned_texts(&s), ["Say two"]);
    drop(program);
    h.send(&s, MAIN, "Say three");
    assert_eq!(turn(&mut h, &s), (false, "Three.".into()));
    let said = close(h, &s, stage);
    assert!(said[..3] == ["> Say one", "One.", "> Say theirs"] && said[4..] == ["> Say three", "Three."], "{said:?}");
}

/// The shim holds the card, the queue and the turn: three daemons, and what the user sees is one conversation.
#[test]
fn a_card_a_turn_and_a_queued_prompt_outlive_the_daemon() {
    let stage = Stage::new("reload");
    let dir = tempfile::tempdir().unwrap();
    let (config, locks) = setup(dir.path());
    let daemon = || {
        let (config, locks, launch) = (config.clone(), locks.clone(), stage.launch(false));
        let mut h = Harness::with(Arc::new(Clis { clock: wall_clock() }), move |l, d| {
            launch(l, d);
            (l.shims, l.locks) = (Some(config), Some(locks));
        });
        known(&h.dir.path().join("chat-info.json"));
        h.hosts.load_infos();
        h.window(MAIN);
        h
    };
    let [done, bye] = ["session.tool.success", "Bye."].map(|said| stage.hold(said));
    let mut first = daemon();
    let (s, _) = first_send(&mut first, "Count to two in the shell");
    let asked = first.chat_until(&s, "the card", |e| matches!(e, ChatEvent::Request { .. })).event;
    let holder = locks.holder(s.as_str()).unwrap();
    assert_eq!(first.hosts.pgid(&s), None, "the service is no process of the host's");
    first.hosts.detach_for_reload();

    let mut second = daemon();
    let hello = second.hosts.attach_shims().unwrap().pop().unwrap();
    assert_eq!((hello.canonical_id.clone(), hello.pgid, hello.phase), (s.clone(), None, HostPhase::Live));
    assert_eq!(state(&second, &s), Some(SessionState::AwaitingInput));
    let ChatEvent::Request { card } = asked else { panic!() };
    assert_eq!(hello.snapshot.requests, std::slice::from_ref(&card));
    assert!(matches!(&card.body, RequestBody::Permission(p) if p.tool == "shell"), "{card:?}");
    let answer = RequestAnswer::Permit { option: "once".into(), reason: None };
    second.chat(&s, MAIN, ChatCommand::Answer { request: card.id, answer });
    second.chat_until(&s, "the answer", |e| matches!(e, ChatEvent::RequestSettled { ok: true, .. }));
    second.chat_until(&s, "both lines", |e| matches!(e, ChatEvent::ToolOutputDelta { text, .. } if text.contains("two")));
    let queued = second.send(&s, MAIN, "Then say bye");
    second.chat_until(&s, "it waits", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    second.hosts.detach_for_reload();
    drop(done);
    bye.reached();

    let mut third = daemon();
    let hello = third.hosts.attach_shims().unwrap().pop().unwrap();
    assert_eq!(hello.buffered.iter().filter(|e| ended(e)).count(), 1, "the turn that ended with no daemon there");
    assert_eq!(state(&third, &s), Some(SessionState::Running), "the queued prompt's, which began with none");
    assert_eq!(locks.holder(s.as_str()), Some(holder), "one shim all along");
    drop(bye);
    assert_eq!(turn(&mut third, &s), (false, "Two lines.".into()));
    assert_eq!(turn(&mut third, &s), (false, "Bye.".into()));
    use PromptStage::{Completed, Started};
    third.chat_until(&s, "idle", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    assert_eq!(stages(&mut third, &s, &queued), [Started, Completed]);
    third.hosts.detach_for_reload();
    assert!(poll_until(NEVER, || locks.holder(s.as_str()).is_none()), "an idle one goes by itself");
    assert_eq!(stage.starts(), 0);
    let heard = [&mut first, &mut second, &mut third].map(|h| h.chats(&s)).concat();
    assert_eq!(heard.iter().filter(|e| matches!(e, ChatEvent::Request { .. })).count(), 1, "no daemon tells of the card again");
    let all = ["> Count to two in the shell", "Counting.", "shell: Some(\"one\\ntwo\\n\")", "Two lines.", "> Then say bye", "Bye."];
    assert_eq!(settled(&heard, stage), all);
}

fn card(h: &mut Harness, s: &SessionId) -> RequestCard {
    let ChatEvent::Request { card } = h.chat_until(s, "a card", |e| matches!(e, ChatEvent::Request { .. })).event else { panic!() };
    card
}

/// Each edit is asked for with what it would do to its file. A refusal's words and a typed answer reach the model.
#[test]
fn an_edit_is_allowed_or_refused_with_words_and_two_questions_are_answered_in_one_form() {
    let stage = Stage::new("cards");
    let mut h = hosts_that(&stage, false);
    let (s, _) = first_send(&mut h, "Write a greeting");
    let permit = |h: &mut Harness, card: RequestCard, option: &str, reason: Option<&str>| {
        let answer = RequestAnswer::Permit { option: option.into(), reason: reason.map(str::to_owned) };
        h.chat(&s, MAIN, ChatCommand::Answer { request: card.id, answer });
    };
    for (option, reason, summary, line) in
        [("once", None, "greeting.txt", "+Hello,"), ("reject", Some("Say it in French"), "greeting.txt", "+there.")]
    {
        let card = card(&mut h, &s);
        let RequestBody::Permission(asked) = &card.body else { panic!("{card:?}") };
        assert_eq!((asked.tool.as_str(), asked.summary.as_str()), ("edit", summary));
        let patch = serde_json::from_str::<serde_json::Value>(&asked.input_json).unwrap()["files"][0]["patch"].clone();
        assert!(patch.as_str().unwrap().lines().any(|l| l == line), "{patch}");
        permit(&mut h, card, option, reason);
    }
    assert_eq!(turn(&mut h, &s), (false, "Left as it was.".into()));

    h.send(&s, MAIN, "Ask me two things");
    let card = card(&mut h, &s);
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let [colour, sizes] = questions.as_slice() else { panic!("{questions:?}") };
    assert!(colour.other.is_some() && !colour.multi_select && sizes.multi_select, "{questions:?}");
    let typed = Answer { chosen: Vec::new(), typed: Some("Green".into()) };
    let both = Answer { chosen: vec!["S".into(), "L".into()], typed: None };
    let answers = vec![(colour.key.clone(), typed), (sizes.key.clone(), both)];
    h.chat(&s, MAIN, ChatCommand::Answer { request: card.id, answer: RequestAnswer::Answers { answers } });
    assert_eq!(turn(&mut h, &s), (false, "Green, in S and L.".into()));
    let said = close(h, &s, stage).join("\n");
    for says in ["edit: Some(\"Say it in French", r#"\"Which colour?\"=\"Green\", \"Which sizes?\"=\"S, L\""#] {
        assert!(said.contains(says), "{says} in {said}");
    }
}

/// The list a pick was made from may be a day old, and what it named may be gone since.
#[test]
fn a_start_on_a_model_that_is_gone_says_what_there_is_and_the_next_one_runs_on_that() {
    let stage = Stage::new("stale");
    let mut h = hosts(&stage);
    let s = h.minted(Provider::OpenCode);
    let model = |h: &mut Harness, id: &str| h.chat(&s, MAIN, ChatCommand::SetModel { model: Some(id.into()) });
    model(&mut h, "stub/gone");
    h.send(&s, MAIN, "Say done");
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.at_start));
    let heard = h.chats(&s);
    let why = heard.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.message.as_str()) } else { None });
    assert_eq!(why, Some("model stub/gone is not one this CLI lists: stub/m, stub/plain, stub/wide"));
    let listed = |e: &ChatEvent| matches!(e, ChatEvent::Info { info } if info.models.iter().any(|m| m.id == "stub/wide"));
    assert!(heard.iter().any(listed), "the panel has them to choose from: {heard:?}");
    assert_eq!(h.returned_texts(&s), ["Say done"]);

    model(&mut h, "stub/wide");
    h.send(&s, MAIN, "Say done");
    let Event::SessionRekeyed { to: s, .. } = h.until("its own id", |e| matches!(e, Event::SessionRekeyed { .. })) else { panic!() };
    let stream = h.chat_until(&s, "the reply", |e| matches!(e, ChatEvent::StreamStart { .. })).event;
    assert!(matches!(&stream, ChatEvent::StreamStart { model: Some(model), .. } if model == "stub/wide"), "{stream:?}");
    assert_eq!(turn(&mut h, &s), (false, "Done.".into()));
    assert_eq!(close(h, &s, stage), ["> Say done", "Done."]);
}
