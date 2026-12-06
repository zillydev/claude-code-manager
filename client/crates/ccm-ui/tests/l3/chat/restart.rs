//! What outlives the app: a quit hands the prompts queued behind a running turn to the box of the next run, and an app
//! that dies with prompts written ahead of its CLI (`pending.json`) has the next run hand them back.

use ccm_domain::SessionState::Running;

use super::{HOSTED, box_text, enter, next_run, queued_texts, quit, sent, show};
use crate::support::{BEFORE_RESULT, Replay, Seed, settle, type_text};

/// A reply held running in `HOSTED` and three prompts queued behind it; their texts.
fn queued_three() -> (crate::support::TestApp, Vec<String>) {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT), "Go on.", Running);
    app.hold("end");
    for text in ["Then the docs.", "Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    app.pump_until("three queued", |rt| queued_texts(rt).len() == 3);
    let texts = queued_texts(&app.rt);
    (app, texts)
}

#[test]
fn a_quit_hands_the_queued_prompts_to_the_box_of_the_next_run() {
    let (mut app, texts) = queued_three();
    quit(&mut app.rt);
    let mut next = next_run(&app, Seed::new()).start();
    show(&mut next, HOSTED);
    next.pump_until("the prompts back", |rt| !box_text(rt).is_empty());
    settle(&mut next.rt);
    assert_eq!(box_text(&next.rt), texts.join("\n\n"), "each queued prompt, oldest first");
}

#[test]
fn an_app_crash_leaves_unsent_prompts_pending_and_the_next_run_hands_them_back() {
    let (app, texts) = queued_three();
    let (store, id) = (ccm_core::persist::PendingStore::new(app.config.pending_json()), app.sid(HOSTED));
    let written = || -> Vec<String> {
        store.read().unwrap_or_default().get(&id).map(|p| p.iter().map(|(_, t)| t.clone()).collect()).unwrap_or_default()
    };
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || written() == texts), "written ahead of the CLI: {:?}", written());
    // No quit: the next run starts on what the app left, the prompts still pending.
    let mut next = next_run(&app, Seed::new()).start();
    show(&mut next, HOSTED);
    next.pump_until("the prompts back", |rt| !box_text(rt).is_empty());
    settle(&mut next.rt);
    assert_eq!(box_text(&next.rt), texts.join("\n\n"));
}
