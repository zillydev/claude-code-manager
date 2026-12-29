//! What every live test walks, whichever the provider: a new session's first turn and its round trip through the
//! file, a Stop mid-reply, a resume in a new host generation, and a quit mid-turn. Each ends with `Rig::finish`, which
//! checks no process of the test outlived its quit.

use std::collections::HashSet;

use ccm_core::process::{process_alive, wait_group_gone};
use ccm_core::timing;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostExit, HostPhase, PromptId, PromptStage, RunState};
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};
use ccm_domain::machines::host::ViewItem;
use ccm_domain::{Event, Provider};
use claude_code_manager_core::store::opencode::testkit::model::Say;
use serde_json::json;

use crate::rig::{Ended, Rig};

pub const OK: &str = "Reply with exactly: ok";
pub const AFTER: &str = "Reply with exactly: after";
pub const AGAIN: &str = "Reply with exactly: again";
pub const SLOW: &str = "Count slowly from 1 to 200, one number per line.";

/// What a model that does as the prompts of these walks tell it answers, request by request.
pub fn answers(prompt: &str) -> Vec<Vec<Say>> {
    if prompt == SLOW {
        return vec![vec![Say::Slow { parts: 200, gap_ms: 50 }]];
    }
    let (first, word) =
        prompt.split_once("reply with exactly: ").or_else(|| prompt.split_once("Reply with exactly: ")).unwrap_or((prompt, "done"));
    let command = first.split_once("this command: ").and_then(|(_, rest)| rest.split_once(". "));
    let call = command.map(|(command, _)| vec![Say::call("shell", json!({ "command": command, "description": "As told" }))]);
    call.into_iter().chain([vec![Say::text(word)]]).collect()
}

/// Whether `transcript` holds `prompt` as a user turn and, after it, a reply whose text holds `reply`.
pub fn answered(transcript: &Transcript, prompt: &str, reply: &str) -> bool {
    let Some(asked) = transcript.turns.iter().position(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(prompt))) else {
        return false;
    };
    transcript.turns[asked..].iter().any(|t| matches!(&t.kind, TurnKind::Assistant { blocks, .. } if blocks.iter().any(|b| says(b, reply))))
}

fn says(block: &Block, reply: &str) -> bool {
    matches!(block, Block::Text { text } if text.to_lowercase().contains(reply))
}

/// How many user turns hold `prompt`.
pub fn asked(transcript: &Transcript, prompt: &str) -> usize {
    transcript.turns.iter().filter(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(prompt))).count()
}

fn is_delta(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::Delta { .. })
}

/// NewSession, one prompt, the host live and the turn ended well; the file exists, the transcript holds the prompt (for
/// Claude under the uuid sent) and the reply, and a window's live fold over it draws nothing twice and nothing below.
/// Along the way: the CLI's commands and models arrive and are cached, the prompt leaves `pending.json` once taken,
/// Claude holds the prompt until `initialize` is answered, and Agy's `end_turn` settles the prompt with no failure.
pub fn create(provider: Provider) {
    let mut rig = Rig::new("create", provider);
    let from = rig.mark();
    let prompt = rig.prompt(OK);
    let (live, _) = rig.chat_wait_at(from, "the host going live", |e| *e == ChatEvent::Phase { phase: HostPhase::Live });
    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(from));
    let streamed = rig.streamed(from, end.at);
    assert!(streamed.to_lowercase().contains("ok"), "streamed {streamed:?} before the turn ended");
    rig.note_group();
    assert_eq!(rig.session_files().len(), 1, "one session file for {}", rig.session());
    match provider {
        Provider::Claude => handshake_held(&rig, &prompt, from, live),
        Provider::Agy | Provider::OpenCode => completed(&mut rig, &prompt, &end),
        Provider::Codex => unreachable!("Codex's live tests are in codex.rs"),
    }
    let info = rig.chat_wait(
        from,
        "the CLI's commands and models",
        |e| matches!(e, ChatEvent::Info { info } if !info.commands.is_empty() && !info.models.is_empty()),
    );
    let ChatEvent::Info { info } = info.event else { panic!("not an Info") };
    match provider {
        Provider::Claude => {
            assert!(info.version.is_some(), "Claude's initialize names its version: {info:#?}");
            assert!(info.commands.iter().any(|c| c.builtin), "Claude marks its own commands builtin: {:#?}", info.commands);
            assert!(info.models.iter().any(|m| m.description.is_some()), "Claude describes its models: {:#?}", info.models);
        }
        Provider::Agy => {
            let bad: Vec<_> = info.commands.iter().filter(|c| !c.builtin || c.name.starts_with('/')).collect();
            assert!(bad.is_empty(), "Agy's commands are builtin and named without the slash: {bad:#?}");
        }
        Provider::OpenCode => {
            assert!(info.version.is_some(), "the service names its version: {info:#?}");
            assert!(info.models.iter().all(|m| m.vendor.is_some()), "each model names its vendor: {:#?}", info.models);
        }
        Provider::Codex => unreachable!("Codex's live tests are in codex.rs"),
    }
    let pending = rig.pending_ids();
    assert!(pending.is_empty(), "pending.json still holds the taken prompt for {pending:?}");
    let cached = rig.cached_infos();
    assert!(
        cached.get(&provider).is_some_and(|c| !c.commands.is_empty()),
        "chat-info.json caches {}'s commands: {cached:#?}",
        provider.as_str()
    );

    if provider == Provider::Claude {
        // `claude -p` titles nothing itself: this is the title ccm asked for once Claude started the first prompt (one Haiku call).
        let written = timing::poll_until(timing::REAL_CLI_EVENT, || rig.ai_title().is_some_and(|t| !t.trim().is_empty()));
        let title = rig.ai_title().filter(|_| written).unwrap_or_else(|| panic!("no ai-title line in {:?}", rig.session_files()));
        let listed = rig.transcript(2, "the session by Claude's title", |t| t.title == title);
        eprintln!("live: claude titled the session {:?}", listed.title);
    }
    let transcript = rig.transcript(1, "the reply in the file", |t| answered(t, OK, "ok"));
    assert_eq!(asked(&transcript, OK), 1, "the prompt once: {:#?}", transcript.turns);
    if provider == Provider::Claude {
        let ours = |t: &&ccm_domain::backend::transcript::Turn| t.uuid == prompt.0 || t.uuids.contains(&prompt.0);
        assert!(transcript.turns.iter().any(|t| ours(&t)), "the prompt's line is the uuid sent: {:#?}", transcript.turns);
    }
    let mut uuids = HashSet::new();
    for turn in &transcript.turns {
        assert!(uuids.insert(turn.uuid.as_str()), "turn {} twice: {:#?}", turn.uuid, transcript.turns);
    }
    let live = rig.live();
    let drawn = live.view(&[]).len();
    assert!(drawn >= 2, "the live fold holds the prompt and the reply, so the join below is no empty check: {drawn} items");
    let view = live.view(&transcript.turns);
    let rest: Vec<&ViewItem<'_>> = view.iter().skip(transcript.turns.len()).collect();
    assert!(rest.is_empty(), "the live fold draws below the settled transcript: {rest:#?}");
    rig.finish();
}

