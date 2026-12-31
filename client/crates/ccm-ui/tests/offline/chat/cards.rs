//! A card's answer goes out once: two Enters in one frame on a question or a permission answer it once and send no
//! prompt; an Enter inside the card's arrival dwell answers nothing and one past it answers, the keys line keyed
//! `card-keys-armed` only past it; the dwell starts again
//! when another window shows the card or the window comes back to the front; a press on a permission row
//! answers with its option and leaves the keys in the box; and two windows answering at once answer once. The recorded
//! `question` and `perm-bash` traces wait at their card until the CLI is sent the answer.

use ccm_ui::WindowShell;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};
use rune::{Key, Runtime};
use serde_json::{Value, json};

use ccm_ui::state::chat::reveal::{CARD_OWN, card_option};

use super::{ANSWER, HOSTED, PROMPT, enter, on_wire, past_dwell, queue_key, show};
use crate::support::{
    Replay, SCALE, Seed, TestApp, click, elements, focused, frames, gpu_slot, rect, rect_in, settle, settle_with, snap_path, type_text,
};
use crate::test_app::fixtures::FIXTURES;
use crate::test_app::screenshots::{MOCKS, with_question_images};
use ccm_ui::tokens::transcript::INLINE_THUMB_MAX_H;

/// `trace`'s card waiting in `HOSTED`'s pane, its first prompt sent from the box.
fn at_card(seed: Seed, trace: &str) -> TestApp {
    playing_to_card(seed, Replay::new(trace))
}

/// `at_card` with `HOSTED`'s host playing `play`.
fn playing_to_card(seed: Seed, play: Replay) -> TestApp {
    let mut app = seed.replay(HOSTED, play).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.until_host(HOSTED, ccm_domain::SessionState::AwaitingInput);
    app.pump_until("the card", |rt| rt.find("card-option-0").is_some());
    app
}

/// `claude-wire/perm-edit` asking for `tool` with `input` instead.
fn asking_for(tool: &str, input: Value) -> Replay {
    let trace = "claude-wire/perm-edit";
    let wire = std::fs::read_to_string(format!("{FIXTURES}/{trace}.jsonl")).unwrap();
    let line = wire.lines().find(|l| l.contains("can_use_tool")).unwrap();
    let mut record: Value = serde_json::from_str(line).unwrap();
    let mut asked: Value = serde_json::from_str(record["stdout"].as_str().unwrap()).unwrap();
    (asked["request"]["tool_name"], asked["request"]["input"]) = (json!(tool), input);
    record["stdout"] = json!(asked.to_string());
    Replay::new(trace).edit(line, &record.to_string())
}

#[test]
fn a_permission_names_its_file_over_a_diff_which_does_not_and_never_a_second_time_over_its_input() {
    let app = at_card(Seed::new(), "claude-wire/perm-edit");
    let tree = elements(&app.rt);
    assert_eq!((tree.text("card-path"), tree.text("card-diff")), (Some("/work/notes.txt"), Some("- beta\n+ delta")));

    let search = asking_for("mcp__fs__search", json!({ "path": "/work/src", "pattern": "beta" }));
    let app = playing_to_card(Seed::new(), search);
    let texts = elements(&app.rt).texts_under("chat-card").join("\n");
    assert_eq!(texts.matches("/work/src").count(), 1, "{texts}");
}

fn two_enters_in_one_frame(trace: &str) {
    let mut app = at_card(Seed::new(), trace);
    past_dwell(&mut app);
    queue_key(&mut app.rt, Key::Enter);
    queue_key(&mut app.rt, Key::Enter);
    app.rt.frame(0.0);
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1, "{trace}: answered once");
    assert_eq!(on_wire(&mut app, HOSTED, PROMPT), 1, "{trace}: the first prompt alone, no second from the box");
}

#[test]
fn two_enters_in_one_frame_answer_a_question_once_and_send_no_prompt() {
    two_enters_in_one_frame("claude-wire/question");
}

#[test]
fn two_enters_in_one_frame_answer_a_permission_once_and_send_no_prompt() {
    two_enters_in_one_frame("claude-wire/perm-bash");
}

