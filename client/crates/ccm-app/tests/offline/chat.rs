//! The chat pane through the real binary, its hosts `ccm-replay` playing recorded traces: a prompt typed and sent on an
//! idle session, Esc stopping a streaming reply with the box's text kept, a Claude question answered from the box, and
//! the `/` menu opening on a command word once a turn told the box the CLI's commands. Each waits (`wait_s`) for the
//! key the host's state draws.

use std::path::Path;

use crate::support::{Job, Replay, Run, Seed, Who, render_all};

const SEND: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture("inbox/notes"), reply)]);
const STOP: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture("inbox/dark"), interrupted)]);
const ANSWER: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture("inbox/dark"), question)]);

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