/// Claude's first prompt waits for `initialize`'s answer: the host goes live, then the CLI takes the prompt (once), then
/// the reply streams, and nothing refuses `initialize`.
fn handshake_held(rig: &Rig, prompt: &PromptId, from: usize, live: usize) {
    let indices = |keep: &dyn Fn(&ChatEvent) -> bool| -> Vec<usize> {
        (from..rig.seen.len())
            .filter(|&at| matches!(&rig.seen[at], Event::Chat(env) if rig.named(&env.session) && keep(&env.event)))
            .collect()
    };
    let started = |e: &ChatEvent| matches!(e, ChatEvent::Prompt { prompt: p, stage: PromptStage::Started } if p == prompt);
    let starts = indices(&started);
    let [start] = starts[..] else { panic!("one Started for the prompt, at {starts:?}: {:#?}", rig.chats(from)) };
    let Some(&delta) = indices(&is_delta).first() else { panic!("no delta: {:#?}", rig.chats(from)) };
    assert!(
        live < start && start < delta,
        "live ({live}) < the prompt taken ({start}) < the first delta ({delta}): {:#?}",
        rig.chats(from)
    );
    let refused = indices(&|e: &ChatEvent| matches!(e, ChatEvent::Refused { what, .. } if what == "initialize"));
    assert!(refused.is_empty(), "Claude refused initialize: {:#?}", rig.chats(from));
    eprintln!("live: claude live in {} ms, first delta in {} ms", rig.ms_after(prompt, live), rig.ms_after(prompt, delta));
}

/// Agy's `end_turn` and the end of OpenCode's execution: the prompt settles as completed and the run goes idle after the turn,
/// with no failure.
fn completed(rig: &mut Rig, prompt: &PromptId, end: &Ended) {
    let completed = ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Completed };
    let (settled, _) = rig.chat_wait_at(end.at, "the prompt settled as completed", |e| *e == completed);
    rig.chat_wait_at(settled, "the run idle after the turn", |e| *e == ChatEvent::Run { run: RunState::Idle });
    let failures: Vec<_> = rig.chats(0).into_iter().filter(|env| matches!(env.event, ChatEvent::Failure { .. })).collect();
    assert!(failures.is_empty(), "the end reported a failure: {failures:#?}");
}