#[test]
fn an_enter_400_ms_after_the_card_shows_answers_nothing_and_one_at_600_ms_answers() {
    let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
    // Scripts wait on `card-keys-armed` before answering, so the key must follow the lock's own `ready`.
    let armed = |app: &TestApp| (app.rt.find("card-keys").is_some(), app.rt.find("card-keys-armed").is_some());
    app.advance_clock(400);
    app.rt.frame(0.0);
    assert_eq!(armed(&app), (true, false), "inside the dwell the keys line is `card-keys`");
    enter(&mut app.rt);
    assert_eq!((on_wire(&mut app, HOSTED, ANSWER), on_wire(&mut app, HOSTED, PROMPT)), (0, 1), "inside the dwell");
    app.advance_clock(200);
    app.rt.frame(0.0);
    assert_eq!(armed(&app), (false, true), "past the dwell the keys line is `card-keys-armed`");
    enter(&mut app.rt);
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!((on_wire(&mut app, HOSTED, ANSWER), on_wire(&mut app, HOSTED, PROMPT)), (1, 1), "past it");
}

#[test]
fn a_press_on_a_permission_row_answers_with_its_option_and_leaves_the_box_focused() {
    let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
    click(&mut app.rt, "card-option-1");
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 0, "inside the dwell a press answers nothing");
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-0");
    assert_eq!(focused(&app.rt).as_deref(), Some("composer"), "the press kept the keys in the box");
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1);
    assert!(app.wire(HOSTED).contains("\"behavior\":\"allow\""), "the first row allows: {}", app.wire(HOSTED));
}

#[test]
fn a_card_answered_in_one_window_is_refused_in_the_other() {
    let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
    let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
    app.pump_with(&mut [&mut other], "the card in both windows", |_, o| o[0].find("card-option-0").is_some());
    crate::support::click(&mut other, "composer");
    frames(&mut [&mut app.rt, &mut other]);
    past_dwell(&mut app);
    other.frame(0.0);
    queue_key(&mut app.rt, Key::Enter);
    queue_key(&mut other, Key::Enter);
    press_queued(&mut other, "card-option-1");
    app.rt.frame(0.0);
    other.frame(0.0);
    frames(&mut [&mut app.rt, &mut other]);
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1, "one window's input, never both");
    assert_eq!(on_wire(&mut app, HOSTED, PROMPT), 1, "no prompt from either");
}

/// A press on `key` delivered without a frame, so it lands in the same frame as keys queued before it.
fn press_queued(rt: &mut Runtime<WindowShell>, key: &str) {
    let Some((x, y)) = rt.find(key) else { panic!("no {key}") };
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

/// Showing a card in another window, or bringing a window that shows it to the front, starts its dwell again for every
/// window: an Enter inside the new dwell answers nothing, one past it answers.
#[test]
fn a_card_shown_again_anywhere_restarts_its_dwell_in_every_window() {
    for again in ["another window shows it", "the window comes to the front"] {
        let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
        past_dwell(&mut app);
        let other = if again == "another window shows it" {
            let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
            app.pump_with(&mut [&mut other], "the card in the other window", |_, others| others[0].find("card-option-0").is_some());
            Some(other)
        } else {
            app.rt.window_focus(false);
            app.rt.window_focus(true);
            app.rt.frame(0.0);
            None
        };
        app.rt.frame(0.0);
        enter(&mut app.rt);
        assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 0, "{again}: the dwell started again");
        past_dwell(&mut app);
        enter(&mut app.rt);
        app.until_host(HOSTED, ccm_domain::SessionState::Idle);
        assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1, "{again}: past it, the Enter answers");
        drop(other);
    }
}

/// What `Replay::edit` gives the recorded question's first option: a description several lines long at any pane width.
const LONG_ABOUT: &str = "Keep scripts/fake-claude (128 KB) only as the recording tools' offline stand-in. Delete fake_claude_test.sh, \
     which tests it against the recorded wire fixtures, and point fidelity_test.sh at the lane's own copy so nothing else \
     moves. claude-tap keeps running the real claude in the lane, record keeps its end-to-end checks, and sdk-wire --check \
     keeps reading the stand-in's VERSION file without a change to the scripts.";

const DOGFOOD_QUESTION: &str = "Two pinned instructions conflict: `scripts/fake-claude` is on the delete list, but `claude-tap`, `record` and \
     `sdk-wire.sh` are on the keep list, and their test (`scripts/tests/fidelity_test.sh`) runs entirely on `fake-claude`. \
     claude-tap only lets it or the lane's real claude run; record's end-to-end checks drive it; sdk-wire --check reads its \
     VERSION. (Separately, I'll move the scenarios and sdk-wire.txt from crates/app/src/chat/testdata into \
     client/crates/ccm-core/tests/fixtures/claude-wire/ and point record/sdk-wire.sh there.) Which way for fake-claude?";
