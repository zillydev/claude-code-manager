//! A width change (a resize, the sidebar's drag) lays the rows holding a table out again at the new width, and only
//! them, without reading their sources again: the break opportunities, the runs around each table and each table's
//! narrowest width are kept from the first layout. Over `torture-formatting`'s reply of wide tables, whose prompt
//! quotes the whole Markdown and is clamped at a height its width decides.

use super::opened;
use crate::support::{Seed, settle};

#[test]
fn a_width_change_lays_out_the_table_rows_again_without_reading_their_sources_again() {
    // 1000 wide leaves the pane narrower than the reading column's own bound, so the window's width is the column's.
    let mut app = opened(Seed::new().size((1000.0, 800.0)), "torture-formatting");
    let rt = &mut app.rt;
    settle(rt);
    let laid = rt.state.session().transcript_view().tables().count();
    assert!(laid >= 1, "the table reply's source laid once");
    let mut built = Vec::new();
    for w in [1060.0, 1000.0, 1040.0] {
        let before = rt.state.session().view_stats.rows_built();
        rt.set_viewport((w, 800.0), 2.0);
        settle(rt);
        built.push(rt.state.session().view_stats.rows_built() - before);
    }
    assert_eq!(rt.state.session().transcript_view().tables().count(), laid, "no source was read again");
    assert!(built[0] >= laid && built.iter().all(|b| *b == built[0]), "each width built the same rows again: {built:?}");
    let rows = rt.state.session().transcript_view().rows().len() as u64;
    assert!(built[0] < rows, "and only the rows its width moves, not all {rows}: {built:?}");
    assert_eq!(rt.paint_keep_mismatches(), 0);
}
