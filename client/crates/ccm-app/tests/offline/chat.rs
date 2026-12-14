//! The chat pane through the real binary, its hosts `ccm-replay` playing recorded traces: a prompt typed and sent on an
//! idle session, Esc stopping a streaming reply with the box's text kept, a Claude question answered from the box, the
//! `/` menu opening on a command word once a turn told the box the CLI's commands, and a new Agy session's form answered
//! from the box. Each waits (`wait_s`) for the key the host's state draws.

use std::path::Path;

use ccm_core::testkit::AgyStep;

use crate::support::agy::{Trace, answering};
use crate::support::{Job, Replay, Run, Seed, Who, render, render_all};

const SEND: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture("inbox/notes"), reply)]);
const STOP: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture("inbox/dark"), interrupted)]);
const ANSWER: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture("inbox/dark"), question)]);
const FORM: Seed<'static> = Seed::FIXTURES.plays(&[(Who::NewAgy, form)]);

fn reply(_: &Path) -> Replay {
    Replay::new("claude-wire/turn-reply")
}

/// A reply that streams until the CLI is sent an interrupt.
fn interrupted(_: &Path) -> Replay {
    Replay::new("claude-wire/turn-interrupt-text")
}

fn question(_: &Path) -> Replay {
    Replay::new("claude-wire/question")
}

/// A new Agy session's CLI: `acp-elicitation`, whose one turn asks two questions in a form. agy writes the prompt's
/// user step before it asks and the reply's planner step before the turn's answer, so the session lists, rekeyed, while
/// the form waits.
fn form(dir: &Path) -> Replay {
    let trace = Trace::recorded("acp-elicitation");
    let [at] = trace.prompts()[..] else { panic!("acp-elicitation sends one prompt") };
    let turn = trace.turn(at);
    let cwd = dir.join("home/form");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("{}: {e}", cwd.display()));
    let asked = [AgyStep::Prompt(&turn.prompt)];
    let replied = [AgyStep::Reply(&turn.reply)];
    trace.play(dir, &cwd, &[(&asked, "\"elicitation/create\"".to_owned()), (&replied, answering(&turn))])
}

fn texts(run: &Run) -> Vec<&str> {
    run.tree.0.iter().filter(|e| !e.exiting).filter_map(|e| e.text.as_deref()).collect()
}

#[test]
fn chat_walks_send_stop_answer_and_open_the_slash_menu() {
    let jobs = [
        Job::walk_tall("chat-send", SEND, "chat-send.json"),
        Job::walk_tall("chat-stop", STOP, "chat-stop.json"),
        Job::walk_tall("chat-answer", ANSWER, "chat-answer.json"),
        Job::walk_tall("chat-slash", SEND, "chat-slash.json"),
    ];
    let [send, stop, answer, slash] = <[_; 4]>::try_from(render_all(&jobs)).unwrap_or_else(|_| panic!("four jobs, four runs"));

    let said = texts(&send);
    assert!(said.contains(&"Hello from the walk"), "the prompt: {said:?}");
    assert!(said.iter().any(|t| t.starts_with("Done:")), "its recorded reply: {said:?}");
    assert_eq!(send.tree.text("composer").unwrap_or_default(), "", "the send emptied the box");
    assert!(send.tree.has("activity-ended"), "the turn ended");

    assert!(texts(&stop).contains(&"Stopped by you"), "Esc stopped the reply");
    assert_eq!(stop.tree.text("composer"), Some("keep this"), "and left the box's text alone");
    assert_eq!(stop.tree.label("chat-action"), Some("Send (Enter)"), "nothing runs now");

    assert!(!answer.tree.has("chat-card"), "the answer took the card away");
    assert!(answer.tree.has("activity-ended"), "the turn the answer let go on ended");

    let rows: Vec<&str> = slash.tree.0.iter().filter_map(|e| e.key.as_deref()).filter(|k| k.starts_with("slash:")).collect();
    assert!(slash.tree.has("slash-menu") && !rows.is_empty(), "the menu lists the CLI's commands matching /co: {rows:?}");
    assert_eq!(slash.tree.text("composer"), Some("/co"));
}

#[test]
fn a_new_agy_sessions_form_is_answered_from_the_box_and_the_session_stays_listed() {
    let run = render(&Job::walk_at("chat-agy-form", FORM, "chat-agy-form.json", "end"));
    let session = Trace::recorded("acp-elicitation").session();
    assert!(run.tree.has(&format!("session:{session}")), "the rekeyed session lists: {:?}", run.tree.session_rows());
    assert!(run.tree.has("session-header"), "the pane still shows it");
    assert!(!run.tree.has("chat-card"), "the answer took the form away");
    assert!(run.tree.has("activity-ended"), "the turn the answer let go on ended");
    assert_eq!(run.tree.text("composer").unwrap_or_default(), "", "the box's write-in went into the form");
    let sent = run.wire.get("agy").map(Vec::as_slice).unwrap_or_default();
    let answer = sent.iter().find(|l| l["result"]["action"].is_string()).unwrap_or_else(|| panic!("no answer to the form: {sent:#?}"));
    let content = &answer["result"]["content"];
    assert_eq!(
        (&answer["result"]["action"], &content["q1_other"], &content["q2"]),
        (&"accept".into(), &"Green".into(), &"1".into()),
        "{answer}"
    );
    let said = texts(&run);
    assert!(said.iter().any(|t| t.contains("Your answers")), "the recorded reply: {said:?}");
}

fn transient_agy(dir: &Path) -> Replay {
    let trace = Trace::recorded("acp-session");
    let turn = trace.turn(trace.prompts()[0]);
    let cwd = dir.join("home/retry");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("{}: {e}", cwd.display()));
    let steps = [
        AgyStep::Prompt(&turn.prompt),
        AgyStep::Reply(&turn.reply),
        AgyStep::Failed("NOT_FOUND (code 404): Requested entity was not found."),
    ];
    trace.play(dir, &cwd, &[(&steps, answering(&turn))])
}

#[test]
fn agy_retry_counts_down_without_a_failure_notice_and_escape_stops_it() {
    const RETRY: Seed<'static> = Seed::FIXTURES.plays(&[(Who::NewAgy, transient_agy)]);
    let job = Job::shot("chat-agy-retry", RETRY, "chat-agy-retry.json", None);
    let run = render(&Job { at: Some("retry"), ..job });
    assert_eq!(run.tree.text("activity-phrase").map(str::trim), Some("Retrying in"));
    assert!(matches!(run.tree.text("activity-countdown"), Some("2s" | "1s")));
    assert_eq!(run.tree.text("activity-tail").map(str::trim), Some("(attempt 1 of 2)"));
    assert!(!run.tree.has("chat-notice") && !run.tree.has("activity-ended"));
    let stopped = render(&Job::walk_at("chat-agy-retry-stop", RETRY, "chat-agy-retry.json", "stopped"));
    assert!(stopped.tree.has("activity-stopped") && !stopped.tree.has("activity-countdown"));
    assert_eq!(stopped.wire["agy"].iter().filter(|l| l["method"] == "session/prompt").count(), 1);
}
