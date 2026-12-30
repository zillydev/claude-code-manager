//! A prompt handed back to the box brings its images back onto the box's attachments, beside its text: two prompts
//! queued behind a turn whose CLI then dies (exit 134), one with text and an image and one an image alone, both come
//! back; a queue row's Edit brings its image back with its text; and a row's Withdraw, whose text goes to ↑ recall,
//! still leaves its image in the box rather than losing it.

use ccm_domain::SessionState::Running;
use ccm_domain::backend::chat::{ImageAttachment, PromptId};
use ccm_ui::WindowShell;
use rune::Runtime;

use super::images::{attached, paste};
use super::{box_text, queue, queued_in_host, sent};
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, settle, type_text};

/// The images on the box's attachments, in order.
fn attachments(rt: &Runtime<WindowShell>) -> Vec<ImageAttachment> {
    rt.state.session().chat.attachments.iter().map(|a| a.image.clone()).collect()
}

/// Pastes a `side`×`side` image into the box and queues it with `text` (none: the image alone); the image sent.
fn send_with_image(app: &mut TestApp, side: u32, text: &str) -> ImageAttachment {
    paste(app, side);
    attached(app, 1);
    let image = attachments(&app.rt).remove(0);
    type_text(&mut app.rt, text);
    queue(&mut app.rt);
    assert!(app.rt.state.session().chat.attachments.is_empty(), "sent with the prompt");
    image
}

fn queued(rt: &Runtime<WindowShell>) -> Vec<PromptId> {
    rt.state.session().chat().map(|c| c.queued().map(|p| p.prompt.clone()).collect()).unwrap_or_default()
}

#[test]
fn a_crash_hands_back_each_queued_prompts_images_and_an_image_alone() {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT).flags(&["--exit-code", "134", "--before", BEFORE_RESULT]);
    let mut app = sent(Seed::new(), play, "Go on.", Running);
    app.hold("end");
    let with_text = send_with_image(&mut app, 8, "What is on this?");
    let alone = send_with_image(&mut app, 12, "");
    queued_in_host(&mut app, 2);
    app.release("end");
    app.pump_until("both images back on the box", |rt| rt.state.session().chat.attachments.len() == 2);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "What is on this?", "the text back, the image alone adding none");
    assert_eq!(attachments(&app.rt), [with_text, alone], "in the order they were queued");
    assert!(crate::support::elements(&app.rt).has("attachment-1"), "a chip each");
}

/// Three prompts queued behind `queue-withdraw`'s long reply, the first with an image; its row's id and image.
fn queued_with_image() -> (TestApp, PromptId, ImageAttachment) {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/queue-withdraw"), "Count to three hundred.", Running);
    let image = send_with_image(&mut app, 8, "Then the docs.");
    for text in ["Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        queue(&mut app.rt);
    }
    app.pump_until("three queued", |rt| queued(rt).len() == 3 && rt.state.session().chat_queued().iter().all(|q| !q.sending));
    let first = queued(&app.rt).remove(0);
    (app, first, image)
}

#[test]
fn a_queue_rows_edit_brings_its_image_back_with_its_text() {
    let (mut app, first, image) = queued_with_image();
    app.rt.state.session_mut().queue_edit(first);
    app.pump_until("the prompt back in the box", |rt| box_text(rt) == "Then the docs.");
    app.pump_until("its image back on the box", |rt| !rt.state.session().chat.attachments.is_empty());
    assert_eq!(attachments(&app.rt), [image]);
}

#[test]
fn a_queue_rows_withdraw_sends_its_text_to_recall_and_keeps_its_image_in_the_box() {
    let (mut app, first, image) = queued_with_image();
    app.rt.state.session_mut().queue_withdraw(first.clone());
    app.pump_until("the row withdrawn", |rt| !queued(rt).contains(&first));
    app.pump_until("its image back on the box", |rt| !rt.state.session().chat.attachments.is_empty());
    assert_eq!(attachments(&app.rt), [image]);
    assert_eq!(box_text(&app.rt), "", "the text is not put in the box");
    let recalled: Vec<String> = app.rt.state.session().chat().map(|c| c.timed.iter().map(|t| t.text.clone()).collect()).unwrap_or_default();
    assert_eq!(recalled, ["Then the docs."], "the text waits for ↑");
}
