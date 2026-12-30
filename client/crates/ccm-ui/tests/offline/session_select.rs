//! Picking rows with the real modifiers (⌘-click toggles, ⇧-click picks a range), the pick as an Escape layer and a
//! filter dropping what it hides, the footer counting the list or the pick, and the footer's delete: a confirm that
//! says where each CLI's sessions go, then `Command::Delete` and the report of what was refused.

use ccm_ui::tokens::palette;
use rune::Runtime;

use crate::session_filters::pick_provider;
use crate::support::{CMD, SHIFT, TALL, TestApp, busy, click, click_with, elements, escape, inbox, paints_in, reveal, settle};

fn picked(rt: &rune::Runtime<ccm_ui::WindowShell>) -> Vec<String> {
    rt.state.session().selection().iter().map(ToString::to_string).collect()
}

/// Fixture `names`' ids, sorted as the pick lists them.
fn ids(app: &TestApp, names: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = names.iter().map(|n| app.id(n).to_owned()).collect();
    out.sort();
    out
}

#[test]
fn cmd_click_toggles_a_row_in_the_pick_and_the_first_also_picks_the_open_session() {
    let mut app = TestApp::read_only();
    let (a, b, c) = (app.row("inbox/login"), app.row("inbox/dark"), app.row("inbox/tokens"));
    let both = ids(&app, &["inbox/login", "inbox/dark"]);
    let (login, tokens) = (app.sid("inbox/login"), app.sid("inbox/tokens"));
    let rt = &mut app.rt;
    click(rt, &a);
    click_with(rt, &b, CMD);
    assert_eq!(picked(rt), both, "as Finder does");
    assert_eq!(rt.state.session().active_id(), Some(&login), "⌘-click opens nothing");
    let tree = elements(rt);
    assert_eq!(tree.text("bulk-count"), Some("2 selected"));
    assert_eq!(tree.label_in(&b, "picked"), Some("picked"), "a check takes the dot's place");
    click_with(rt, &b, CMD);
    assert_eq!(picked(rt), [login.to_string()]);
    click_with(rt, &c, CMD);
    assert_eq!(picked(rt).len(), 2);
    click(rt, &c);
    assert!(picked(rt).is_empty(), "a plain click opens the row and drops the pick");
    assert_eq!(rt.state.session().active_id(), Some(&tokens));
    let tree = elements(rt);
    assert!(!tree.has("bulk-bar"));
    let total = rt.state.session().visible_len();
    assert_eq!(tree.text_in("list-footer", "count"), Some(format!("{total}/{total} sessions").as_str()), "the footer counts again");
}

#[test]
fn shift_click_picks_the_range_from_the_open_session_or_the_last_pick() {
    let mut app = inbox().size(TALL).start();
    // The list, newest first: … links, notes, store, discovery, tokens, dark, login, agy-tool-cards …
    let row = |n: &str| app.row(n);
    let (links, store, dark, agy) = (row("inbox/links"), row("inbox/store"), row("inbox/dark"), row("agy-tool-cards"));
    let first = ids(&app, &["inbox/links", "inbox/notes", "inbox/store"]);
    let both = ids(&app, &["inbox/links", "inbox/notes", "inbox/store", "inbox/dark", "inbox/login", "agy-tool-cards"]);
    let opened = app.sid("inbox/store");
    let rt = &mut app.rt;
    click(rt, &store);
    click_with(rt, &links, SHIFT);
    assert_eq!(picked(rt), first);
    click_with(rt, &dark, CMD);
    click_with(rt, &agy, SHIFT);
    assert_eq!(picked(rt), both);
    escape(rt);
    assert!(picked(rt).is_empty(), "the pick is an Escape layer");
    assert_eq!(rt.state.session().active_id(), Some(&opened), "and Escape leaves the open session open");
}

#[test]
fn clear_drops_the_pick_and_a_filter_drops_the_picked_rows_it_hides() {
    let mut app = inbox().start();
    let (claude, agy) = (app.row("inbox/discovery"), app.row("agy-tool-cards"));
    let agy_id = app.id("agy-tool-cards").to_owned();
    let rt = &mut app.rt;
    for key in [&claude, &agy] {
        reveal(rt, key);
        click_with(rt, key, CMD);
    }
    pick_provider(rt, "Antigravity (agy)");
    assert_eq!(picked(rt), [agy_id], "the Claude session left with its row");
    click(rt, "bulk-clear");
    assert!(picked(rt).is_empty());
}

/// The running session is refused, as a busy host's always is; the others go.
#[test]
fn bulk_delete_confirms_where_each_cli_goes_then_deletes_and_reports_what_was_refused() {
    let mut app = busy(inbox().copied().size(TALL), "inbox/login");
    let names = ["inbox/discovery", "agy-tool-cards", "inbox/login"];
    let keys: Vec<String> = names.iter().map(|n| app.row(n)).collect();
    let (title, agy) = (app.listed("inbox/login").title, app.id("agy-tool-cards").to_owned());
    for key in &keys {
        click_with(&mut app.rt, key, CMD);
    }
    click(&mut app.rt, "bulk-delete");
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 3 sessions?"));
    assert!(tree.has("delete-trash") && tree.has("delete-permanent"), "Claude's go to the app's trash, Agy's for good");
    assert!(tree.has(&format!("deleting:{agy}")));
    escape(&mut app.rt);
    assert!(!elements(&app.rt).has("delete-dialog"), "Escape closes the confirm");
    assert_eq!(picked(&app.rt).len(), 3, "and keeps the pick beneath it");
    click(&mut app.rt, "bulk-delete");
    click(&mut app.rt, "delete-confirm");
    let (discovery, login) = (app.id("inbox/discovery").to_owned(), app.id("inbox/login").to_owned());
    let listed = |rt: &Runtime<ccm_ui::WindowShell>, id: &str| rt.state.session().rows().iter().any(|r| r.id.as_str() == id);
    app.pump_until("the report and the list without the deleted", |rt| {
        elements(rt).has("delete-report") && !listed(rt, &discovery) && !listed(rt, &agy) && listed(rt, &login)
    });
    let tree = elements(&app.rt);
    let report = tree.texts_under("delete-report");
    assert_eq!(report.first(), Some(&"Deleted 2 sessions."));
    assert!(report.iter().any(|l| l.starts_with(&format!("Not deleted: {title} ("))), "{report:?}");
    assert!(picked(&app.rt).is_empty());
    settle(&mut app.rt);
    click(&mut app.rt, "delete-report-dismiss");
    assert!(!elements(&app.rt).has("delete-report"));
}

