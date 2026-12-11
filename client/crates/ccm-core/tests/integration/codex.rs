//! Codex on the installed `codex app-server`, in a sandbox `CODEX_HOME` signed in by a copy of the user's access token
//! alone (`live_sandbox`): a model and an effort picked before the first send are what the rollout's turn runs on
//! (`ultra` and `persistent` included), an approval asked with Auto-approve off is answered from its card, a prompt sent mid-turn queues
//! and drains as a turn of its own while ⌃Enter steers the running turn with the rows queued ahead of it, and a finished
//! reply forks into the thread Codex mints while Delete moves the parent to Codex's archive, and a new session is named
//! by a hostless Claude into Codex's own `session_index.jsonl` without the user. Without a Codex sign-in (no `codex`,
//! or none in `~/.codex`) `live_sandbox::tally` skips each test and says so.

use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId, PromptStage, RunState};
use ccm_domain::backend::request::{PermissionKind, RequestAnswer, RequestBody};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::Turn;
use ccm_domain::{Command, Event, Provider, SessionId};

use crate::rig::Rig;
use crate::scenarios::{OK, answered, asked};

/// A prompt that keeps its turn running for a few seconds on a shell call, so mid-turn sends land inside it.
const LONG: &str = "Run the shell command `sleep 8`, then reply with exactly: slept";
const OUTSIDE: &str = "outside-made.txt";

fn staged(rig: &mut Rig, from: usize, prompt: &PromptId, stage: PromptStage) {
    let what = format!("{stage:?} for {}", prompt.0);
    rig.chat_wait(from, &what, |e| matches!(e, ChatEvent::Prompt { prompt: p, stage: s } if p == prompt && *s == stage));
}

/// The CLI's own version, from its first `Info`.
fn version(rig: &mut Rig, from: usize) -> String {
    let said = rig.chat_wait(from, "Codex's info", |e| matches!(e, ChatEvent::Info { .. }));
    let ChatEvent::Info { info } = said.event else { panic!("not an Info") };
    info.version.clone().unwrap_or_else(|| panic!("Codex's initialize names its version: {info:#?}"))
}

pub fn model_and_effort(level: &str) {
    let mut rig = Rig::new("codex model and effort", Provider::Codex);
    let from = rig.mark();
    let session = rig.session();
    rig.snapshot(&session);
    let at = rig.wait(from, "Codex's models", |e| matches!(e, Event::ProviderInfo { info } if info.provider == Provider::Codex));
    let Event::ProviderInfo { info } = rig.seen[at].clone() else { panic!("not a ProviderInfo") };
    assert!(info.models.iter().all(|m| m.default_effort.is_some()), "model/list names each default level: {:#?}", info.models);
    let model = info.models.iter().find(|m| m.efforts.iter().any(|e| e == level));
    let model = model.unwrap_or_else(|| panic!("a model offering {level}: {:#?}", info.models)).id.clone();

    let turn = rig.mark();
    rig.chat(ChatCommand::SetModel { model: Some(model.clone()) });
    rig.chat(ChatCommand::SetEffort { effort: Some(level.into()) });
    rig.prompt(OK);
    let end = rig.turn_end(turn);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(turn));
    rig.note_group();
    let codex = version(&mut rig, turn);
    let started = rig.chat_wait(turn, "the reply's head", |e| matches!(e, ChatEvent::StreamStart { .. }));
    let ChatEvent::StreamStart { model: ran, effort, .. } = started.event else { panic!("not a StreamStart") };
    assert_eq!((ran.as_deref(), effort.as_deref()), (Some(model.as_str()), Some(level)), "the reply's head names the picks");
    let contexts = rig.rollout_lines("turn_context");
    let ran: Vec<(&str, &str)> =
        contexts.iter().map(|c| (c["payload"]["model"].as_str().unwrap_or(""), c["payload"]["effort"].as_str().unwrap_or(""))).collect();
    assert_eq!(ran, [(model.as_str(), level)], "the rollout's turn ran on the picks");
    eprintln!("live: codex {codex} ran {model} at {level}");
    rig.finish();
}

