//! Hosts over the real `ClaudeDriverFactory` against `ccm-replay` playing Claude Code 2.1.332's recordings (a temp
//! `CLAUDE_CONFIG_DIR`).

use std::path::Path;
use std::sync::Arc;

use ccm_core::claude::ClaudeDriverFactory;
use ccm_core::hosts::Cli;
use ccm_core::process::wait_group_gone;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptStage, SendMode};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody};
use ccm_domain::session::{Provider, SessionId};

use super::Harness;
use crate::cli::{asked, claude_trace, fifo, hold, logged, path, replay, script};
use crate::store::{line, user};
use crate::{MAIN, NEVER, ended};

/// Hosts whose every Claude replays `trace` with the flags `flags` gives for the temp folder.
fn harness(trace: &str, flags: impl FnOnce(&Path) -> Vec<String> + 'static) -> Harness {
    let trace = claude_trace(trace);
    Harness::with(Arc::new(ClaudeDriverFactory), move |launch, dir| {
        let args = std::iter::once(trace).chain(flags(dir)).collect();
        launch.claude = Cli { program: replay().into(), args, env: Vec::new(), env_remove: vec!["CLAUDE_CODE_ENTRYPOINT".into()] };
        launch.claude_config_dir = Some(dir.join("claude"));
    })
}

/// The text the deltas of `session` streamed so far.
fn streamed(h: &mut Harness, session: &SessionId) -> String {
    h.chats(session).into_iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text) } else { None }).collect()
}

/// Interrupt & send: the turn stops, then the prompt is written as a turn of its own, as `interrupt-queue-model`
/// recorded it.
#[test]
fn a_claude_session_interrupts_its_turn_for_a_prompt_runs_it_next_and_ends_with_its_group() {
    let mut h = harness("interrupt-queue-model", |_| Vec::new());
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let first = h.send(&s, MAIN, "sleep");
    h.chat_until(&s, "the running turn", |e| *e == ChatEvent::Prompt { prompt: first.clone(), stage: PromptStage::Started });
    let now = h.send_as(&s, MAIN, "still here", SendMode::Interrupt);
    h.chat_until(&s, "the stopped turn", |e| matches!(e, ChatEvent::TurnEnded { interrupted: true, .. }));
    h.chat_until(&s, "the interrupt's prompt's turn", |e| *e == ChatEvent::Prompt { prompt: now.clone(), stage: PromptStage::Completed });
    assert!(streamed(&mut h, &s).contains("still here"));

    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    h.hosts.shutdown();
    assert!(wait_group_gone(pgid, NEVER), "no member of the CLI's group outlives the quit");
    h.chat_until(&s, "the closed exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
}

#[test]
fn a_double_answer_reaches_claude_once() {
    let mut h = harness("question", |dir| vec!["--log".into(), path(&dir.join("stdin.jsonl"))]);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "ask");
    let asked_card = h.chat_until(&s, "the question", |e| matches!(e, ChatEvent::Request { .. }));
    let ChatEvent::Request { card } = asked_card.event else { panic!() };
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let pick = Answer { chosen: vec![questions[0].options[0].value.clone()], typed: None };
    let answer = RequestAnswer::Answers { answers: vec![(questions[0].key.clone(), pick)] };
    h.chat(&s, MAIN, ChatCommand::Answer { request: card.id.clone(), answer: answer.clone() });
    h.chat(&s, MAIN, ChatCommand::Answer { request: card.id.clone(), answer });
    h.chat_until(&s, "the answered turn's end", ended);
    let settles = h.chats(&s).into_iter().filter(|e| matches!(e, ChatEvent::RequestSettled { ok: true, .. })).count();
    assert_eq!(settles, 1);
    // Any second answer would be written before the title ask the turn's end sends.
    let log = h.dir.path().join("stdin.jsonl");
    let lines = crate::cli::logged_until(&log, "the title ask", |l| asked(l, "generate_session_title"));
    let answers = lines.iter().filter(|l| l["type"] == "control_response").count();
    assert_eq!(answers, 1, "a double answer reached Claude once: {:#?}", logged(&log));
    h.hosts.shutdown();
}

