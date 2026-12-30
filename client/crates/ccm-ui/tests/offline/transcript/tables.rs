//! A table wider than the reading column scrolls sideways inside its row above a scroll bar shown at rest, never clipped
//! by the row: its last column comes into view with a sideways wheel. Over `torture-formatting`'s fourteen-column table.
//! Tables that fit, cells whose paths break, and a table laying out again at a wider window are drawn from their
//! Markdown in `ccm-ui/src/transcript/tests.rs`.

use super::opened;
use crate::support::{Seed, settle};

/// The on-screen width of the live text `needle` under `row`, and its whole laid-out width.
fn shown_w(rt: &rune::Runtime<ccm_ui::WindowShell>, row: &str, needle: &str) -> (f32, f32) {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains(row) && e.text.as_deref() == Some(needle))
        .map(|e| (e.visible[2], e.rect[2]))
        .fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a })
}

#[test]
fn a_table_wider_than_the_column_scrolls_sideways() {
    let mut app = opened(Seed::new(), "torture-formatting");
    let rt = &mut app.rt;
    let all = rt.elements();
    let Some(wide) = all.iter().find(|e| e.path.ends_with("table-scroll-scroll-area/table-scroll") && e.scroll_axes[0]).cloned() else {
        panic!("no table scrolls sideways")
    };
    let row = wide.path.split('/').find(|p| p.starts_with("turn:")).unwrap_or_default().to_owned();
    let to = row.clone();
    rt.update(move |_, tx| tx.scroll_key_to(to.clone(), ccm_ui::tokens::transcript::JUMP_TOP));
    settle(rt);
    let all = rt.elements();
    let Some(bounds) = all.iter().find(|e| e.key.as_deref() == Some(row.as_str())).map(|e| e.rect) else { panic!("the reply") };
    let Some(wide) = all.iter().find(|e| e.path.contains(&row) && e.path.ends_with("table-scroll-scroll-area/table-scroll")) else {
        panic!("its table")
    };
    let [x, y, w, h] = wide.rect;
    assert!(x >= bounds[0] - 0.5 && x + w <= bounds[0] + bounds[2] + 0.5, "the table's viewport stays inside its row");
    let bar = all.iter().find(|e| e.path.contains(&row) && e.path.ends_with("table-scroll-scroll-area/scroll-bar"));
    assert!(bar.is_some_and(|b| b.opacity > 0.0 && b.rect[1] >= y + h - 0.5), "the bar shows at rest under the table: {bar:?}");
    let (shown, whole) = shown_w(rt, &row, "Column 13");
    assert!(shown + 0.5 < whole, "the last column starts cut off: {shown} of {whole}");
    assert!(shown_w(rt, &row, "Column 0").0 > 0.0);
    for _ in 0..20 {
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.wheel_xy(x + w / 2.0, y + h / 2.0, -400.0, 0.0);
        settle(rt);
    }
    let (shown, whole) = shown_w(rt, &row, "Column 13");
    assert!((shown - whole).abs() < 0.5, "a sideways wheel brings the last column into view: {shown} of {whole}");
    let (first, first_whole) = shown_w(rt, &row, "Column 0");
    assert!(first + 0.5 < first_whole, "and takes the first out of it: {first} of {first_whole}");
    assert_eq!(rt.paint_keep_mismatches(), 0);
}
