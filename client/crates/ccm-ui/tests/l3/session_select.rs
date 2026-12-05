//! Picking rows with the real modifiers (⌘-click toggles, ⇧-click picks a range), the pick as an Escape layer and a
//! filter dropping what it hides, the footer counting the list or the pick, and the footer's delete: a confirm that
//! says where each CLI's sessions go, then `Command::Delete` and the report of what was refused.

use std::sync::Arc;

use ccm_core::fake::SESSION_IDS;
use ccm_core::{Command, FakeBackend};
use ccm_domain::SessionId;

use ccm_ui::tokens::palette;

use crate::session_filters::pick_provider;
use crate::session_rows::ns;
use crate::support::{CMD, SHIFT, TALL, click, click_with, elements, escape, paints_in, reveal, runtime, runtime_with, sent, settle, sid};

fn row(id: &str) -> String {
    format!("session:{id}")
}

fn picked(rt: &rune::Runtime<ccm_ui::State>) -> Vec<String> {
    rt.state.selection().iter().map(ToString::to_string).collect()
}

fn ids(raw: &[String]) -> Vec<String> {
    let mut out = raw.to_vec();
    out.sort();
    out
}

#[test]
fn cmd_click_toggles_a_row_in_the_pick_and_the_first_also_picks_the_open_session() {
    let mut rt = runtime("idle");
    click(&mut rt, &row(SESSION_IDS[0]));
    click_with(&mut rt, &row(SESSION_IDS[1]), CMD);
    assert_eq!(picked(&rt), ids(&[SESSION_IDS[0].into(), SESSION_IDS[1].into()]), "as Finder does");
    assert_eq!(rt.state.active_id(), Some(&sid(SESSION_IDS[0])), "⌘-click opens nothing");
    let tree = elements(&rt);
    assert_eq!(tree.text("bulk-count"), Some("2 selected"));
    assert_eq!(tree.label_in(&row(SESSION_IDS[1]), "picked"), Some("picked"), "a check takes the dot's place");
    click_with(&mut rt, &row(SESSION_IDS[1]), CMD);
    assert_eq!(picked(&rt), [SESSION_IDS[0]]);
    click_with(&mut rt, &row(SESSION_IDS[2]), CMD);
    assert_eq!(picked(&rt).len(), 2);
    click(&mut rt, &row(SESSION_IDS[2]));
    assert!(picked(&rt).is_empty(), "a plain click opens the row and drops the pick");
    assert_eq!(rt.state.active_id(), Some(&sid(SESSION_IDS[2])));
    let tree = elements(&rt);
    assert!(!tree.has("bulk-bar"));
    let total = rt.state.rows().len();
    assert_eq!(tree.text_in("list-footer", "count"), Some(format!("{total}/{total} sessions").as_str()), "the footer counts again");
}

