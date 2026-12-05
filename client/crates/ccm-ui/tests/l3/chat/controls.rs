//! The dock's other controls through the pointer and keys a user has: the model chip, the paperclip's panel, an image
//! dragged over and dropped on the box and its chip's ×, a notice's Retry and Dismiss with its detail beside the
//! buttons, the refusal line's Dismiss, a queued row opening on a press and asked back once, ⌃Enter's Send now, the
//! context figure, and the dock's height cap following the pane below the header as the window shrinks.

use std::path::PathBuf;
use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::chat::{ChatCommand, ImageAttachment};
use ccm_ui::State;
use ccm_ui::tokens::chat::{COMPOSER_MAX_EMS, COMPOSER_MAX_SHARE};
use rune::{Key, Mods, Runtime};

use super::{PNG, SHOT, attached, click_in};
use super::{box_text, count, enter, hosted, queue_key, sends, show};
use crate::session_rows::ns;
use crate::support::type_text;
use crate::support::{SCALE, SHIFT, TALL, click, data, elements, focused, press, rect, rect_in, runtime_on, runtime_with, settle, sid};

fn with_image(name: &str) -> Arc<FakeBackend> {
    let mut d = data(name);
    d.images.insert(SHOT.to_owned(), ImageAttachment { media_type: "image/png".to_owned(), base64: PNG.to_owned() });
    Arc::new(FakeBackend::from_data(d))
}

#[test]
fn the_model_chip_toggles_its_menu_and_keeps_the_caret_in_the_box() {
    let mut rt = crate::support::runtime("idle");
    show(&mut rt, &sid(crate::transcript::first_idle()));
    click(&mut rt, "model-chip");
    assert!(rt.state.chat.model.is_some(), "a press opens the menu");
    assert_eq!(focused(&rt).as_deref(), Some("composer"));
    click(&mut rt, "model-chip");
    assert!(rt.state.chat.model.is_none(), "a second press closes it");
}

#[test]
fn the_paperclip_and_a_drop_attach_images_and_a_chips_cross_removes_one() {
    let backend = with_image("idle");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(crate::transcript::first_idle()));
    click(&mut rt, "attach");
    assert!(rt.file_dialog().is_some() && rt.file_dialog_multiple(), "the paperclip opens the panel for several files");
    let picked = rt.resolve_file_dialog_files(Some(vec![PathBuf::from(SHOT)]));
    assert!(picked.is_ok(), "{picked:?}");
    attached(&mut rt, 1);
    // The chip's thumbnail decodes on a worker; a decode landing during the drag would hold its hover a frame.
    rt.state.transcript_view().images.wait();
    settle(&mut rt);
    assert!(elements(&rt).has("attachment-0"), "the image's chip shows over the field");
    assert_eq!(elements(&rt).label("chat-action"), Some("Send (Enter)"), "an image alone can be sent");

    let [x, y, w, h] = rect(&rt, "composer-box");
    let over = Some((x + w / 2.0, y + h / 2.0));
    rt.drag_files(vec![PathBuf::from(SHOT)], over);
    rt.frame(0.0);
    assert!(rt.state.chat.drop_hover, "an image dragged over the box lights its border");
    rt.drag_files_leave();
    rt.frame(0.0);
    assert!(!rt.state.chat.drop_hover, "and goes out when the drag leaves");
    rt.drag_files(vec![PathBuf::from(SHOT)], over);
    rt.frame(0.0);
    rt.drop_files(vec![PathBuf::from(SHOT)], over);
    attached(&mut rt, 2);
    assert!(!rt.state.chat.drop_hover, "a drop ends the hover");
    settle(&mut rt);

    click_in(&mut rt, "attachment-1", "remove");
    assert_eq!(rt.state.chat.attachments.len(), 1, "× removes its own image");
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "and leaves the caret in the box");
}

#[test]
fn a_crash_notices_detail_sits_under_its_words_beside_retry_which_sends_continue() {
    let Some(backend) = FakeBackend::scenario("error-states").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x906)));
    settle(&mut rt);
    let words = rect_in(&rt, "chat-notice", "words");
    let detail = rect_in(&rt, "chat-notice", "notice-detail");
    let retry = rect(&rt, "notice-retry");
    assert!(detail[1] >= words[1] && detail[1] + detail[3] <= words[1] + words[3] + 0.5, "the detail is in the words' column");
    let centre = |r: [f32; 4]| r[1] + r[3] / 2.0;
    assert!((centre(retry) - centre(words)).abs() <= 0.5, "Retry is centred beside both lines: {retry:?} by {words:?}");
    click(&mut rt, "notice-retry");
    assert_eq!(sends(&backend), ["continue"]);
}

#[test]
fn dismiss_hides_a_notice_and_the_refusal_line() {
    let Some(backend) = FakeBackend::scenario("error-states").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x901)));
    settle(&mut rt);
    assert!(elements(&rt).has("chat-notice"));
    click(&mut rt, "notice-dismiss");
    assert!(!elements(&rt).has("chat-notice"), "Dismiss hides the limit's notice here");

    click(&mut rt, "composer");
    type_text(&mut rt, "/clear");
    enter(&mut rt);
    settle(&mut rt);
    assert!(elements(&rt).has("chat-line"), "a refused /clear says why");
    assert_eq!(box_text(&rt), "/clear", "and keeps the box");
    click(&mut rt, "line-dismiss");
    assert!(!elements(&rt).has("chat-line"));
}

