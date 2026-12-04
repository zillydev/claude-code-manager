//! A table wider than the reading column scrolls sideways inside its row above a scroll bar shown at rest, never clipped
//! by the row: its last column comes into view with a sideways wheel. One that fits fills the column and does not
//! scroll, and a cell's long path breaks rather than widening its column past the column.

use rune::{Key, KeyEvent, Mods, clipboard};

use super::{FRAME, first_idle, idle_with, opened, reply, user};
use crate::support::settle;

/// A Markdown table of `cols` columns headed `<name> N` and two rows.
fn table(name: &str, cols: usize) -> String {
    let row = |f: &dyn Fn(usize) -> String| (0..cols).map(f).collect::<Vec<_>>().join(" | ");
    let head = row(&|c| format!("{name} {c}"));
    let rule = row(&|_| "---".to_owned());
    let line = |r: usize| {
        let cells = row(&|c| format!("r{r}c{c}"));
        format!("| {cells} |")
    };
    let body = (0..2).map(line).collect::<Vec<_>>().join("\n");
    format!("| {head} |\n| {rule} |\n{body}")
}

/// The on-screen width of the live text `needle` under row `turn:a1`.
fn shown_w(rt: &rune::Runtime<ccm_ui::State>, needle: &str) -> f32 {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.contains("turn:a1") && e.text.as_deref() == Some(needle))
        .map(|e| e.visible[2])
        .fold(0.0, f32::max)
}

#[test]
fn a_table_wider_than_the_column_scrolls_sideways_and_one_that_fits_does_not() {
    let turns = vec![user("u1", "Tables."), reply("a1", &format!("{}\n\nAnd a small one:\n\n{}", table("Column", 24), table("Small", 2)))];
    let (_backend, mut rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    let all = rt.elements();
    let Some(row) = all.iter().find(|e| e.key.as_deref() == Some("turn:a1")).map(|e| e.rect) else { panic!("the reply") };
    // The wide table runs on its own in a viewport whose scroll area holds a bar; the small one, after it, fills the
    // column in rune-kit's own sideways viewport, which has nothing to scroll.
    let scroll = |table: &str| all.iter().find(|e| e.path.contains("turn:a1") && e.path.ends_with(table) && e.scroll_axes[0]);
    let (Some(wide), Some(small)) = (scroll("run-0/table-scroll-scroll-area/table-scroll"), scroll("run-2/#0/b0/scroll")) else {
        panic!("both tables scroll sideways, only the wide one under a bar: {:?}", all.iter().map(|e| &e.path).collect::<Vec<_>>())
    };
    let [x, y, w, h] = wide.rect;
    assert!(x >= row[0] - 0.5 && x + w <= row[0] + row[2] + 0.5, "the table's viewport stays inside its row");
    assert!((small.rect[2] - w).abs() <= 0.5, "the small table fills the column too");
    let bar = all.iter().find(|e| e.path.ends_with("run-0/table-scroll-scroll-area/scroll-bar"));
    assert!(bar.is_some_and(|b| b.opacity > 0.0 && b.rect[1] >= y + h - 0.5), "the bar shows at rest under the table: {bar:?}");
    assert!(shown_w(&rt, "Small 1") > 0.0);
    assert_eq!(shown_w(&rt, "Column 23"), 0.0, "the last column starts out of view");
    assert!(shown_w(&rt, "Column 0") > 0.0);

    for _ in 0..20 {
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.wheel_xy(x + w / 2.0, y + h / 2.0, -400.0, 0.0);
        settle(&mut rt);
    }
    assert!(shown_w(&rt, "Column 23") > 0.0, "a sideways wheel brings the last column into view");
    assert_eq!(shown_w(&rt, "Column 0"), 0.0, "and takes the first out of it");
    assert_eq!(rt.paint_keep_mismatches(), 0);
}

#[test]
fn a_cells_long_path_breaks_so_its_table_fits_the_column() {
    let path = format!("/fake/code/{}/file_0.rs", "deeply/nested/directory/".repeat(3));
    let src = format!(
        "| Sentence | Path | Code | Note |\n|---|---|---|---|\n| a sentence long enough to wrap in its column | {path} | `code_span_that_does_not_break` | short |\n"
    );
    let turns = vec![user("u1", "Paths."), reply("a1", &src)];
    let (_backend, rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    let all = rt.elements();
    let Some(row) = all.iter().find(|e| e.key.as_deref() == Some("turn:a1")).map(|e| e.rect) else { panic!("the reply") };
    assert!(!all.iter().any(|e| e.path.contains("turn:a1") && e.path.contains("table-scroll")), "a table that fits is not split out");
    let cells: Vec<_> = all.iter().filter(|e| e.path.contains("turn:a1") && e.role == "cell").collect();
    assert_eq!(cells.len(), 4, "{:?}", all.iter().map(|e| &e.path).collect::<Vec<_>>());
    for c in &cells {
        assert!(c.rect[0] + c.rect[2] <= row[0] + row[2] + 0.5, "every column shows in the row: {:?} past {row:?}", c.rect);
    }
    let w = |key: &str| cells.iter().find(|c| c.path.ends_with(key)).map_or(0.0, |c| c.rect[2]);
    assert!(w("/c0") >= 160.0, "the sentence's column keeps room for several words a line: {}", w("/c0"));
}

#[test]
fn copying_a_broken_path_gives_it_back_whole() {
    let path = format!("/fake/code/{}/file_0.rs", "deeply/nested/directory/".repeat(3));
    let src = format!("Paths below.\n\n| Path |\n|---|\n| {path} |\n");
    let (_backend, mut rt) = opened(idle_with(vec![user("u1", "Paths."), reply("a1", &src)]), first_idle(), ccm_ui::tokens::WINDOW);
    let board = clipboard::memory();
    rt.use_clipboard(&board);
    let rect = |says: &str| {
        let found = rt.elements().into_iter().filter(|e| !e.exiting).find(|e| e.text.as_deref().is_some_and(|t| t.contains(says)));
        found.map(|e| e.rect).unwrap_or_else(|| panic!("nothing says {says:?}"))
    };
    let ([x0, y0, _, h0], [x1, y1, w1, h1]) = (rect("Paths below"), rect("file_0.rs"));
    let (from, to) = ((x0 + 1.0, y0 + h0 / 2.0), (x1 + w1 - 1.0, y1 + h1 - 2.0));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(FRAME);
    rt.pointer_move(to.0, to.1);
    rt.frame(FRAME);
    rt.pointer_up(to.0, to.1);
    rt.frame(FRAME);
    assert!(rt.selected_text().unwrap_or_default().contains('\u{200b}'), "the cell draws its path with breaks");
    rt.key(KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(FRAME);
    let copied = board.text().map(|t| t.to_string()).unwrap_or_default();
    assert!(copied.contains(&path), "{path:?} missing from {copied:?}");
}

#[test]
fn a_table_lays_out_again_when_the_window_widens() {
    let turns = vec![user("u1", "Tables."), reply("a1", &format!("Above.\n\n{}", table("Column", 9)))];
    let (_backend, mut rt) = opened(idle_with(turns), first_idle(), (820.0, 560.0));
    let split =
        |rt: &rune::Runtime<ccm_ui::State>| rt.elements().iter().any(|e| e.path.contains("turn:a1") && e.path.ends_with("table-scroll"));
    assert!(split(&rt), "nine columns are wider than an 820 window's column");
    rt.set_viewport(ccm_ui::tokens::WINDOW, 2.0);
    settle(&mut rt);
    assert!(!split(&rt), "and fit a 1280 window's, so its row builds again at the new width");
}