/// The first Claude plays `interrupt-queued`, writing its prompt's line as it echoes it; one started with `--resume`
/// plays `turn-reply` to its end. Every launch's argv goes to `argv`.
fn crash_then_resume(dir: &Path) -> Cli {
    let recorded = crate::claude::recording("interrupt-queued").session();
    let prompt = dir.join("prompt.jsonl");
    std::fs::write(&prompt, line(user("sleep"), recorded.as_str(), 1, None, 1)).unwrap_or_else(|e| panic!("{e}"));
    let (argv, first, resumed) = (path(&dir.join("argv")), claude_trace("interrupt-queued"), claude_trace("turn-reply"));
    let body = format!(
        "echo \"$@\" >> '{argv}'\ncase \" $* \" in *' --resume '*) exec '{replay}' '{resumed}' \"$@\";; esac\n\
         exec '{replay}' '{first}' --append '{}' --after '\"type\":\"user\"' \"$@\"",
        path(&prompt),
        replay = replay()
    );
    let program = script(&dir.join("claude.sh"), &body);
    Cli { program, args: Vec::new(), env: Vec::new(), env_remove: vec!["CLAUDE_CODE_ENTRYPOINT".into()] }
}

#[test]
fn a_claude_crash_returns_the_queued_prompt_and_the_next_send_resumes_the_file() {
    let mut h = Harness::with(Arc::new(ClaudeDriverFactory), |launch, dir| {
        launch.claude = crash_then_resume(dir);
        launch.claude_config_dir = Some(dir.join("claude"));
    });
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "sleep");
    h.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = h.send(&s, MAIN, "never read");
    h.chat_until(&s, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    // SAFETY: kill(2) on the CLI's own process group, which the test's host owns.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    let exit = h.chat_until(&s, "the crash", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(exit.event, ChatEvent::Exit { exit } if !exit.closed && exit.during_turn));
    assert_eq!(h.returned_texts(&s), ["never read"]);
    assert!(wait_group_gone(pgid, NEVER));

    let again = h.send(&s, MAIN, "again");
    h.chat_until(&s, "the resumed host's reply", |e| *e == ChatEvent::Prompt { prompt: again.clone(), stage: PromptStage::Completed });
    assert!(streamed(&mut h, &s).ends_with("`wc -l` reports 3 lines."));
    let argv = std::fs::read_to_string(h.dir.path().join("argv")).unwrap_or_else(|e| panic!("{e}"));
    let launches: Vec<&str> = argv.lines().collect();
    assert_eq!(launches.len(), 2, "{argv}");
    assert!(launches[0].contains(&format!("--session-id {s}")), "a new session first: {argv}");
    assert!(launches[1].contains(&format!("--resume {s}")), "the next send resumes the file the crash left: {argv}");
    h.hosts.shutdown();
}

#[test]
fn a_claude_crash_settles_the_lines_claude_wrote_before_its_exit() {
    // The question's line and its request are out; the replay holds before its block's stop, never released.
    let mut h = harness("question", |dir| hold("content_block_stop", &fifo(dir, "never")));
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "ask");
    h.chat_until(&s, "the question", |e| matches!(e, ChatEvent::Request { .. }));
    assert!(!h.chats(&s).iter().any(|e| matches!(e, ChatEvent::BlockStop { .. } | ChatEvent::Settled { .. })), "held before the stop");
    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    // SAFETY: kill(2) on the CLI's own process group, which the test's host owns.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    h.chat_until(&s, "the crash", |e| matches!(e, ChatEvent::Exit { .. }));
    let events = h.chats(&s);
    let settled = events.iter().position(|e| matches!(e, ChatEvent::Settled { .. }));
    let exit = events.iter().position(|e| matches!(e, ChatEvent::Exit { .. }));
    assert!(settled.is_some() && settled < exit, "the written line settles before the exit: {events:#?}");
    assert!(wait_group_gone(pgid, NEVER));
}