/// Picks `names` and confirms their delete.
fn confirm(app: &mut TestApp, names: &[&str]) {
    for name in names {
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-delete");
    click(&mut app.rt, "delete-confirm");
}

/// Picks `names`, confirms their delete and waits for the backend's answer to it.
fn delete(app: &mut TestApp, names: &[&str]) {
    let ids: Vec<_> = names.iter().map(|n| app.sid(n)).collect();
    confirm(app, names);
    app.pump_until(&format!("the answer to deleting {names:?}"), |rt| {
        rt.state
            .session()
            .data()
            .deleted
            .iter()
            .any(|(_, d)| ids.iter().all(|id| d.sessions.contains(id) || d.refused.iter().any(|(r, _)| r == id)))
    });
    settle(&mut app.rt);
}

/// A delete with nothing refused and nothing to warn of says nothing, alone or in a pick, and clears a report an
/// earlier delete left.
#[test]
fn a_clean_delete_shows_no_report_and_clears_an_earlier_one() {
    let mut app = busy(inbox().copied().size(TALL), "inbox/login");
    delete(&mut app, &["inbox/login"]);
    assert!(elements(&app.rt).has("delete-report"), "the refused running session is reported");
    delete(&mut app, &["inbox/tokens"]);
    assert!(!elements(&app.rt).has("delete-report"), "{:?}", elements(&app.rt).texts_under("delete-report"));
    delete(&mut app, &["inbox/discovery", "inbox/dark"]);
    assert!(!elements(&app.rt).has("delete-report"), "{:?}", elements(&app.rt).texts_under("delete-report"));
}

/// A delete confirmed while another is unanswered: both answers fold in one frame, in either order, and the running
/// session's refusal stays in the report beside the clean delete's count.
#[test]
fn a_refusal_survives_an_overlapping_clean_delete_answered_before_or_after_it() {
    for refused_first in [true, false] {
        let mut app = busy(inbox().copied().size(TALL), "inbox/login");
        let (title, tokens) = (app.listed("inbox/login").title, app.id("inbox/tokens").to_owned());
        let order = if refused_first { ["inbox/login", "inbox/tokens"] } else { ["inbox/tokens", "inbox/login"] };
        app.rt.state.shared().hold_events_for_test(true);
        order.into_iter().for_each(|name| confirm(&mut app, &[name]));
        app.rt.state.shared().hold_events_for_test(false);
        let listed = |rt: &Runtime<ccm_ui::WindowShell>| rt.state.session().rows().iter().any(|r| r.id.as_str() == tokens);
        app.pump_until("both answers", |rt| rt.state.session().data().deleted.len() == 2 && !listed(rt));
        settle(&mut app.rt);
        let tree = elements(&app.rt);
        let report = tree.texts_under("delete-report");
        assert_eq!(report.first(), Some(&"Deleted 1 session."), "refused first {refused_first}: {report:?}");
        assert!(report.iter().any(|l| l.starts_with(&format!("Not deleted: {title} ("))), "refused first {refused_first}: {report:?}");
    }
}

#[test]
fn a_claude_only_delete_says_nothing_of_permanent_deletion() {
    let mut app = TestApp::read_only();
    let row = app.row("inbox/login");
    let rt = &mut app.rt;
    click_with(rt, &row, CMD);
    click(rt, "bulk-delete");
    let tree = elements(rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 1 session?"));
    assert!(tree.has("delete-trash") && !tree.has("delete-permanent"));
    click(rt, "delete-cancel");
    assert!(!elements(rt).has("delete-dialog") && picked(rt).len() == 1);
}

#[test]
fn a_picked_row_keeps_its_faint_accent_tint_under_the_pointer() {
    let mut app = TestApp::read_only();
    let (open, picked) = (app.row("inbox/login"), app.row("inbox/dark"));
    let rt = &mut app.rt;
    click(rt, &open);
    click_with(rt, &picked, CMD);
    let p = palette(true);
    let (w, h) = ccm_ui::tokens::WINDOW;
    rt.pointer_move(w - 1.0, h - 1.0);
    settle(rt);
    assert!(paints_in(rt, &picked, p.picked) && !paints_in(rt, &picked, p.selection), "fainter than the open row's");
    assert!(paints_in(rt, &open, p.selection), "the open row, picked too, keeps the open tint");
    let Some((x, y)) = rt.find(&picked) else { panic!("no row") };
    rt.pointer_move(x, y);
    settle(rt);
    assert!(paints_in(rt, &picked, p.picked), "the picked row under the pointer");
    assert!(!paints_in(rt, &picked, p.hover), "never the plain hover, which reads as unpicked");
}