const DOGFOOD_SECOND: &str = "Delete fake-claude as listed. In the real checkout, claude-tap then runs only the real claude in the lane. \
     fidelity_test.sh keeps its sdk-wire checks against the recorded fixtures, and record drops the end-to-end checks that drove it.";

/// Reuse the same layout cache and renderer as the window widens with the second option highlighted.
#[test]
fn a_stepwise_resize_keeps_both_descriptions_in_their_rows() {
    let play = Replay::new("claude-wire/question")
        .edit("Tea or coffee?", DOGFOOD_QUESTION)
        .edit("Go with tea.", LONG_ABOUT)
        .edit("Go with coffee.", DOGFOOD_SECOND);
    let size = crate::support::NARROW;
    let mut app = playing_to_card(Seed::new().size(size).settings(|c| c.typography.font_size = 16), play);
    let mut painter = Painter::new();
    painter.settle(&mut app.rt, size, None);
    app.advance_clock(i64::try_from(ccm_domain::machines::request::ARRIVAL_DWELL_MS + 1).unwrap_or(i64::MAX));
    queue_key(&mut app.rt, Key::Down);
    let mut faults = Vec::new();
    for width in (700..=1200).step_by(50) {
        let size = (width as f32, size.1);
        let rt = &mut app.rt;
        rt.set_viewport(size, SCALE);
        painter.settle(rt, size, Some(&format!("chat-ink-stepwise-{width}")));
        assert_eq!(
            rt.state.session().chat().and_then(|c| c.lock.head()).map(|(_, s)| s.highlight),
            Some(1),
            "Down highlights the second option"
        );
        assert_eq!(rt.paint_keep_mismatches(), 0, "{size:?}: a kept paint differed");
        for (row, next) in [(card_option(0), card_option(1)), (card_option(1), CARD_OWN.to_owned())] {
            fills_its_row(rt, &row, size);
            let [x, y, w, h] = rect_in(rt, &row, "about");
            let [left, _, room, _] = rect_in(rt, &row, "words");
            let [_, top, _, height] = rect(rt, &row);
            if (x - left).abs() >= 0.5 || (w - room).abs() >= 0.5 {
                faults.push(format!("{width} pt {row}: description at {x} spans {w} pt, column at {left} spans {room} pt"));
            }
            if y + h > top + height || y + h > rect(rt, &next)[1] {
                faults.push(format!("{width} pt {row}: description ends at {}, row ends at {} above {next}", y + h, top + height));
            }
        }
    }
    assert!(
        faults.is_empty(),
        "Keep the root minimum width at zero so each description wraps at its allocated width.\n{}",
        faults.join("\n")
    );
}

/// Each row's texts take the room the row leaves them, never their own one-line width: a long description wraps inside
/// its row and the row is as tall as its lines, and a short one's column still reaches the row's padding, on the
/// question card (an option with a long description, one with a short one, the own answer) and the permission card.
#[test]
fn a_rows_texts_fill_its_room_and_a_long_description_wraps_inside_it() {
    for size in [crate::support::NARROW, ccm_ui::tokens::WINDOW] {
        let play = Replay::new("claude-wire/question").edit("Go with tea.", LONG_ABOUT);
        let mut app = playing_to_card(Seed::new().size(size), play);
        settle(&mut app.rt);
        for row in [card_option(0), card_option(1), CARD_OWN.to_owned()] {
            fills_its_row(&app.rt, &row, size);
        }
        let about = found(&app.rt, &card_option(0), "about");
        let line = about.text_style.map_or(0.0, |s| s.line_height);
        let words = rect_in(&app.rt, &card_option(0), "words");
        assert!(about.rect[3] >= 3.0 * line, "{size:?}: the long description wraps onto lines of {line} pt: {:?}", about.rect);
        assert!(about.rect[0] + about.rect[2] <= words[0] + words[2] + 0.5, "{size:?}: it stays inside its column: {:?}", about.rect);
        if let Some(path) = snap_path(&format!("chat-question-long-about-{}x{}", size.0, size.1)) {
            Painter::new().draw(&mut app.rt, size, Some(&path));
        }
    }
    let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
    settle(&mut app.rt);
    for row in [card_option(0), card_option(1)] {
        fills_its_row(&app.rt, &row, ccm_ui::tokens::WINDOW);
    }
}