pub fn approval_answered() {
    let mut rig = Rig::new("codex approval", Provider::Codex);
    let mut settings = Config::default();
    settings.sessions.codex.auto_approve = false;
    settings.sessions.codex.sandbox = true;
    let saving = rig.mark();
    rig.send(Command::SaveSettings(settings));
    rig.wait(saving, "the settings saved", |e| matches!(e, Event::Settings(c) if !c.sessions.codex.auto_approve));

    let turn = rig.mark();
    rig.prompt(&format!(
        "Run the shell command `touch ../{OUTSIDE} && printf ccm-tool-output` (it writes outside this folder, so it needs approval), then reply with exactly: ok"
    ));
    let asked_at = rig.chat_wait(turn, "the permission card", |e| matches!(e, ChatEvent::Request { .. }));
    let ChatEvent::Request { card } = asked_at.event else { panic!("not a Request") };
    let RequestBody::Permission(permission) = &card.body else { panic!("not a permission card: {card:#?}") };
    let allow = permission.options.iter().find(|o| o.kind == PermissionKind::AllowOnce);
    let allow = allow.unwrap_or_else(|| panic!("an Allow option: {card:#?}")).id.clone();
    assert_eq!(allow, "accept", "Allow answers Codex's own decision");
    rig.chat_wait(turn, "waiting on the card", |e| *e == ChatEvent::Run { run: RunState::RequiresAction });
    rig.chat(ChatCommand::Answer { request: card.id.clone(), answer: RequestAnswer::Permit { option: allow, reason: None } });
    let settled =
        rig.chat_wait(turn, "the answer settled", |e| matches!(e, ChatEvent::RequestSettled { request, .. } if *request == card.id));
    assert!(matches!(settled.event, ChatEvent::RequestSettled { ok: true, .. }), "the answer reached Codex: {settled:?}");
    let end = rig.turn_end(turn);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(turn));
    rig.note_group();
    let made = rig.cwd.parent().unwrap_or(&rig.cwd).join(OUTSIDE);
    assert!(made.is_file(), "the approved command ran: {}", made.display());
    let calls = rig.chats(turn);
    let result = calls
        .iter()
        .find_map(|e| match &e.event {
            ChatEvent::ToolOutput { result } if result.text.trim() == "ccm-tool-output" => Some(result),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no live command output: {calls:#?}"));
    let saved = rig.rollout_lines("event_msg");
    assert!(
        saved.iter().any(|line| {
            let item = &line["payload"]["item"];
            item["id"] == result.tool_id && item["aggregated_output"] == result.text
        }),
        "the same output and call id must reach the transcript"
    );
    let context = rig.rollout_lines("turn_context");
    let policy = context.first().map(|c| c["payload"]["approval_policy"].clone()).unwrap_or_default();
    assert_eq!(policy, "on-request", "Auto-approve off asks: {context:#?}");
    eprintln!("live: codex asked to run `touch ../{OUTSIDE} && printf ccm-tool-output` and ran it once allowed");
    rig.finish();
}

pub fn queue_and_steer() {
    let mut rig = Rig::new("codex queue and steer", Provider::Codex);
    let from = rig.mark();
    let first = rig.prompt(LONG);
    staged(&mut rig, from, &first, PromptStage::Started);
    rig.chat_wait(from, "the shell call", |e| matches!(e, ChatEvent::BlockStart { tool_name: Some(_), .. }));

    let queued = rig.prompt("Reply with exactly: bee");
    staged(&mut rig, from, &queued, PromptStage::Queued);
    let steered = rig.prompt("Also say: sea");
    rig.chat(ChatCommand::SendNow { prompt: Some(steered.clone()) });
    staged(&mut rig, from, &queued, PromptStage::Steered);
    staged(&mut rig, from, &steered, PromptStage::Steered);
    let next = rig.prompt("Reply with exactly: dee");
    staged(&mut rig, from, &next, PromptStage::Queued);

    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the steered turn failed: {:#?}", rig.chats(from));
    rig.note_group();
    staged(&mut rig, end.at, &next, PromptStage::Started);
    let drained = rig.turn_end(end.at + 1);
    assert!(drained.ok, "the drained turn failed: {:#?}", rig.chats(end.at));
    let transcript = rig.transcript(1, "every prompt and the drained reply", |t| answered(t, "Reply with exactly: dee", "dee"));
    for text in ["Reply with exactly: bee", "Also say: sea", "Reply with exactly: dee"] {
        assert_eq!(asked(&transcript, text), 1, "{text:?} is asked once: {:#?}", transcript.turns);
    }
    eprintln!("live: codex steered two prompts into a running turn and drained a third as its own turn");
    rig.finish();
}

pub fn fork_and_archive() {
    let mut rig = Rig::new("codex fork and archive", Provider::Codex);
    let from = rig.mark();
    rig.prompt(OK);
    let end = rig.turn_end(from);
    assert!(end.ok, "the turn failed: {:#?}", rig.chats(from));
    rig.note_group();
    let parent = rig.session();
    let transcript = rig.transcript(1, "the reply's fork point", |t| t.turns.iter().any(|t| t.fork_uuid.is_some()));
    let point = transcript.turns.iter().rev().find_map(|t| t.fork_uuid.clone()).unwrap_or_default();

    let forking = rig.mark();
    rig.send(Command::Fork { session: parent.clone(), at_message: point, ask: 7 });
    let at = rig.wait(forking, "the fork", |e| matches!(e, Event::Forked { ask: 7, .. }));
    let Event::Forked { made, .. } = rig.seen[at].clone() else { panic!("not a Forked") };
    let fork = made.unwrap_or_else(|e| panic!("the fork failed: {e}"));
    assert_ne!(fork, parent, "Codex mints the fork's id");
    crate::live_sandbox::record("sessions", &[fork.to_string()]);
    let forked = opened(&mut rig, 2, &fork);
    assert_eq!(forked, transcript.turns, "the fork opens with its parent's turns, once, and none of its own yet");

    let deleting = rig.mark();
    rig.send(Command::Delete { sessions: vec![parent.clone()] });
    let at = rig.wait(deleting, "the delete", |e| matches!(e, Event::Deleted { .. }));
    let Event::Deleted { sessions, refused, .. } = rig.seen[at].clone() else { panic!("not a Deleted") };
    assert_eq!((sessions, refused), (vec![parent.clone()], Vec::new()), "Delete archives the parent");
    assert_eq!(rig.archived_rollouts(parent.as_str()).len(), 1, "the rollout moved to Codex's archive");
    assert!(rig.session_files().is_empty(), "and left sessions/");
    let listing = rig.mark();
    rig.send(Command::LoadSessions);
    rig.wait(
        listing,
        "the list without the parent",
        |e| matches!(e, Event::Sessions(rows) if rows.iter().any(|r| r.id == fork) && !rows.iter().any(|r| r.id == parent)),
    );
    eprintln!("live: codex forked {parent} into {fork}, then archived {parent}");
    rig.finish();
}

/// `session`'s transcript as a window opening it gets it.
fn opened(rig: &mut Rig, view: u64, session: &SessionId) -> Vec<Turn> {
    let from = rig.mark();
    rig.send(Command::OpenTranscript { view, session: session.clone(), branch: None });
    let at = rig.wait(from, "the fork's transcript", |e| matches!(e, Event::Transcript { view: v, .. } if *v == view));
    let Event::Transcript { transcript, .. } = rig.seen[at].clone() else { panic!("not a Transcript") };
    rig.send(Command::CloseTranscript { view });
    transcript.turns
}

pub fn auto_titled() {
    let mut rig = Rig::new("codex auto title", Provider::Codex);
    let from = rig.mark();
    let sent = std::time::Instant::now();
    rig.prompt("We are migrating the billing tables from MySQL to Postgres. Reply with exactly: ok");
    let (named_at, named) = rig.chat_wait_at(from, "Codex keeping Claude's name", |e| matches!(e, ChatEvent::Named { .. }));
    let ChatEvent::Named { name } = named.event else { panic!("not a Named") };
    let end = rig.turn_end(from);
    assert!(end.ok, "the turn failed: {:#?}", rig.chats(from));
    let codex = version(&mut rig, from);
    let thread = rig.session();
    let index = std::fs::read_to_string(rig.codex_home.join("session_index.jsonl")).unwrap_or_default();
    let kept = index.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok());
    let kept: Vec<String> =
        kept.filter(|l| l["id"] == thread.as_str()).filter_map(|l| l["thread_name"].as_str().map(str::to_owned)).collect();
    assert_eq!(kept, std::slice::from_ref(&name), "named once, in Codex's own index: {index}");
    assert!(!name.trim().is_empty() && name.chars().count() <= 100, "{name:?}");
    let during = if named_at < end.at { "while the turn ran" } else { "after the turn ended" };
    eprintln!("live: codex {codex} thread {thread} named {name:?} {during}, {:?} after the send", rig.seen_at[named_at] - sent);
    rig.finish();
}
