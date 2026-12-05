//! Short and narrow windows: at 640×420 and 820×560 the header never scrolls out and the composer box stays whole on
//! screen, whatever the dock holds (a long draft over three queued prompts, a waiting card, a crash's notice, the start
//! screen): the queue gives up rows, and the card and the box give way to their floors (the card's head, first option
//! and keys line; the box's three lines where they fit, else as many as do, or its own lines when fewer).

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::Provider;
use ccm_ui::State;
use ccm_ui::tokens::chat::{COMPOSER_FLOOR_LINES, COMPOSER_MIN_LINES};
use ccm_ui::tokens::{MIN_WINDOW, WINDOW};
use rune::{ElementInfo, Runtime};

use super::show;
use crate::session_rows::ns;
use crate::support::{NARROW, runtime_with, settle, sid, type_text};

/// The element keyed `key` drawn whole and inside the window.
fn whole_on_screen(rt: &Runtime<State>, key: &str, size: (f32, f32)) -> Result<(), String> {
    let Some(e) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting) else { return Err(format!("no {key}")) };
    let [x, y, w, h] = e.rect;
    let clipped = (e.visible[3] - h).abs() > 0.5 || (e.visible[2] - w).abs() > 0.5;
    let outside = x < -0.5 || y < -0.5 || x + w > size.0 + 0.5 || y + h > size.1 + 0.5;
    if clipped || outside { Err(format!("{key} at {:?}, visible {:?}", e.rect, e.visible)) } else { Ok(()) }
}

fn long_draft(rt: &mut Runtime<State>) {
    type_text(rt, &["A draft that runs on and on."; 14].join("\n"));
}

#[test]
fn the_header_and_the_box_stay_on_screen_in_short_windows() {
    let cases: [(&str, &str, Option<u32>, bool); 6] = [
        ("queued with a long draft", "queued-three", Some(0x401), true),
        ("a question card", "claude-question", Some(0x501), false),
        ("a question card over a long draft", "claude-question", Some(0x501), true),
        ("a permission with its warning", "permission-warning", Some(0x801), true),
        ("a crash's notice", "error-states", Some(0x906), true),
        ("the start screen", "chat-start", None, true),
    ];
    for size in [MIN_WINDOW, NARROW] {
        for (case, name, session, draft) in cases {
            let Some(backend) = FakeBackend::scenario(name).map(Arc::new) else { panic!("no {name}") };
            let mut rt = runtime_with(backend, size, true);
            let header = match session {
                Some(n) => {
                    show(&mut rt, &sid(&ns(n)));
                    "session-header"
                }
                None => {
                    rt.update(|s, _| s.new_session(Provider::Claude, "/fake/code/web-app"));
                    settle(&mut rt);
                    crate::support::click(&mut rt, "composer");
                    "new-session-header"
                }
            };
            if draft {
                long_draft(&mut rt);
            }
            settle(&mut rt);
            for key in [header, "composer-box", "chat-action"] {
                if let Err(why) = whole_on_screen(&rt, key, size) {
                    panic!("{case} at {size:?}: {why}");
                }
            }
        }
    }
}

/// The composer's scroll bar and its thumb, if they show.
fn box_bar(rt: &Runtime<State>) -> Option<(ElementInfo, [f32; 4])> {
    let all = rt.elements();
    let in_area = |e: &ElementInfo, part: &str| {
        !e.exiting && e.path.contains("composer-box/") && e.path.contains(&format!("scroll-scroll-area/{part}"))
    };
    let bar = all.iter().find(|e| in_area(e, "scroll-bar") && e.key.as_deref() == Some("scroll-bar"))?;
    let thumb = all.iter().find(|e| in_area(e, "scroll-bar/") && e.key.as_deref() == Some("thumb"))?;
    (bar.opacity == 1.0 && thumb.rect[3] > 0.0).then(|| (bar.clone(), thumb.rect))
}

/// Past `COMPOSER_MAX_LINES` the box shows the app's classic bar down its right, inside the field's padding as the text
/// is at its left, and clear of the text, which wheels under it.
#[test]
fn a_draft_past_the_boxs_cap_shows_the_classic_bar_in_a_gutter_clear_of_its_text() {
    for size in [WINDOW, NARROW] {
        let Some(backend) = FakeBackend::scenario("idle").map(Arc::new) else { panic!("no idle") };
        let mut rt = runtime_with(backend, size, true);
        show(&mut rt, &sid(crate::transcript::first_idle()));
        crate::support::click(&mut rt, "composer");
        type_text(&mut rt, "One line.");
        settle(&mut rt);
        assert!(box_bar(&rt).is_none(), "at {size:?}: a one-line draft shows a bar");
        long_draft(&mut rt);
        settle(&mut rt);
        let Some((bar, thumb)) = box_bar(&rt) else { panic!("at {size:?}: a long draft shows no bar") };
        let t = ccm_ui::tokens::theme(rt.state.config(), true);
        let [x, _, w, _] = crate::support::rect_in(&rt, "composer-box", "field");
        let edge = x + w - t.space.md;
        assert!((bar.rect[0] + bar.rect[2] - edge).abs() < 0.5, "at {size:?}: the bar {:?} ends at the padding, {edge}", bar.rect);
        let Some(field) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("composer") && !e.exiting) else { panic!("no box") };
        assert!(
            field.visible[0] + field.visible[2] <= bar.rect[0] + 0.5,
            "at {size:?}: the text {:?} runs under the bar {:?}",
            field.visible,
            bar.rect
        );
        let [fx, fy, fw, fh] = field.visible;
        for _ in 0..10 {
            rt.wheel(fx + fw / 2.0, fy + fh / 2.0, 200.0);
            rt.frame(1.0 / 60.0);
        }
        let Some((_, up)) = box_bar(&rt) else { panic!("at {size:?}: the bar went on a wheel") };
        assert!(up[1] < thumb[1] - 0.5, "at {size:?}: wheeling up left the thumb at {:?} (was {thumb:?})", up);
    }
}

