//! Sessions shown mid-turn: a Claude and an Agy reply streaming, and a running Claude turn with three prompts queued.

use ccm_domain::Provider;

use super::ScenarioData;
use super::build::{Scene, chat, working};
use crate::fake::hooks::STREAM;
use crate::fake::script::{Beat, DriverScript, Reply};

/// A long answer, so a turn held mid-block shows half of it.
const LONG_ANSWER: &str = "The tail follower reads only what was appended since its last read: it keeps the byte offset and the \
inode, reopens the file when the inode changes, and lets a burst of writes settle before it parses, so one turn written as \
several lines arrives as one delta. A rename keeps the inode, so the offset stays valid; a rewrite does not, so it starts over.";

pub(super) fn claude_streaming() -> ScenarioData {
    let mut scene = Scene::new("claude-streaming");
    let book = chat(0x201, &[("How does the tail follower work?", "It watches the session file.")]);
    let id = scene.session(0x201, Provider::Claude, "Explain the tail follower", "core", book.turns());
    let reply = Reply::new(vec![
        Beat::thinking("They want the details: offsets, inode changes and the debounce."),
        Beat::tool("Read", r#"{"file_path":"/fake/code/core/src/store/tail.rs"}"#, "pub struct Tail { offset: u64 }"),
        Beat::text(LONG_ANSWER),
    ]);
    scene.script(&id, DriverScript::claude(vec![reply]));
    scene.live(0x201, &[format!("{STREAM}-2").as_str()], &["Go deeper: what happens on a rewrite?"]);
    let idle = chat(0x202, &[("Summarize the README.", "It covers the crates and the gates.")]);
    scene.session(0x202, Provider::Claude, "Summarize the README", "core", idle.turns());
    scene.finish()
}

pub(super) fn agy_streaming() -> ScenarioData {
    let mut scene = Scene::new("agy-streaming");
    let book = chat(0x301, &[("Where is the steps reader?", "In agy/steps.rs.")]);
    let id = scene.session(0x301, Provider::Agy, "Read the steps table", "core", book.turns());
    let reply = Reply::new(vec![Beat::thinking("The steps table has a type column; 17 is an error."), Beat::text(LONG_ANSWER)]);
    scene.script(&id, DriverScript::agy(vec![reply]));
    scene.live(0x301, &[format!("{STREAM}-1").as_str()], &["Explain how a failed turn is detected."]);
    scene.finish()
}

pub(super) fn queued_three() -> ScenarioData {
    let mut scene = Scene::new("queued-three");
    let book = chat(0x401, &[("Run the test suite.", "All 212 tests pass.")]);
    let id = scene.session(0x401, Provider::Claude, "Queue up the follow-ups", "web-app", book.turns());
    let merged = Reply::new(vec![Beat::text("Done with all three: the lint is clean, the docs build and the changelog has an entry.")]);
    scene.script(&id, DriverScript::claude(vec![working("the flaky test"), merged]));
    let prompts = ["Fix the flaky test.", "Then run the linter.", "Then rebuild the docs.", "Then add a changelog entry."];
    scene.live(0x401, &[STREAM], &prompts);
    scene.finish()
}