/// `row`'s texts reach its right padding and the row is its texts' height and its own padding.
fn fills_its_row(rt: &Runtime<WindowShell>, row: &str, size: (f32, f32)) {
    let t = ccm_ui::tokens::theme(rt.state.session().config(), true);
    let [rx, _, rw, rh] = rect(rt, row);
    let [wx, _, ww, wh] = rect_in(rt, row, "words");
    let room = rx + rw - t.space.sm;
    assert!((wx + ww - room).abs() < 0.5, "{size:?} {row}: its texts end at {} and its room at {room}", wx + ww);
    assert!((rh - wh - 2.0 * t.space.xs).abs() < 1.0, "{size:?} {row}: {rh} pt tall around {wh} pt of texts");
}

/// The live element keyed `child` under `scope`.
fn found(rt: &Runtime<WindowShell>, scope: &str, child: &str) -> rune::ElementInfo {
    let all = rt.elements();
    let Some(outer) = all.iter().find(|e| e.key.as_deref() == Some(scope) && !e.exiting) else { panic!("no {scope:?}") };
    let inside = format!("{}/", outer.path);
    let hit = all.into_iter().find(|e| e.path.starts_with(&inside) && e.key.as_deref() == Some(child) && !e.exiting);
    hit.unwrap_or_else(|| panic!("no {child:?} under {scope:?}"))
}

/// Keep the renderer with its runtime so successive frames share the glyph atlas.
struct Painter {
    gpu: Gpu,
    renderer: Renderer,
}

impl Painter {
    fn new() -> Self {
        let _slot = gpu_slot::take();
        let gpu = Gpu::test_headless().unwrap_or_else(|| panic!("a picture needs a GPU adapter"));
        let renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        Self { gpu, renderer }
    }

    fn settle(&mut self, rt: &mut Runtime<WindowShell>, size: (f32, f32), name: Option<&str>) {
        settle_with(|dt| {
            let moving = rt.frame(dt);
            self.draw(rt, size, None);
            moving
        });
        if let Some(path) = name.and_then(snap_path) {
            self.draw(rt, size, Some(&path));
        }
    }

    fn draw(&mut self, rt: &mut Runtime<WindowShell>, (w, h): (f32, f32), path: Option<&std::path::Path>) {
        let _slot = gpu_slot::take();
        let gpu = &self.gpu;
        let (pw, ph) = ((w * SCALE) as u32, (h * SCALE) as u32);
        let target = Offscreen::new(&gpu.device, pw, ph);
        self.renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
        if let Some(path) = path {
            write_png(path, pw, ph, &target.read(&gpu.device)).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
        }
    }
}

/// An option's preview as Claude writes one: columns with an indent, a list marker and a rule, and no code fence.
const MOCKUP: &str = "New workspace in [ app v ]\n  +--------------------+\n  | REPOS              |\n  |   app-core     12m |\n  + Work in Personal   |\n\n    Other folder...    |\n---";

/// A mockup taller than half of either picture size, so its card scrolls.
pub(crate) fn tall_mockup() -> String {
    let rows = (1..=40).map(|n| format!("|   repo-{n:<4}      12m |\n"));
    format!("+----------------------+\n{}+----------------------+", rows.collect::<String>())
}

/// The recorded question with previews, its first option's made `mockup`.
pub(crate) fn mockup_question(mockup: &str) -> Replay {
    let recorded = r"```python\\ndef add(a, b):\\n    return a + b\\n```";
    Replay::new("claude-wire/requests-preview").edit(recorded, &mockup.replace('\n', r"\\n"))
}

/// What the highlighted option's preview draws: each text and the family it is set in.
fn preview_texts(app: &TestApp) -> Vec<(String, Option<String>)> {
    let shown = app.rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("card-preview/"));
    shown.filter_map(|e| Some((e.text?, e.text_style?.family))).collect()
}

#[test]
fn a_preview_draws_in_the_mono_font_and_without_a_fence_exactly_as_written() {
    let mut app = playing_to_card(Seed::new(), mockup_question(MOCKUP));
    let mockup = preview_texts(&app);
    crate::support::press(&mut app.rt, Key::Down, rune::Mods::default());
    settle(&mut app.rt);
    let fenced = preview_texts(&app);
    let [(code, mono)] = fenced.as_slice() else { panic!("the second option's fenced code alone: {fenced:?}") };
    assert!(code.starts_with("def add(") && !code.contains("```"), "a fence is Markdown's, not text: {code}");
    assert_eq!(mockup, [(MOCKUP.to_owned(), mono.clone())], "one text, its indents and columns kept, in the code's font");
}

