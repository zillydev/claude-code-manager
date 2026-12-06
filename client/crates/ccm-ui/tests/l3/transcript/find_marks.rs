//! Highlights on every piece find counts, past the one its active match opens: a collapsed `∴` line's first line, and a
//! reply whose wide table is split out to scroll on its own. The pieces no captured session holds (an answered
//! question's bubble, a peer message's preview, a system line) are drawn from their blocks in `ccm-ui/src/transcript`.

use super::find::{active_mark, count, find, marks, window};
use crate::support::{cmd, settle};

#[test]
fn a_collapsed_reasoning_line_paints_a_match_on_its_first_line() {
    let mut app = window("claude-reasoning");
    let rt = &mut app.rt;
    find(rt, "riddle");
    assert!(count(rt).1 >= 1, "the summarized thinking holds it");
    let collapsed: Vec<String> = marks(rt).into_iter().filter(|(p, _)| p.contains("summary")).map(|(_, w)| w).collect();
    assert_eq!(collapsed, ["riddle"], "the thinking stays shut, its match painted on the line it shows");
}

/// `torture-formatting`'s fourteen-column table splits out of its reply's text to scroll on its own.
#[test]
fn a_split_out_wide_tables_matches_land_on_their_own_run() {
    let mut app = window("torture-formatting");
    let rt = &mut app.rt;
    find(rt, "value 1 with some width");
    let (_, n) = count(rt);
    assert!(n >= 2, "the prompt that asked for the table, and the table");
    for _ in 0..n {
        if active_mark(rt).is_some_and(|(p, _)| p.contains("table-scroll")) {
            return;
        }
        cmd(rt, 'g');
        settle(rt);
    }
    panic!("no match lands in the split-out table: {:?}", marks(rt));
}
