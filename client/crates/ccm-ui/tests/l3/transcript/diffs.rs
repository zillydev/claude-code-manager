//! Every diff a card draws shows its own lines, all of them: reading up through a session's edits and shell changes in
//! Everything, each diff view in sight draws the card model's lines in order, a whole box holds every one, and no
//! diff borrows another's rows, not even one from the session open before.

use std::collections::HashMap;
use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};
use ccm_ui::State;
use ccm_ui::state::transcript::{RowKind, changes_key, diff_key};
use ccm_ui::transcript::cards::{Hunks, Input};
use rune::{Color, ElementInfo, Runtime};

use super::{open, opened, turn, user, viewport, wheel};
use crate::session_rows::ns;
use crate::support::{data, paints_in, runtime_with, settle, sid};

/// Each diff the open rows hold, by its view's key: the code lines it draws.
fn expected(rt: &Runtime<State>) -> HashMap<String, Vec<String>> {
    let lines = |h: &Hunks| h.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>();
    let mut out = HashMap::new();
    for row in rt.state.transcript_view().rows() {
        let RowKind::Turn(tr) = &row.kind else { continue };
        for (b, card) in &tr.cards {
            if let Input::Diff(d) = &card.input {
                out.insert(diff_key(&row.key, *b), lines(&d.hunks));
            }
            for (i, f) in card.changes.iter().flat_map(|c| c.files.iter().enumerate()) {
                out.insert(changes_key(&row.key, *b, i), lines(&f.hunks));
            }
        }
    }
    out
}

/// Checks every diff view in sight; how many it saw whole.
fn check(rt: &Runtime<State>, want: &HashMap<String, Vec<String>>) -> usize {
    let all: Vec<ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    let [_, top, _, h] = viewport(rt);
    let mut whole = 0;
    for frame in all.iter().filter(|e| e.visible[3] > 0.0) {
        let Some(key) = frame.key.as_deref().and_then(|k| k.strip_suffix("-box")) else { continue };
        let Some(lines) = want.get(key) else { continue };
        let mut drawn: Vec<&ElementInfo> =
            all.iter().filter(|e| e.key.as_deref() == Some("text") && e.path.contains(&format!("/{key}/"))).collect();
        drawn.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
        let texts: Vec<String> = drawn.iter().filter_map(|e| e.text.clone()).collect();
        let fits = |n: usize| lines.windows(n.max(1)).any(|w| w == texts.as_slice()) || texts.is_empty() && lines.is_empty();
        assert!(fits(texts.len()), "{key} draws {texts:?}, not a run of its own lines {lines:?}");
        let in_sight = frame.rect[1] >= top && frame.rect[1] + frame.rect[3] <= top + h;
        if in_sight {
            assert_eq!(&texts, lines, "{key} is in sight: every line draws");
            let bottom = frame.rect[1] + frame.rect[3];
            let cut: Vec<&String> = drawn.iter().filter(|e| e.rect[1] + e.rect[3] > bottom + 0.5).filter_map(|e| e.text.as_ref()).collect();
            assert!(cut.is_empty(), "{key}'s box {:?} cuts off {cut:?}", frame.rect);
            whole += 1;
        }
    }
    whole
}

fn at_top(rt: &Runtime<State>) -> bool {
    rt.state.transcript_view().scroll.at_top()
}

/// Reads session `n` of `cards` in Everything from its newest turn up to its first, checking the diffs at each stop.
fn read_up(n: u32, size: (f32, f32)) -> usize {
    let (_, mut rt) = opened(data("cards"), &ns(n), size);
    rt.update(|s, _| s.set_mode("everything"));
    crate::support::settle(&mut rt);
    let want = expected(&rt);
    let mut whole = check(&rt, &want);
    for _ in 0..400 {
        if at_top(&rt) {
            break;
        }
        let step = viewport(&rt)[3] * 0.4;
        wheel(&mut rt, step);
        whole += check(&rt, &want);
    }
    assert!(at_top(&rt), "reached the first turn");
    whole
}

#[test]
fn every_diff_in_a_claude_session_draws_its_own_lines_all_of_them() {
    assert!(read_up(0xe01, ccm_ui::tokens::WINDOW) >= 6, "the edits and the shell's changed files came into sight");
}