#[test]
fn the_boxs_floor_is_its_height_with_one_line() {
    let mut rt = crate::support::runtime("idle");
    show(&mut rt, &sid(crate::transcript::first_idle()));
    let t = ccm_ui::tokens::theme(rt.state.config(), true);
    // The box's own parts, which its floor never stretches.
    let rect_in = |child: &str| crate::support::rect_in(&rt, "composer-box", child)[3];
    let h = rect_in("field") + rect_in("toolbar");
    let floor = t.composer_box_min_h(1);
    assert!((h - floor).abs() < 0.5, "a one-line box is {h} high, its floor {floor}");
    let drawn = crate::support::rect(&rt, "composer-box")[3];
    assert!((drawn - h).abs() < 0.5, "the floor stretched the box to {drawn}");
}

/// How much of `key` shows, as a share of its height.
fn shown(rt: &Runtime<State>, key: &str) -> f32 {
    let Some(e) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting) else { return 0.0 };
    if e.rect[3] > 0.0 { e.visible[3] / e.rect[3] } else { 0.0 }
}

#[test]
fn a_squeezed_card_keeps_its_head_first_row_and_keys_line_and_the_box_three_lines_where_they_fit() {
    let cases = [("claude-question", 0x501, "card-header"), ("permission-warning", 0x801, "card-title")];
    for size in [MIN_WINDOW, NARROW] {
        for (name, n, head) in cases {
            let Some(backend) = FakeBackend::scenario(name).map(Arc::new) else { panic!("no {name}") };
            let mut rt = runtime_with(backend, size, true);
            show(&mut rt, &sid(&ns(n)));
            long_draft(&mut rt);
            settle(&mut rt);
            for key in [head, "card-option-0", "card-keys"] {
                assert!(shown(&rt, key) > 0.99, "{name} at {size:?}: {key} shows {:.2} of itself", shown(&rt, key));
            }
            let t = ccm_ui::tokens::theme(rt.state.config(), true);
            // The field's rect is its whole text; what the box shows of it is what the floor keeps.
            let Some(field) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("composer") && !e.exiting) else {
                panic!("no box")
            };
            let lines = if size == NARROW { COMPOSER_FLOOR_LINES } else { COMPOSER_MIN_LINES };
            let floor = lines as f32 * t.font.t.prose.line_px();
            let shown = field.visible[3];
            assert!(shown >= floor - 0.5, "{name} at {size:?}: the box shows {shown} of its field, under {lines} lines ({floor})");
        }
    }
}

/// A Bash call `lines` lines long, waiting for permission.
fn long_command(lines: usize) -> ccm_domain::backend::chat::ChatEvent {
    use ccm_domain::machines::request::{RawClaudePermission, RawToolInput, claude_permission};
    let command: String = (1..=lines).map(|n| format!("echo line {n}")).collect::<Vec<_>>().join("\n");
    let raw = RawClaudePermission { tool_name: "Bash".into(), requires_user_interaction: true, ..RawClaudePermission::default() };
    let json = serde_json::json!({ "command": command }).to_string();
    let card = claude_permission("req-long", raw, RawToolInput { command: Some(command), ..RawToolInput::default() }, json);
    ccm_domain::backend::chat::ChatEvent::Request { card }
}

#[test]
fn a_permission_with_a_long_input_scrolls_it_and_keeps_the_box_on_screen() {
    for size in [ccm_ui::tokens::WINDOW, MIN_WINDOW] {
        let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
        let mut rt = runtime_with(Arc::clone(&backend), size, true);
        let id = super::hosted(&rt);
        // Waiting before the session shows, so the card is first laid out before the pane caps it.
        assert!(backend.hooks().inject_event(&id, long_command(60)), "the CLI runs");
        settle(&mut rt);
        show(&mut rt, &id);
        for _ in 0..4 {
            settle(&mut rt);
        }
        assert!(rt.find("card-option-0").is_some(), "the card shows");
        for key in ["session-header", "composer-box", "chat-action", "card-keys"] {
            if let Err(why) = whole_on_screen(&rt, key, size) {
                panic!("at {size:?}: {why}");
            }
        }
        let body = crate::support::rect(&rt, "card-body")[3];
        let tool_input = ccm_ui::tokens::transcript::scroll_box(ccm_domain::appearance::SCROLL_PX.tool_input);
        assert!(
            body <= tool_input + 2.0 * ccm_ui::tokens::theme(rt.state.config(), true).space.sm,
            "the command scrolls in its own box: {body}"
        );
        let card = crate::support::rect(&rt, ccm_ui::state::chat::CARD)[3];
        let pane = rt.state.chat.pane()[3];
        assert!(card <= pane / 2.0 + 0.5, "at {size:?}: the card is {card} high in a {pane} pane");
    }
}
