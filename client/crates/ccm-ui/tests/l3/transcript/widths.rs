//! A width change (a resize, the sidebar's drag) lays the rows holding a table out again at the new width, and only
//! them, without reading their sources again: the break opportunities, the runs around each table and each table's
//! narrowest width are kept from the first layout.

use super::{first_idle, idle_with, opened, reply, user};
use crate::support::settle;

/// A `cols`-column table of `rows` rows whose cells name paths, headed `<name> N`.
fn table(name: &str, cols: usize, rows: usize) -> String {
    let row = |f: &dyn Fn(usize) -> String| (0..cols).map(f).collect::<Vec<_>>().join(" | ");
    let head = row(&|c| format!("{name} {c}"));
    let rule = row(&|_| "---".to_owned());
    let line = |r: usize| {
        let cells = row(&|c| format!("cell `src/r{r}/c{c}.rs` text"));
        format!("| {cells} |")
    };
    let body: Vec<String> = (0..rows).map(line).collect();
    format!("| {head} |\n| {rule} |\n{}", body.join("\n"))
}

#[test]
fn a_width_change_lays_out_the_table_rows_again_without_reading_their_sources_again() {
    let mut turns = Vec::new();
    for i in 0..6 {
        turns.push(user(&format!("u{i}"), "Show me."));
        let says = format!("Some **prose** first.\n\n{}\n\nAnd:\n\n{}\n\nDone.", table(&format!("Wide{i}"), 9, 6), table("Small", 3, 2));
        turns.push(reply(&format!("a{i}"), &says));
    }
    // 1000 wide leaves the pane narrower than the reading column's own bound, so the window's width is the column's.
    let (_b, mut rt) = opened(idle_with(turns), first_idle(), (1000.0, 800.0));
    settle(&mut rt);
    let laid = rt.state.transcript_view().tables().count();
    assert_eq!(laid, 6, "each reply's source laid once");
    let built = rt.state.view_stats.rows_built();
    for w in [1060.0, 1000.0, 1040.0] {
        rt.set_viewport((w, 800.0), 2.0);
        settle(&mut rt);
    }
    assert_eq!(rt.state.transcript_view().tables().count(), laid, "no source was read again");
    assert_eq!(rt.state.view_stats.rows_built() - built, 3 * 6, "each width built the six table rows again, no prompt");
    assert_eq!(rt.paint_keep_mismatches(), 0);
}
