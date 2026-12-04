//! The chat pane through the real binary: a prompt typed and sent on an idle session, Esc stopping a streaming reply
//! with the box's text kept, a Claude question answered from the box, and the `/` menu opening on a command word. Each
//! waits (`wait_s`) for the activity row's end line, which the fake's host draws once the turn is over; the fake's
//! clock follows the script's virtual time, so the card's arrival dwell passes as it would.

use crate::support::{Job, Run, render_all};

fn texts(run: &Run) -> Vec<&str> {
    run.tree.0.iter().filter(|e| !e.exiting).filter_map(|e| e.text.as_deref()).collect()
}

#[test]
fn chat_walks_send_stop_answer_and_open_the_slash_menu() {
    let jobs = [
        Job::walk("chat-send", "idle", "chat-send.json"),
        Job::walk("chat-stop", "claude-streaming", "chat-stop.json"),
        Job::walk("chat-answer", "claude-question", "chat-answer.json"),
        Job::walk("chat-slash", "slash-output", "chat-slash.json"),
    ];
    let [send, stop, answer, slash] = <[_; 4]>::try_from(render_all(&jobs)).unwrap_or_else(|_| panic!("four jobs, four runs"));

    let said = texts(&send);
    assert!(said.contains(&"Hello from the walk") && said.contains(&"Echo: Hello from the walk"), "the prompt and its reply: {said:?}");
    assert_eq!(send.tree.text("composer").unwrap_or_default(), "", "the send emptied the box");
    assert!(send.tree.has("activity-ended"), "the turn ended");

    assert!(texts(&stop).contains(&"Stopped by you"), "Esc stopped the reply");
    assert_eq!(stop.tree.text("composer"), Some("keep this"), "and left the box's text alone");
    assert_eq!(stop.tree.label("chat-action"), Some("Send (Enter)"), "nothing runs now");

    assert!(!answer.tree.has("chat-card"), "the answer took the card away");
    assert!(texts(&answer).contains(&"Setting it up now."), "the reply after the answer");
    assert!(answer.tree.has("activity-ended"));

    for key in ["slash-menu", "slash:compact", "slash:context", "slash:config"] {
        let rows: Vec<&str> = slash.tree.0.iter().filter_map(|e| e.key.as_deref()).filter(|k| k.starts_with("slash")).collect();
        assert!(slash.tree.has(key), "{key} in {rows:?}");
    }
    assert_eq!(slash.tree.text("composer"), Some("/co"));
}
