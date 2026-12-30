//! A settled reply's context footer in the window: each reply of `turn-context` draws its window and its move since the
//! last reply drawn with one, a reply with no usage draws none, ⌘C leaves the footers out, and a delta that settles the
//! last reply's usage redraws its footer.

use ccm_domain::backend::transcript::{TranscriptDelta, TurnKind};
use ccm_ui::state::WindowEvent;
use rune::{Key, KeyEvent, Mods, clipboard};

use super::{FRAME, opened};
use crate::support::{Seed, TestApp, settle};
use crate::test_app::reply_timestamps::{self, with_reply_timestamps};
use crate::test_app::tool_tokens::{self, with_tool_tokens};
use crate::test_app::turn_context::{NAME, REPLIES, uuid, with_turn_context};

fn app() -> TestApp {
    opened(with_turn_context(Seed::new()), NAME)
}

/// The footer reply `line`'s row draws, if any.
fn footer(rt: &rune::Runtime<ccm_ui::WindowShell>, line: u32) -> Option<String> {
    let row = format!("turn:{}", uuid(line));
    let drawn = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&row) && e.path.ends_with("context-tokens"));
    drawn.filter_map(|e| e.text).next()
}

fn text_rect(rt: &rune::Runtime<ccm_ui::WindowShell>, says: &str) -> [f32; 4] {
    let found = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("/blocks/"))
        .find(|e| e.text.as_deref().is_some_and(|t| t.contains(says)));
    found.map(|e| e.rect).unwrap_or_else(|| panic!("nothing says {says:?}"))
}

#[test]
fn each_settled_reply_draws_its_window_and_its_move() {
    let app = app();
    for (line, says) in REPLIES {
        assert_eq!(footer(&app.rt, line).as_deref(), says, "the reply at line {line}");
    }
}

#[test]
fn a_copy_across_replies_leaves_the_footers_out() {
    let mut app = app();
    let rt = &mut app.rt;
    let board = clipboard::memory();
    rt.use_clipboard(&board);
    let [x0, y0, _, h0] = text_rect(rt, "Yes — Agy sums");
    let [x1, y1, w1, h1] = text_rect(rt, "Trimmed:");
    let (from, to) = ((x0 + 1.0, y0 + h0 / 2.0), (x1 + w1 - 1.0, y1 + h1 / 2.0));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(FRAME);
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(FRAME);
    let copied = board.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(copied.contains("Yes — Agy sums") && copied.contains("Now trim the footer copy."), "the drag spans the replies: {copied:?}");
    for footer in ["148k context", "(+6k)", "15k context"] {
        assert!(!copied.contains(footer), "{footer:?} is a label, not copied: {copied:?}");
    }
}

/// The file's last reply settles its usage in a later delta than its text (Agy's planner step finishing): the footer
/// redraws with the new figure and its move.
#[test]
fn a_delta_settling_the_last_replys_usage_redraws_its_footer() {
    let mut app = app();
    let rt = &mut app.rt;
    let (at, mut last) = {
        let turns = rt.state.session().transcript_view().turns();
        let at = turns.len() - 1;
        (at, turns[at].clone())
    };
    let TurnKind::Assistant { context_tokens, .. } = &mut last.kind else { panic!("the last turn is a reply") };
    *context_tokens = Some(40_100);
    let view = rt.state.session().transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let delta = TranscriptDelta { from: u32::try_from(at).unwrap_or(u32::MAX), turns: vec![last], ..TranscriptDelta::default() };
    let (key, shared) = (rt.state.key().clone(), std::sync::Arc::clone(rt.state.shared()));
    shared.deliver(&key, WindowEvent::TranscriptDelta { view, delta });
    settle(rt);
    let (line, _) = REPLIES[REPLIES.len() - 1];
    assert_eq!(footer(rt, line).as_deref(), Some("40k context (\u{2212}108k)"));
}

#[test]
fn settled_tool_calls_show_inline_context_token_chips_before_right_aligned_changes() {
    let app = opened(with_tool_tokens(Seed::new()), tool_tokens::NAME);
    let elements = app.rt.elements();
    let tokens: Vec<String> =
        elements.iter().filter(|e| !e.exiting && e.path.ends_with("tool-tokens")).filter_map(|e| e.text.clone()).collect();
    assert_eq!(tokens.len(), 8, "every settled call draws its chip: {tokens:?}");
    assert_eq!(tokens[0], "+420");
    assert_eq!(tokens[1], "+4.2k");
    assert!(tokens[2].starts_with('~') && tokens[3].starts_with('~'), "parallel split is ~: {:?}", &tokens[2..4]);
    assert_eq!(tokens[4], "+14.8k");
    assert_eq!(tokens[5], "+28.4k");
    assert_eq!(tokens[6], "+2.1k");
    assert!(tokens[7].starts_with('~'), "unfollowed settled call falls back to ~ estimate: {:?}", tokens[7]);
    let changes = elements.iter().find(|e| !e.exiting && e.path.ends_with("changes")).expect("changes badge");
    let chip = elements
        .iter()
        .find(|e| !e.exiting && e.path.ends_with("tool-tokens-chip") && (e.rect[1] - changes.rect[1]).abs() < 8.0)
        .expect("token chip on same card header as changes");
    assert!(chip.rect[0] + chip.rect[2] < changes.rect[0], "inline token chip sits left of right-aligned changes");
}

#[test]
fn multi_message_reply_shows_in_turn_timestamps_by_rule_1_and_skips_them_on_copy() {
    let mut app = opened(with_reply_timestamps(Seed::new()), reply_timestamps::NAME);
    let stamps = |rt: &rune::Runtime<ccm_ui::WindowShell>| -> Vec<String> {
        rt.elements().into_iter().filter(|e| !e.exiting && e.path.ends_with("block-time")).filter_map(|e| e.text).collect()
    };
    assert_eq!(
        stamps(&app.rt),
        ["10:00 AM", "10:02 AM", "10:05 AM"],
        "Step 1 uses head; Step 2 (text, same min), Step 4 (tool, new min) and Step 5 (text, new min) show timestamps; Step 3 (tool, same min) does not"
    );

    // Copying across the reply excludes the unselectable in-turn timestamps.
    let rt = &mut app.rt;
    let board = clipboard::memory();
    rt.use_clipboard(&board);
    let [x0, y0, _, h0] = text_rect(rt, "Step 1: Let me check");
    let [x1, y1, w1, h1] = text_rect(rt, "Step 5: All tests pass");
    let (from, to) = ((x0 + 1.0, y0 + h0 / 2.0), (x1 + w1 - 1.0, y1 + h1 / 2.0));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(FRAME);
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(FRAME);
    let copied = board.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(copied.contains("Step 1:") && copied.contains("Step 5:"), "copied reply span: {copied:?}");
    for stamp in ["10:00 AM", "10:02 AM", "10:05 AM"] {
        assert!(!copied.contains(stamp), "{stamp:?} is a label, not copied: {copied:?}");
    }

    // In Conversation mode (tool calls hidden), subsequent text messages still receive their timestamps.
    rt.update(|s, _| s.session_mut().set_mode("conversation"));
    settle(rt);
    assert_eq!(stamps(rt), ["10:00 AM", "10:05 AM"]);
}
