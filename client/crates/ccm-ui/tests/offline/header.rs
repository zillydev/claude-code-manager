//! The session header through Rune's real input: it names the session, then its latest prompt when that says more;
//! Details opens a popover under the header, `right-3` in from its edge, naming the session's id, folder, branch and
//! context size (a press outside, Escape, a second press on Details or another session's row closes it; copy
//! puts the bare session id on the clipboard), and the mode trigger's menu sets the shown session's appearance mode,
//! which the trigger then names in the accent.

use ccm_domain::SessionRow;
use ccm_ui::WindowShell;
use ccm_ui::state::display_name;
use ccm_ui::tokens::palette;
use rune::Runtime;

use crate::support::{TALL, TestApp, click, elements, escape, menu_item, rect, settle};

fn inbox() -> TestApp {
    crate::support::inbox().size(TALL).start()
}

/// The first listed session with both a folder and a branch, opened by a click on its row.
fn open_one(app: &mut TestApp) -> SessionRow {
    let Some(r) = app.rt.state.session().visible().find(|r| r.cwd.is_some() && r.git_branch.is_some()).cloned() else {
        panic!("no session with a branch")
    };
    click(&mut app.rt, &format!("session:{}", r.id));
    app.until_shown(&r.id);
    r
}

fn details_open(rt: &Runtime<WindowShell>) -> bool {
    rt.state.session().details_open() && elements(rt).has("details")
}

#[test]
fn details_opens_under_the_header_with_the_sessions_folder_branch_and_context() {
    let mut app = inbox();
    let r = open_one(&mut app);
    assert!(!elements(&app.rt).has("details"), "closed until asked");
    click(&mut app.rt, "header-details");
    assert!(details_open(&app.rt));
    let tree = elements(&app.rt);
    let home = app.rt.state.shared().home().map(str::to_owned);
    let cwd = r.cwd.as_deref().map(|c| ccm_ui::list::paths::abbreviate(c, home.as_deref()));
    assert_eq!(tree.text("details-cwd").map(str::to_owned), cwd);
    assert_eq!(tree.text("details-branch"), r.git_branch.as_deref());
    assert_eq!(tree.text("details-session").map(str::to_owned), Some(r.id.to_string()));
    let context = format!("{} tokens", ccm_domain::details::compact_tokens(r.total_tokens));
    assert_eq!(tree.text("details-context"), Some(context.as_str()));
    let ([hx, hy, hw, hh], [px, py, pw, _]) = (rect(&app.rt, "session-header"), rect(&app.rt, "details"));
    let inset = hx + hw - (px + pw);
    assert!(py >= hy + hh && (inset - ccm_ui::tokens::size::DETAILS_RIGHT).abs() < 0.5, "under the header, right-3 in: {inset}");
    settle(&mut app.rt);
    let all = app.rt.elements();
    let columns: Vec<f32> = all.iter().filter(|e| e.key.as_deref() == Some("label-column")).map(|e| e.rect[2]).collect();
    let labels: Vec<f32> =
        all.iter().filter(|e| e.key.as_deref() == Some("label") && e.path.contains("/details/")).map(|e| e.rect[2]).collect();
    let widest = labels.iter().copied().fold(0.0, f32::max);
    assert!(labels.len() >= 4 && columns.len() == labels.len(), "a label per line: {labels:?}");
    assert!(columns.iter().all(|w| (w - widest).abs() < 0.5), "the labels' column is the widest label's {widest}: {columns:?}");
    let edge = app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some("header-details")).and_then(|e| e.border_color);
    assert_eq!(edge, Some(palette(true).accent), "Details reads as on while its popover shows");
    escape(&mut app.rt);
    assert!(!details_open(&app.rt), "Escape closes it");
}

#[test]
fn a_press_outside_or_on_details_again_or_another_session_closes_the_popover() {
    let mut app = inbox();
    open_one(&mut app);
    click(&mut app.rt, "header-details");
    click(&mut app.rt, "transcript");
    assert!(!details_open(&app.rt), "a press outside");
    click(&mut app.rt, "header-details");
    click(&mut app.rt, "header-details");
    assert!(!details_open(&app.rt), "a second press on Details");
    click(&mut app.rt, "header-details");
    let Some(other) = app.rt.state.session().visible().find(|r| Some(&r.id) != app.rt.state.session().active_id()).map(|r| r.id.clone())
    else {
        panic!("one session")
    };
    click(&mut app.rt, &format!("session:{other}"));
    if app.rt.state.session().active_id() != Some(&other) {
        assert!(!details_open(&app.rt), "the first press outside dismisses the popover");
        click(&mut app.rt, &format!("session:{other}"));
    }
    assert_eq!(app.rt.state.session().active_id(), Some(&other), "the pressed row opens");
    assert!(!details_open(&app.rt), "another session shows");
}

#[test]
fn the_header_says_the_latest_prompt_after_the_name_when_it_says_more() {
    let mut app = inbox();
    let meta = app.rt.state.session().data().meta.sessions.clone();
    let named = |r: &SessionRow| display_name(r, meta.get(r.id.as_str()));
    let Some((r, prompt)) = app.rt.state.session().visible().find_map(|r| named(r).1.map(|p| (r.clone(), p))) else {
        panic!("a row with a prompt")
    };
    click(&mut app.rt, &format!("session:{}", r.id));
    let tree = elements(&app.rt);
    assert_eq!(tree.text_in("session-header", "session-name"), Some(named(&r).0.as_str()));
    assert_eq!(tree.text_in("session-header", "session-prompt"), Some(format!("› {prompt}").as_str()));
}

#[test]
fn details_copy_puts_the_bare_session_id_on_the_clipboard() {
    let mut app = inbox();
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    let r = open_one(&mut app);
    click(&mut app.rt, "header-details");
    let label = format!("Copy session id: {}", r.id);
    assert_eq!(elements(&app.rt).label("details-copy-id"), Some(label.as_str()));
    click(&mut app.rt, "details-copy-id");
    app.rt.frame(0.0);
    assert_eq!(board.text().map(|t| t.to_string()), Some(r.id.to_string()), "the id alone, not `claude --resume <id>`");
}

#[test]
fn the_mode_trigger_picks_the_sessions_appearance_mode() {
    let mut app = inbox();
    open_one(&mut app);
    assert_eq!(elements(&app.rt).text_in("header-mode", "value"), Some("Default"));
    click(&mut app.rt, "header-mode");
    let ([tx, ty, tw, th], [mx, my, mw, _]) = (rect(&app.rt, "header-mode"), rect(&app.rt, "menu"));
    assert!(my >= ty + th && (mx + mw - (tx + tw)).abs() < 1.0, "hangs leftward under the trigger");
    let item = menu_item(&app.rt, "Conversation");
    click(&mut app.rt, &item);
    assert_eq!(app.rt.state.session().mode().name, "Conversation");
    assert!(!elements(&app.rt).has("menu"), "picking closes the menu");
    assert_eq!(elements(&app.rt).text_in("header-mode", "value"), Some("Conversation"), "the trigger names the mode");
    settle(&mut app.rt);
    let accent = app
        .rt
        .elements()
        .into_iter()
        .any(|e| e.path.contains("/header-mode/") && e.key.as_deref() == Some("value") && e.text_color == Some(palette(true).accent));
    assert!(accent, "a mode other than Default draws in the accent");
}