#[test]
fn every_diff_in_an_agy_session_draws_its_own_lines_all_of_them() {
    assert!(read_up(0xe02, (820.0, 560.0)) >= 5, "the five edits came into sight");
}

/// A prompt and a reply whose one Edit turns `word one` into `WORD ONE` in a three-line file.
fn edit(word: &str) -> Vec<Turn> {
    let (old, new) = (format!("{word} one"), format!("{} ONE", word.to_uppercase()));
    let input = format!(r#"{{"file_path":"/fake/{word}.txt","old_string":"{old}\n{word} two\n","new_string":"{new}\n{word} two\n"}}"#);
    let result = ToolResult::text(format!("t-{word}"), "updated", false);
    let call =
        Block::ToolCall { id: format!("t-{word}"), name: "Edit".into(), input_json: input, summary: String::new(), result: Some(result) };
    vec![
        user(&format!("{word}-u"), "edit it"),
        turn(&format!("{word}-a"), TurnKind::Assistant { model: None, effort: None, blocks: vec![call] }),
    ]
}

#[test]
fn a_diff_in_the_next_session_draws_its_own_lines_not_the_last_sessions() {
    let mut d = data("idle");
    for (n, word) in [(0, "alpha"), (1, "beta")] {
        let Some(t) = d.transcripts.get_mut(&sid(ccm_core::fake::SESSION_IDS[n])) else { panic!("no idle session {n}") };
        t.turns = edit(word);
    }
    let (_, mut rt) = opened(d, ccm_core::fake::SESSION_IDS[0], ccm_ui::tokens::WINDOW);
    rt.update(|s, _| s.set_mode("everything"));
    settle(&mut rt);
    assert_eq!(check(&rt, &expected(&rt)), 1, "alpha's edit drew whole");
    open(&mut rt, ccm_core::fake::SESSION_IDS[1]);
    let want = expected(&rt);
    assert!(want.values().any(|l| l.iter().any(|t| t == "BETA ONE")), "beta's session is open: {want:?}");
    assert_eq!(check(&rt, &want), 1, "beta's edit drew whole, with its own lines");
}

/// rune-kit's `tint`: `t` of the way from `a` toward `b` in OKLab (`rune-kit/src/tokens/palette.rs`).
fn tint(a: Color, b: Color, t: f32) -> Color {
    let (a, b) = (a.to_oklab(), b.to_oklab());
    Color::from_oklab(std::array::from_fn(|i| if i == 3 { 1.0 } else { a[i] + (b[i] - a[i]) * t }))
}

/// rune-kit's `DiffView` line wash: 13 % of the hue dark, 10 % light (`rune-kit/src/diff/view/look.rs`).
const LINE_WASH: (f32, f32) = (0.13, 0.1);

#[test]
fn a_diffs_lines_are_washed_with_the_palettes_marker_colours_in_both_themes() {
    for dark in [true, false] {
        let mut d = data("idle");
        d.settings.theme = if dark { "github-dark" } else { "light" }.to_owned();
        let Some(t) = d.transcripts.get_mut(&sid(ccm_core::fake::SESSION_IDS[0])) else { panic!("no idle session") };
        t.turns = edit("alpha");
        let mut rt = runtime_with(Arc::new(FakeBackend::from_data(d)), ccm_ui::tokens::WINDOW, dark);
        open(&mut rt, ccm_core::fake::SESSION_IDS[0]);
        rt.update(|s, _| s.set_mode("everything"));
        settle(&mut rt);
        let p = ccm_ui::tokens::palette(dark);
        let boxed = format!("{}-box", diff_key("turn:alpha-a", 0));
        let wash = if dark { LINE_WASH.0 } else { LINE_WASH.1 };
        for (side, hue) in [("added", p.assistant), ("deleted", p.danger)] {
            let want = tint(p.tool_body, hue, wash);
            assert!(paints_in(&rt, &boxed, want), "dark {dark}: the {side} line is filled {}", want.hex());
            assert!(paints_in(&rt, &boxed, hue), "dark {dark}: the {side} bar is the marker colour {}", hue.hex());
        }
    }
}