#[test]
fn a_queued_row_opens_on_a_press_and_two_enters_on_it_ask_it_back_once() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let Some(first) = rt.state.chat_queued().first().map(|q| q.prompt.clone()) else { panic!("queued rows") };
    click_in(&mut rt, &super::row(&first), "queued-body");
    assert!(rt.state.chat.queue_open.contains(&first), "a press on the text opens it");
    click_in(&mut rt, &super::row(&first), "queued-body");
    assert!(!rt.state.chat.queue_open.contains(&first), "and another clamps it again");

    click(&mut rt, "composer");
    press(&mut rt, Key::Tab, SHIFT);
    let Some(newest) = rt.state.chat_queued().last().map(|q| q.prompt.clone()) else { panic!("queued rows") };
    assert_eq!(focused(&rt), Some(super::row(&newest)));
    queue_key(&mut rt, Key::Enter);
    queue_key(&mut rt, Key::Enter);
    rt.frame(0.0);
    let asked = count(&backend, |c| matches!(c, ChatCommand::Withdraw { prompt } if *prompt == newest));
    assert_eq!(asked, 1, "the row was asked back once; the second Enter met it waiting");
}

#[test]
fn ctrl_enter_in_an_empty_box_sends_the_queue_now() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    press(&mut rt, Key::Enter, Mods { ctrl: true, ..Mods::default() });
    assert_eq!(count(&backend, |c| matches!(c, ChatCommand::SendNow { prompt: None })), 1);
}

#[test]
fn the_context_figure_is_the_last_replys_context_and_hides_before_any() {
    let mut d = data("queued-three");
    let Some(id) = d.rows.first().map(|r| r.id.clone()) else { panic!("a row") };
    if let Some(tr) = d.transcripts.get_mut(&id) {
        tr.stats.context_tokens = 31_000;
    }
    let mut rt = runtime_on(Arc::new(FakeBackend::from_data(d)));
    show(&mut rt, &id);
    assert_eq!(elements(&rt).text_in("toolbar", "context"), Some("31k context"), "not the session's lifetime tokens");

    let mut d = data("queued-three");
    for tr in d.transcripts.values_mut() {
        tr.stats.context_tokens = 0;
    }
    let mut rt = runtime_on(Arc::new(FakeBackend::from_data(d)));
    show(&mut rt, &id);
    assert!(!elements(&rt).has("context"), "no reply read any context yet");
}

#[test]
fn a_shorter_window_caps_the_dock_to_the_pane_below_the_header() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_with(Arc::clone(&backend), TALL, true);
    let id = hosted(&rt);
    show(&mut rt, &id);
    type_text(&mut rt, &["A draft that runs on."; 15].join("\n"));
    settle(&mut rt);
    let t = ccm_ui::tokens::theme(rt.state.config(), true);
    let above = TALL.1 - rect(&rt, "chat-body")[3];
    // Just tall enough that the box keeps its 15.5 em cap, so only the dock's own cap moves with the window.
    let pane_h = (t.em(COMPOSER_MAX_EMS) / COMPOSER_MAX_SHARE).ceil() + 1.0;
    rt.set_viewport((TALL.0, pane_h + above), SCALE);
    settle(&mut rt);
    let [_, pane_y, _, pane] = rect(&rt, "chat-body");
    let [_, dock_y, _, dock] = rect(&rt, "dock");
    assert!(dock <= t.dock_max_h(pane) + 0.5, "the dock is {dock} high in a pane {pane} high: over {}", t.dock_max_h(pane));
    assert!(dock_y >= pane_y, "the dock stays below the header");
}

#[test]
fn a_short_start_screen_scrolls_its_recent_sessions_into_reach() {
    let Some(backend) = FakeBackend::scenario("chat-start").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_with(Arc::clone(&backend), ccm_ui::tokens::MIN_WINDOW, true);
    rt.update(|s, _| s.new_session(ccm_domain::Provider::Claude, "/fake/code/web-app"));
    settle(&mut rt);
    let Some(last) = rt.elements().into_iter().filter_map(|e| e.key.filter(|k| k.starts_with("recent:"))).next_back() else {
        panic!("recent rows")
    };
    let [x, y, w, h] = rect(&rt, "start-bottom");
    let bottom = |rt: &Runtime<State>| {
        let [_, ry, _, rh] = rect(rt, &last);
        ry + rh
    };
    assert!(bottom(&rt) > y + h, "the pane is short enough that the last row starts out of view");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.wheel(x + w / 2.0, y + h / 2.0, -200.0);
    settle(&mut rt);
    assert!(bottom(&rt) <= y + h + 0.5, "a wheel brings the last row into view: {} past {}", bottom(&rt), y + h);
}