/// A Stop once the reply streams ends the turn as interrupted (Agy: on the prompt RPC's `cancelled` reply), the host
/// stays up, and the next prompt is answered in the same host by its own turn, with nothing of the stopped one in it.
pub fn interrupt(provider: Provider) {
    let mut rig = Rig::new("interrupt", provider);
    let from = rig.mark();
    let slow = rig.prompt(SLOW);
    let first = rig.chat_wait(from, "the first delta", is_delta);
    rig.note_group();
    rig.chat(ChatCommand::Stop);
    let end = rig.turn_end(from);
    assert!(end.interrupted, "the Stop did not end the turn as interrupted: {:#?}", rig.chats(from));
    assert_eq!(end.host, first.host, "the same host ended the turn");
    if matches!(provider, Provider::Agy | Provider::OpenCode) {
        // agy's started prompt settles as Cancelled only on its prompt RPC's `cancelled` reply: the turn waited for it. OpenCode
        // stored its prompt, which so is done whatever became of the turn.
        assert!(end.ok, "a stopped turn ends ok: {:#?}", rig.chats(from));
        let stage = if provider == Provider::Agy { PromptStage::Cancelled } else { PromptStage::Completed };
        let over = ChatEvent::Prompt { prompt: slow, stage };
        rig.chat_wait(from, "the stopped prompt settled", |e| *e == over);
        let failures: Vec<_> = rig.chats(from).into_iter().filter(|env| matches!(env.event, ChatEvent::Failure { .. })).collect();
        assert!(failures.is_empty(), "the stop reported a failure: {failures:#?}");
    }
    let pgid = rig.note_group();

    let next = rig.mark();
    rig.prompt(AFTER);
    let after = rig.turn_end(next);
    assert!(after.ok && !after.interrupted, "the turn after the Stop failed: {:#?}", rig.chats(next));
    assert_eq!(after.host, first.host, "the turn after the Stop ran in the same host");
    let streamed = rig.streamed(next, after.at);
    assert!(streamed.to_lowercase().contains("after"), "streamed {streamed:?} before the turn ended");
    // A late chunk of the stopped count, or its reply ending this turn, would show here (the failure wait-for-prompt stops).
    assert!(!streamed.chars().any(|c| c.is_ascii_digit()), "the stopped count leaked into the next turn: {streamed:?}");
    let ends = rig.chats_in(from, after.at + 1).iter().filter(|env| matches!(env.event, ChatEvent::TurnEnded { .. })).count();
    assert_eq!(ends, 2, "one TurnEnded per prompt: {:#?}", rig.chats(from));
    let exits = rig.chats(from).iter().filter(|env| matches!(env.event, ChatEvent::Exit { .. })).count();
    assert_eq!(exits, 0, "the host exited across the Stop: {:#?}", rig.chats(from));
    assert_eq!(rig.note_group(), pgid, "the same CLI answered");
    rig.finish();
}

/// A closed host leaves no process; the next prompt starts a new host generation that resumes the same file, and the
/// transcript holds both exchanges.
pub fn resume(provider: Provider) {
    let mut rig = Rig::new("resume", provider);
    let from = rig.mark();
    rig.prompt(OK);
    let first = rig.turn_end(from);
    assert!(first.ok, "the first turn failed: {:#?}", rig.chats(from));
    let pgid = rig.note_group();
    let (session, files) = (rig.session(), rig.session_files());

    let closing = rig.mark();
    rig.chat(ChatCommand::Close { force: false });
    let exit = rig.chat_wait(closing, "the host's exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(&exit.event, ChatEvent::Exit { exit } if exit.closed), "the host did not end as closed: {exit:#?}");
    let serves_all = provider == Provider::OpenCode;
    if serves_all {
        assert!(process_alive(pgid), "the Close ended the user's own service {pgid}");
    } else {
        assert!(wait_group_gone(pgid, timing::HOST_END), "process group {pgid} outlived the Close");
    }
    let snapshot = rig.snapshot(&session);
    let closed = matches!(snapshot.exit, Some(HostExit { closed: true, at_start: false, during_turn: false, .. }));
    assert!(closed && snapshot.returned == 0, "the snapshot keeps the Close as a clean exit: {:#?}", (snapshot.exit, snapshot.returned));

    let again = rig.mark();
    rig.prompt(AGAIN);
    let second = rig.turn_end(again);
    assert!(second.ok, "the resumed turn failed: {:#?}", rig.chats(again));
    assert!(second.host > first.host, "a new host generation: {} after {}", second.host, first.host);
    let rekeyed = rig.seen[again..].iter().any(|e| matches!(e, Event::SessionRekeyed { .. }));
    assert!(!rekeyed && rig.session() == session, "the resume kept the session id {session}");
    assert_eq!(rig.note_group() == pgid, serves_all, "a new CLI answered, or the same service");
    assert_eq!(rig.session_files(), files, "the resume wrote the same file");

    let transcript = rig.transcript(1, "both exchanges in the file", |t| answered(t, OK, "ok") && answered(t, AGAIN, "again"));
    assert_eq!((asked(&transcript, OK), asked(&transcript, AGAIN)), (1, 1), "each prompt once: {:#?}", transcript.turns);
    rig.finish();
}

/// The quit while a reply streams: `finish` checks the group is empty and nothing names the session.
pub fn quit_mid_turn(provider: Provider) {
    let mut rig = Rig::new("quit mid-turn", provider);
    let from = rig.mark();
    rig.prompt(SLOW);
    rig.chat_wait(from, "the first delta", is_delta);
    rig.note_group();
    let ended = rig.chats(from).iter().any(|env| matches!(env.event, ChatEvent::TurnEnded { .. }));
    assert!(!ended, "the turn ended before the quit, so the quit stopped nothing: {:#?}", rig.chats(from));
    rig.finish();
}