#[test]
fn a_tall_preview_scrolls_with_its_card_alone_at_the_mono_line_height() {
    let mockup = tall_mockup();
    let mut app = playing_to_card(Seed::new(), mockup_question(&mockup));
    settle(&mut app.rt);
    let shown: Vec<_> = app.rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("chat-card/")).collect();
    let scrollers: Vec<_> = shown.iter().filter(|e| e.scroll_axes[1]).map(|e| e.path.as_str()).collect();
    assert_eq!(scrollers.len(), 1, "one scroller, the card's rows: {scrollers:?}");
    let Some(text) = shown.iter().find(|e| e.text.as_deref() == Some(mockup.as_str())) else { panic!("no mockup drawn") };
    let line_h = ccm_ui::tokens::theme(&Default::default(), true).font.t.mono_body.line_height;
    let lines = mockup.lines().count() as f32;
    assert!((text.rect[3] - lines * line_h).abs() < line_h, "{lines} lines of {line_h}: {:?}", text.rect);
}

/// The recorded question naming both of `MOCKS` in its text, beside a path no file is at.
pub(crate) fn question_naming_images() -> Replay {
    let [(a, _), (b, _)] = MOCKS;
    let asked = "Which way do you prefer to write a Python function that adds two numbers?";
    Replay::new("claude-wire/requests-preview").edit(asked, &format!("Which layout? Mockups: `{a}`, `{b}` and `shots/none.png`"))
}

/// Pumps until the waiting card's `n` thumbnails are read, decoded and drawn.
pub(crate) fn card_images(app: &mut TestApp, n: usize) {
    app.pump_until("the question's images", |rt| {
        rt.state.session().transcript_view().images.wait();
        (0..n).all(|i| {
            rt.elements().iter().any(|e| !e.exiting && e.path.ends_with(&format!("/chat-card/{ROWS}/question-images/image-{i}/#0")))
        })
    });
    settle(&mut app.rt);
}

/// The card's rows, under the card.
const ROWS: &str = "card-rows-scroll-area/card-rows";

#[test]
fn images_a_question_names_draw_over_its_options_and_open_whole_leaving_the_card_waiting() {
    let mut app = playing_to_card(with_question_images(Seed::new(), HOSTED), question_naming_images());
    card_images(&mut app, 2);
    past_dwell(&mut app);
    let rt = &mut app.rt;
    let (first, second) = (rect_in(rt, "question-images", "image-0"), rect_in(rt, "question-images", "image-1"));
    let tallest = INLINE_THUMB_MAX_H + 2.0;
    assert!(first[3] <= tallest + 0.5 && (second[3] - tallest).abs() < 0.5, "both within the small cap: {first:?} {second:?}");
    assert!((first[1] - second[1]).abs() < 0.5 && second[0] > first[0] + first[2], "side by side: {first:?} {second:?}");
    assert!(first[1] + first[3] <= rect(rt, "card-option-0")[1], "over the options");
    assert!(!rt.elements().iter().any(|e| e.path.contains("/question-images/image-2")), "a path no file is at draws nothing");

    type_text(rt, "neither");
    let (x, y) = (first[0] + first[2] / 2.0, first[1] + first[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
    let [.., w, h] = rect(rt, "lightbox-image");
    assert!(((w / h) - 1.6).abs() < 0.02, "the lightbox shows the 640×400 mockup whole: {w}×{h}");
    enter(rt);
    settle(rt);
    crate::support::escape(rt);
    settle(rt);
    assert!(rt.find("lightbox-image").is_none(), "Escape closes the picture");
    assert_eq!(focused(rt).as_deref(), Some("composer"), "and the box has the keys again");
    assert_eq!(super::box_text(rt), "neither", "its text kept");
    crate::support::press(rt, Key::Tab, crate::support::SHIFT);
    assert_eq!(focused(rt).as_deref(), Some("chat-card"), "Shift+Tab lands on the card, not on a picture in it");
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 0, "no key over the picture answered or stopped the question");
    assert!(app.rt.find("card-option-0").is_some(), "the card still waits");
}

#[test]
fn a_question_whose_images_cannot_be_read_draws_its_text_alone() {
    let mut app = playing_to_card(Seed::new(), question_naming_images());
    app.pump_until("the reads to fail", |rt| {
        let read = rt.state.session().data().pictures.values().flat_map(|m| m.values()).collect::<Vec<_>>();
        read.len() == 3 && read.iter().all(|p| matches!(p, ccm_ui::state::catalog::Picture::Missing(_)))
    });
    settle(&mut app.rt);
    assert!(app.rt.find("question-images").is_none(), "no empty strip and no broken picture");
}
