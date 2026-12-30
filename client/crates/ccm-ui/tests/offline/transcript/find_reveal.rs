//! What find shows: highlights on the very characters matched, in Markdown and inside a card; the tool-calls toggle
//! reaching into collapsed bodies, which open while the active match is in them; the reader's ▾ keeping one closed
//! until the active match leaves its row; the ruler's marks, thinned where rows crowd; and the active match scrolled
//! into view.

use ccm_ui::WindowShell;
use ccm_ui::state::transcript::{Part, RowKind};
use rune::Runtime;

use super::find::{ALPHAS, active_mark, alphas, count, find, marks, window};
use super::{long, viewport, wheel};
use crate::support::{click, cmd, cmd_shift, rect, reply, settle};

/// The Bash reply's uuid in `shapes/alphas`: its one call lists `alpha.txt` and `beta.txt`.
fn a2() -> String {
    reply(alphas(), 1)
}

/// Whether the card in turn `uuid`'s first block draws its result open.
fn result_open(rt: &Runtime<WindowShell>, uuid: &str) -> bool {
    let tv = rt.state.session().transcript_view();
    let row = tv.rows().iter().find(|r| r.key == format!("turn:{uuid}"));
    matches!(row.map(|r| &r.kind), Some(RowKind::Turn(tr)) if tr.is_open(Some(0), Part::Output))
}

/// A press on the card header labelled `label`.
fn press_header(rt: &mut Runtime<WindowShell>, label: &str) {
    let Some(e) = rt.elements().into_iter().find(|e| e.label.as_deref() == Some(label) && !e.exiting) else { panic!("no {label:?}") };
    let (x, y) = (e.visible[0] + e.visible[2] / 2.0, e.visible[1] + e.visible[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
    settle(rt);
}

#[test]
fn a_match_paints_the_characters_drawn_in_markdown_and_in_a_card() {
    let mut app = window(alphas());
    let (a1, a2) = (format!("turn:{}", reply(alphas(), 0)), a2());
    let rt = &mut app.rt;
    find(rt, "alpha in bold");
    assert_eq!(count(rt), (1, 1), "the reply's Markdown is searched as drawn, without its `**`");
    let painted: Vec<String> = marks(rt).into_iter().filter(|(p, _)| p.contains(&a1)).map(|(_, w)| w).collect();
    assert_eq!(painted.concat(), "alpha in bold", "the marks cover the drawn words: {painted:?}");
    find(rt, "");
    crate::support::type_text(rt, "**alpha");
    super::find::pause(rt);
    assert_eq!(count(rt), (1, 1), "the Markdown's own syntax is not text: only the prompt, which asked for it in plain text, says it");
    assert!(marks(rt).iter().all(|(p, _)| !p.contains(&a1)));
    click(rt, "find-bar-tools");
    crate::support::press(rt, rune::Key::Backspace, rune::Mods { cmd: true, ..rune::Mods::default() });
    crate::support::type_text(rt, "beta.txt");
    super::find::pause(rt);
    assert_eq!(count(rt), (1, 1), "the Bash result, with the tools toggle on");
    assert!(result_open(rt, &a2), "its result opens to show it");
    let Some((path, words)) = active_mark(rt) else { panic!("no active mark") };
    assert_eq!(words, "beta.txt");
    assert!(path.contains(&format!("turn:{a2}")) && path.contains("output-box"), "painted in the card's result: {path}");
}

#[test]
fn the_tools_toggle_reaches_into_collapsed_results_and_their_bodies_close_again_without_it() {
    let mut app = window(alphas());
    let a2 = a2();
    let rt = &mut app.rt;
    find(rt, "beta.txt");
    assert_eq!(count(rt), (0, 0), "a collapsed result is not searched without the toggle");
    click(rt, "find-bar-tools");
    assert_eq!(count(rt), (1, 1));
    assert!(result_open(rt, &a2));
    click(rt, "find-bar-tools");
    assert!(!result_open(rt, &a2), "off again, it closes");
    click(rt, "find-bar-tools");
    assert!(result_open(rt, &a2));
    crate::support::escape(rt);
    assert!(!result_open(rt, &a2), "closing the bar closes it");
}

/// With the tools toggle on, `alpha.txt` in the Bash result is the second-last match, the third prompt's the last.
#[test]
fn closing_a_body_find_opened_keeps_it_closed_until_the_active_match_leaves_its_row() {
    let mut app = window(alphas());
    let a2 = a2();
    let rt = &mut app.rt;
    find(rt, "alpha");
    click(rt, "find-bar-tools");
    assert_eq!(count(rt), (1, ALPHAS + 1));
    cmd_shift(rt, 'g');
    cmd_shift(rt, 'g');
    assert_eq!(count(rt).0, ALPHAS);
    assert!(result_open(rt, &a2), "the active match opens the result");
    press_header(rt, "Hide the Bash call");
    assert!(!result_open(rt, &a2), "the reader's ▾ closes it");
    assert_eq!(count(rt).0, ALPHAS, "the match stays active");
    rt.frame(0.0);
    assert!(!result_open(rt, &a2), "and it stays closed while the match is on its row");
    cmd(rt, 'g');
    assert_eq!(count(rt).0, ALPHAS + 1);
    assert!(!result_open(rt, &a2), "moved off, it shows the reader's choice");
    cmd_shift(rt, 'g');
    assert_eq!(count(rt).0, ALPHAS);
    assert!(result_open(rt, &a2), "back on its row, find opens it again");
}

#[test]
fn the_ruler_marks_rows_with_a_match_never_touching_and_a_press_goes_there() {
    let mut app = long();
    let rt = &mut app.rt;
    find(rt, "sum_two");
    let (_, n) = count(rt);
    assert!(n > 10, "{n}");
    let tv = rt.state.session().transcript_view();
    let rows: Vec<usize> = tv
        .rows()
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(&r.kind, RowKind::Turn(tr) if !tr.found.is_empty()))
        .map(|(i, _)| i)
        .collect();
    let ticks: Vec<[f32; 4]> =
        rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ruler-"))).map(|e| e.rect).collect();
    let marked: Vec<usize> = rt.state.session().transcript_view().ruler(rect(rt, "find-ruler")[3]).iter().map(|t| t.row).collect();
    assert_eq!(ticks.len(), marked.len(), "a mark drawn per tick placed");
    assert!(marked.iter().all(|r| rows.contains(r)) && marked.len() > 10, "marks stand for rows holding a match: {}", marked.len());
    let mut by_y = ticks.clone();
    by_y.sort_by(|a, b| a[1].total_cmp(&b[1]));
    assert!(by_y.windows(2).all(|w| w[0][1] + w[0][3] < w[1][1]), "crowded rows' marks thin out rather than touch");
    let [rx, ry, rw, rh] = rect(rt, "find-ruler");
    let [vx, vy, vw, vh] = viewport(rt);
    assert!((rx + rw - (vx + vw)).abs() < 1.0 && ry >= vy - 1.0 && ry + rh <= vy + vh + 1.0, "over the scroll's right edge");
    let (Some(&first), Some(&end)) = (marked.first(), marked.last()) else { panic!("marks") };
    let last = format!("ruler-{end}");
    let [_, ly, ..] = rect(rt, &last);
    let [_, fy, ..] = rect(rt, &format!("ruler-{first}"));
    assert!(ly > fy, "marks run down the strip in order");
    click(rt, &last);
    settle(rt);
    let (active, _) = count(rt);
    let hit = &rt.state.session().transcript_view().search().hits()[active - 1];
    assert_eq!(rt.state.session().transcript_view().rows()[end].turn, hit.turn, "the press makes that row's match active");
    let Some((_, words)) = active_mark(rt) else { panic!("the active match is mounted") };
    assert_eq!(words, "sum_two");
}

#[test]
fn stepping_scrolls_the_active_match_into_the_middle_of_the_transcript() {
    let mut app = long();
    let rt = &mut app.rt;
    find(rt, "sum_two");
    // From the middle of the session, where the transcript can scroll either way.
    let half = count(rt).1 / 2;
    click(rt, "find-bar-index");
    crate::support::type_text(rt, &half.to_string());
    crate::support::press(rt, rune::Key::Enter, rune::Mods::default());
    settle(rt);
    let [_, vy, _, vh] = viewport(rt);
    for _ in 0..3 {
        cmd(rt, 'g');
        settle(rt);
        let Some(mark) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-active")) else {
            panic!("active match not mounted")
        };
        let mid = mark.rect[1] + mark.rect[3] / 2.0;
        assert!((mid - (vy + vh / 2.0)).abs() < vh * 0.1, "centred: {mid} in {vy}..{}", vy + vh);
    }
}