#[test]
fn shift_click_picks_the_range_from_the_open_session_or_the_last_pick() {
    let mut rt = runtime_with(Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox"))), TALL, true);
    click(&mut rt, &row(&ns(0x108)));
    click_with(&mut rt, &row(&ns(0x106)), SHIFT);
    assert_eq!(picked(&rt), ids(&[ns(0x106), ns(0x107), ns(0x108)]));
    click_with(&mut rt, &row(&ns(0x10b)), CMD);
    click_with(&mut rt, &row(&ns(0x10c)), SHIFT);
    assert_eq!(picked(&rt), ids(&[ns(0x106), ns(0x107), ns(0x108), ns(0x10b), ns(0x10c)]));
    escape(&mut rt);
    assert!(picked(&rt).is_empty(), "the pick is an Escape layer");
    assert_eq!(rt.state.active_id(), Some(&sid(&ns(0x108))), "and Escape leaves the open session open");
}

#[test]
fn clear_drops_the_pick_and_a_filter_drops_the_picked_rows_it_hides() {
    let mut rt = runtime("inbox");
    for n in [0x104, 0x108] {
        reveal(&mut rt, &row(&ns(n)));
        click_with(&mut rt, &row(&ns(n)), CMD);
    }
    pick_provider(&mut rt, "Antigravity (agy)");
    assert_eq!(picked(&rt), [ns(0x108)], "the Claude session left with its row");
    click(&mut rt, "bulk-clear");
    assert!(picked(&rt).is_empty());
}

#[test]
fn bulk_delete_confirms_where_each_cli_goes_then_deletes_and_reports_what_was_refused() {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    // Tall enough that every row, the running one at the bottom too, is on screen to click.
    let mut rt = runtime_with(Arc::clone(&backend), TALL, true);
    for n in [0x104, 0x108, 0x101] {
        click_with(&mut rt, &row(&ns(n)), CMD);
    }
    click(&mut rt, "bulk-delete");
    let tree = elements(&rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 3 sessions?"));
    assert!(tree.has("delete-trash") && tree.has("delete-permanent"), "Claude's go to the Trash, Agy's for good");
    assert!(tree.has(&format!("deleting:{}", ns(0x108))));
    escape(&mut rt);
    assert!(!elements(&rt).has("delete-dialog"), "Escape closes the confirm");
    assert_eq!(picked(&rt).len(), 3, "and keeps the pick beneath it");
    click(&mut rt, "bulk-delete");
    click(&mut rt, "delete-confirm");
    let deletes = sent(&backend, |c| match c {
        Command::Delete { sessions } => Some(sessions),
        _ => None,
    });
    let asked: Vec<SessionId> = ids(&[ns(0x101), ns(0x104), ns(0x108)]).iter().map(|id| sid(id)).collect();
    assert_eq!(deletes, [asked]);
    rt.frame(0.0);
    let tree = elements(&rt);
    let report = tree.texts_under("delete-report");
    assert_eq!(report.first(), Some(&"Deleted 2 sessions."));
    assert!(report.iter().any(|l| l.starts_with("Not deleted: Fix the flaky login test (")), "{report:?}");
    let rows = tree.session_rows();
    assert!(!rows.contains(&ns(0x104)) && !rows.contains(&ns(0x108)) && rows.contains(&ns(0x101)));
    assert!(picked(&rt).is_empty());
    // The report slides in as the confirm leaves; a hand reaches its ✕ once it rests.
    settle(&mut rt);
    click(&mut rt, "delete-report-dismiss");
    assert!(!elements(&rt).has("delete-report"));
}

#[test]
fn a_claude_only_delete_says_nothing_of_permanent_deletion() {
    let mut rt = runtime("idle");
    click_with(&mut rt, &row(SESSION_IDS[0]), CMD);
    click(&mut rt, "bulk-delete");
    let tree = elements(&rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 1 session?"));
    assert!(tree.has("delete-trash") && !tree.has("delete-permanent"));
    click(&mut rt, "delete-cancel");
    assert!(!elements(&rt).has("delete-dialog") && picked(&rt).len() == 1);
}

#[test]
fn a_picked_row_keeps_its_faint_accent_tint_under_the_pointer() {
    let mut rt = runtime("idle");
    click(&mut rt, &row(SESSION_IDS[0]));
    click_with(&mut rt, &row(SESSION_IDS[1]), CMD);
    let p = palette(true);
    let (w, h) = ccm_ui::tokens::WINDOW;
    rt.pointer_move(w - 1.0, h - 1.0);
    settle(&mut rt);
    let picked = row(SESSION_IDS[1]);
    assert!(paints_in(&rt, &picked, p.picked) && !paints_in(&rt, &picked, p.selection), "fainter than the open row's");
    assert!(paints_in(&rt, &row(SESSION_IDS[0]), p.selection), "the open row, picked too, keeps the open tint");
    let Some((x, y)) = rt.find(&picked) else { panic!("no row") };
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(paints_in(&rt, &picked, p.picked), "the picked row under the pointer");
    assert!(!paints_in(&rt, &picked, p.hover), "never the plain hover, which reads as unpicked");
}