#[test]
fn scrolling_with_the_bar_open_never_builds_the_view() {
    let mut app = long();
    let rt = &mut app.rt;
    find(rt, "sum_two");
    // From the middle, so the wheel never reaches an end, where the jump buttons would come and go.
    let half = count(rt).1 / 2;
    click(rt, "find-bar-index");
    crate::support::type_text(rt, &half.to_string());
    crate::support::press(rt, rune::Key::Enter, rune::Mods::default());
    settle(rt);
    let ticks =
        |rt: &Runtime<WindowShell>| rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ruler-"))).count();
    let shown = ticks(rt);
    let [x, y, w, h] = viewport(rt);
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(rt);
    app.quiet();
    let rt = &mut app.rt;
    let before = rt.state.session().view_stats.views();
    for step in [-600.0, 600.0] {
        for _ in 0..15 {
            wheel(rt, step);
        }
    }
    assert_eq!(rt.state.session().view_stats.views() - before, 0, "rows measured on the way leave the ruler and the view alone");
    assert_eq!(ticks(rt), shown, "the ruler stays up");
}

/// `torture-formatting`'s `seq 1 3000` scrolls in its 400-point box; a match near its end lands mid-transcript.
#[test]
fn a_match_in_a_scrolling_box_lands_in_the_middle() {
    let mut app = window("torture-formatting");
    let rt = &mut app.rt;
    find(rt, "2987");
    click(rt, "find-bar-tools");
    settle(rt);
    assert_eq!(count(rt), (1, 1));
    let [_, vy, _, vh] = viewport(rt);
    let Some(mark) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("find-active")) else { panic!("not mounted") };
    assert!(mark.visible[3] > 0.0, "the active match shows: {:?} in {vy}..{}", mark.rect, vy + vh);
    let mid = mark.rect[1] + mark.rect[3] / 2.0;
    assert!((mid - (vy + vh / 2.0)).abs() < vh * 0.1, "centred: {mid} in {vy}..{}", vy + vh);
}
