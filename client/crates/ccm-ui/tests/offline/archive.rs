//! Archiving sessions through the menus and the footer: the fold at the list's end, Undo, what is refused, the banner in an
//! archived session's pane, what brings one back, and how counts, finds and workspaces take it. The backend is the real one,
//! so each case ends on `session-meta.json` as stored.

use ccm_core::persist::{MetaStore, ParentsStore};
use ccm_domain::backend::meta::{MetaCommand, SessionMeta};
use ccm_domain::{Command, SessionId, SessionState};
use ccm_ui::WindowShell;
use ccm_ui::list::TimeWindow;
use ccm_ui::list::filter::last_turn_ms;
use ccm_ui::list::registry::{PickerRow, RowKind};
use ccm_ui::state::Menu;
use ccm_ui::state::archive::FOLD;
use ccm_ui::tokens::glyphs::Status;
use rune::{Key, Mods, Runtime};

use crate::chat::images::{attached, paste};
use crate::projects::{project, rows, went};
use crate::registry::{put_away, registry_seed, start};
use crate::support::{
    CMD, Replay, Seed, TALL, TestApp, busy, click, click_with, cmd, elements, every_status, inbox, press, reveal, right_click, settle,
    type_text,
};
use crate::test_app::fixtures::{NOW_MS, clone_session};
use crate::workers::family::{MIN, ROOT, Worker, family, small, uuid, worker};
use crate::workers::{prompt, running};

/// `names` archived before the app starts, as of its clock.
pub fn archived(seed: Seed, names: &'static [&'static str]) -> Seed {
    seed.meta(move |meta, ids| {
        for name in names {
            meta.sessions.entry(ids[*name].clone()).or_insert_with(SessionMeta::default).archived_at_ms =
                Some(crate::test_app::NOW_MS.unsigned_abs());
        }
    })
}

/// Takes `action` from the row menu of fixture `name`.
pub fn act(app: &mut TestApp, name: &str, action: &str) {
    let row = app.row(name);
    reveal(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, action);
    settle(&mut app.rt);
}

fn stored(app: &TestApp, name: &str) -> Option<u64> {
    let doc = MetaStore::new(app.config.meta_json()).load().unwrap().doc;
    doc.sessions.get(app.id(name)).and_then(|m| m.archived_at_ms)
}

fn refusal(rt: &Runtime<WindowShell>) -> Option<String> {
    elements(rt).text("archive-refusal").map(str::to_owned)
}

/// Frames until the file says whether `name` is archived.
fn until_stored(app: &mut TestApp, name: &str, archived: bool) {
    let (id, path) = (app.id(name).to_owned(), app.config.meta_json());
    app.pump_until("the mark on disk", move |_| {
        let doc = MetaStore::new(&path).load().unwrap().doc;
        doc.sessions.get(&id).is_some_and(|m| m.archived_at_ms.is_some()) == archived
    });
}

fn says(rt: &Runtime<WindowShell>) -> Option<String> {
    elements(rt).text("archive-says").map(str::to_owned)
}

fn count(rt: &Runtime<WindowShell>) -> String {
    elements(rt).text_in("list-footer", "count").unwrap_or_default().to_owned()
}

/// The fold's words, scrolled to where it is the list's last active line.
fn fold(rt: &mut Runtime<WindowShell>) -> Option<String> {
    if rt.state.session().archived_len() == 0 {
        return None;
    }
    reveal(rt, FOLD);
    elements(rt).text("archived-count").map(str::to_owned)
}

/// Whether the list shows `name`'s row, in view or scrolled out of it.
fn drawn(app: &TestApp, name: &str) -> bool {
    shown(app).contains(&app.sid(name))
}

/// The list's rows in its order, an open fold's included.
fn shown(app: &TestApp) -> Vec<SessionId> {
    app.rt.state.session().visible().map(|r| r.id.clone()).collect()
}

#[test]
fn archive_takes_a_row_out_at_once_and_cmd_z_or_undo_brings_it_back() {
    let mut app = inbox().copied().size(TALL).start();
    let all = app.rt.state.session().visible_len();
    let name = app.rt.state.session().data().name_of(&app.sid("inbox/dark"));
    assert_eq!(fold(&mut app.rt), None, "no fold with nothing in it");
    act(&mut app, "inbox/dark", "action-archive");
    assert!(!drawn(&app, "inbox/dark"));
    assert_eq!(says(&app.rt), Some(format!("Archived {name}")));
    assert_eq!(fold(&mut app.rt).as_deref(), Some("Archived (1)"));
    assert_eq!(count(&app.rt), format!("{}/{} sessions", all - 1, all - 1));
    until_stored(&mut app, "inbox/dark", true);

    cmd(&mut app.rt, 'z');
    settle(&mut app.rt);
    assert!(drawn(&app, "inbox/dark") && says(&app.rt).is_none() && fold(&mut app.rt).is_none());
    until_stored(&mut app, "inbox/dark", false);

    act(&mut app, "inbox/dark", "action-archive");
    click(&mut app.rt, "archive-undo");
    settle(&mut app.rt);
    assert!(drawn(&app, "inbox/dark"));
    act(&mut app, "inbox/dark", "action-archive");
    click(&mut app.rt, "archive-dismiss");
    assert!(says(&app.rt).is_none());
    cmd(&mut app.rt, 'z');
    settle(&mut app.rt);
    assert!(!drawn(&app, "inbox/dark"), "⌘Z undoes only what the strip still offers");
}

#[test]
fn cmd_z_in_a_box_holding_text_is_the_boxs_own() {
    let mut app = inbox().copied().size(TALL).start();
    let row = app.row("inbox/store");
    click(&mut app.rt, &row);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "half a thought");
    act(&mut app, "inbox/dark", "action-archive");
    click(&mut app.rt, "composer");
    cmd(&mut app.rt, 'z');
    settle(&mut app.rt);
    assert!(!drawn(&app, "inbox/dark") && says(&app.rt).is_some());
}

/// An image is no edit of the field's, so ⌘Z there has nothing else to undo; spaces typed are one.
#[test]
fn cmd_z_in_a_box_holding_only_an_image_undoes_the_archive_and_in_one_holding_spaces_does_not() {
    for (typed, undone) in [("", true), ("  ", false)] {
        let mut app = inbox().copied().size(TALL).start();
        let row = app.row("inbox/store");
        click(&mut app.rt, &row);
        click(&mut app.rt, "composer");
        type_text(&mut app.rt, typed);
        paste(&mut app, 4);
        attached(&mut app, 1);
        act(&mut app, "inbox/dark", "action-archive");
        click(&mut app.rt, "composer");
        cmd(&mut app.rt, 'z');
        settle(&mut app.rt);
        assert_eq!((drawn(&app, "inbox/dark"), says(&app.rt).is_none()), (undone, undone), "{typed:?}");
        assert_eq!(app.rt.state.session().chat.attachments.len(), 1, "{typed:?}: the image stays on the box");
    }
}

#[test]
fn the_undo_strip_leaves_by_itself() {
    let mut app = inbox().copied().size(TALL).start();
    act(&mut app, "inbox/dark", "action-archive");
    app.pump_until("the strip gone", |rt| says(rt).is_none());
    assert!(!drawn(&app, "inbox/dark"), "and the session stays archived");
}

#[test]
fn the_fold_shows_its_rows_last_in_the_sorts_order_and_hides_them_again() {
    let mut app = archived(inbox(), &["inbox/login", "inbox/dark", "inbox/tokens"]).size(TALL).start();
    assert_eq!(fold(&mut app.rt).as_deref(), Some("Archived (3)"));
    let active = app.rt.state.session().visible_len();
    assert_eq!(shown(&app).len(), active);
    click(&mut app.rt, FOLD);
    settle(&mut app.rt);
    let rows = shown(&app);
    assert_eq!(rows.len(), active + 3);
    let times: Vec<i64> = rows[active..].iter().map(|id| last_turn_ms(app.rt.state.session().data().row(id).unwrap())).collect();
    assert!(times.is_sorted_by(|a, b| a >= b), "newest first, as the rest: {times:?}");
    for name in ["inbox/login", "inbox/dark", "inbox/tokens"] {
        assert!(rows[active..].contains(&app.sid(name)), "{name}");
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        assert_eq!(elements(&app.rt).label_in(&app.row(name), "archived"), Some("Archived"));
    }
    assert_eq!(app.rt.state.session().visible_len(), active, "the footer counts the active ones alone");
    act(&mut app, "inbox/dark", "action-unarchive");
    assert_eq!(fold(&mut app.rt).as_deref(), Some("Archived (2)"));
    click(&mut app.rt, FOLD);
    settle(&mut app.rt);
    assert_eq!(shown(&app).len(), active + 1);
}

#[test]
fn the_fold_counts_what_the_filters_admit_and_goes_when_they_admit_none() {
    let mut app = archived(inbox(), &["inbox/login", "agy-tool-cards"]).size(TALL).start();
    assert_eq!(fold(&mut app.rt).as_deref(), Some("Archived (2)"));
    let set = |app: &mut TestApp, provider| {
        app.rt.update(move |s, _| s.session_mut().set_provider(provider));
        settle(&mut app.rt);
    };
    set(&mut app, Some(ccm_domain::Provider::Agy));
    assert_eq!(fold(&mut app.rt).as_deref(), Some("Archived (1)"));
    set(&mut app, Some(ccm_domain::Provider::Codex));
    assert_eq!(fold(&mut app.rt), None);
    set(&mut app, None);
    let session = app.rt.state.session();
    let now = app.now_ms();
    let within = ["inbox/login", "agy-tool-cards"].iter().filter(|n| TimeWindow::Day.admits(last_turn_ms(&app.listed(n)), now)).count();
    assert!(session.visible_len() > 0);
    app.rt.update(|s, _| s.session_mut().set_window(Some(TimeWindow::Day)));
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().archived_len(), within, "a time filter holds for both");
}

#[test]
fn a_pick_archives_together_and_an_archived_pick_comes_back_together() {
    let mut app = inbox().copied().size(TALL).start();
    let rows: Vec<String> = ["inbox/dark", "inbox/login", "inbox/tokens"].iter().map(|n| app.row(n)).collect();
    for row in &rows {
        click_with(&mut app.rt, row, CMD);
    }
    assert_eq!(elements(&app.rt).label("bulk-archive"), Some("Archive 3 sessions"));
    right_click(&mut app.rt, &rows[0]);
    assert_eq!(elements(&app.rt).texts_under("action-archive"), ["Archive 3 sessions"]);
    press(&mut app.rt, Key::Escape, Mods::default());
    click(&mut app.rt, "bulk-archive");
    settle(&mut app.rt);
    assert_eq!(says(&app.rt).as_deref(), Some("Archived 3 sessions"));
    assert!(app.rt.state.session().selection().is_empty());

    click(&mut app.rt, FOLD);
    settle(&mut app.rt);
    let open = app.row("inbox/store");
    click_with(&mut app.rt, &open, CMD);
    click_with(&mut app.rt, &rows[1], CMD);
    assert_eq!(elements(&app.rt).label("bulk-archive"), Some("Archive"), "a mixed pick archives what is not yet");
    click_with(&mut app.rt, &open, CMD);
    click_with(&mut app.rt, &rows[2], CMD);
    click_with(&mut app.rt, &rows[0], CMD);
    assert_eq!(elements(&app.rt).label("bulk-archive"), Some("Unarchive 3 sessions"));
    click(&mut app.rt, "bulk-archive");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().archived_len(), 0);
}

#[test]
fn a_pick_marks_each_session_by_its_own_turns_and_an_owner_by_its_workers_too() {
    const HOUR: i64 = 3_600_000;
    let mut app = family(small()).size(TALL).start();
    for name in ["inbox/dark", "Rows"] {
        app.advance_clock(HOUR);
        app.land_turn(name);
        app.advance_clock(-HOUR);
    }
    let now = app.now_ms();
    for name in ["inbox/dark", "inbox/tokens", ROOT] {
        let row = app.row(name);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-archive");
    settle(&mut app.rt);
    assert_eq!(says(&app.rt).as_deref(), Some("Archived 3 sessions"));
    for (name, at) in [("inbox/dark", now + HOUR), ("inbox/tokens", now), (ROOT, now + HOUR)] {
        until_stored(&mut app, name, true);
        assert_eq!(stored(&app, name), Some(at.unsigned_abs()), "{name}");
    }
    click(&mut app.rt, "archive-undo");
    settle(&mut app.rt);
    for name in ["inbox/dark", "inbox/tokens", ROOT] {
        assert!(drawn(&app, name), "{name}");
    }
}

#[test]
fn a_working_session_is_refused_and_a_pick_archives_the_rest() {
    let mut app = busy(inbox().copied().size(TALL), "inbox/login");
    act(&mut app, "inbox/login", "action-archive");
    assert_eq!(refusal(&app.rt).as_deref(), Some("Not archived: it is still working or waiting for you"));
    assert!(drawn(&app, "inbox/login") && !elements(&app.rt).has("archive-undo"));
    for name in ["inbox/login", "inbox/dark", "inbox/tokens"] {
        let row = app.row(name);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-archive");
    settle(&mut app.rt);
    assert_eq!(says(&app.rt).as_deref(), Some("Archived 2 sessions"));
    assert_eq!(refusal(&app.rt).as_deref(), Some("1 skipped: still working or waiting for you"));
    assert!(drawn(&app, "inbox/login") && !drawn(&app, "inbox/dark"));
    until_stored(&mut app, "inbox/dark", true);
    assert_eq!(stored(&app, "inbox/login"), None);
    click(&mut app.rt, "archive-undo");
    settle(&mut app.rt);
    assert!(drawn(&app, "inbox/dark") && drawn(&app, "inbox/tokens"));
}

#[test]
fn an_owner_hides_with_its_workers_unless_one_is_at_work() {
    let mut app = family(small()).size(TALL).start();
    assert!(count(&app.rt).ends_with(" · 5 workers"));
    act(&mut app, ROOT, "action-archive");
    assert!(!drawn(&app, ROOT));
    assert!(!count(&app.rt).contains("worker"), "{}", count(&app.rt));
    for name in ["Build phase", "Rows"] {
        assert_eq!(stored(&app, name), None, "{name}: only its owner is marked");
    }

    let mut app = busy(family(small()).size(TALL), "Rows");
    act(&mut app, ROOT, "action-archive");
    assert!(drawn(&app, ROOT) && refusal(&app.rt).is_some());
    let worker = app.sid("Rows");
    app.rt.update(move |s, _| s.session_mut().select(&worker));
    settle(&mut app.rt);
    right_click(&mut app.rt, "session-header");
    let tree = elements(&app.rt);
    assert!(tree.has("action-keep") && !tree.has("action-archive"), "a worker hides with its owner");
}

#[test]
fn a_kept_worker_archives_as_its_own_and_a_return_to_workers_forgets_it() {
    let mut app = family(small()).size(TALL).start();
    let id = app.sid("Lint sweep");
    app.rt.update({
        let id = id.clone();
        move |s, _| s.session_mut().set_promoted(id, true)
    });
    settle(&mut app.rt);
    act(&mut app, "Lint sweep", "action-archive");
    assert!(!drawn(&app, "Lint sweep") && drawn(&app, ROOT));
    click(&mut app.rt, FOLD);
    settle(&mut app.rt);
    act(&mut app, "Lint sweep", "action-return");
    assert_eq!(fold(&mut app.rt), None);
    until_stored(&mut app, "Lint sweep", false);
    app.rt.update(move |s, _| s.session_mut().set_promoted(id, true));
    settle(&mut app.rt);
    assert!(drawn(&app, "Lint sweep"), "kept again, it shows");
}

#[test]
fn an_archived_session_opens_to_read_and_a_prompt_brings_it_back() {
    let mut app =
        archived(inbox().copied(), &["inbox/dark"]).replay("inbox/dark", Replay::new("claude-wire/turn-reply")).size(TALL).start();
    click(&mut app.rt, FOLD);
    settle(&mut app.rt);
    let (row, id) = (app.row("inbox/dark"), app.sid("inbox/dark"));
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    app.until_shown(&id);
    assert!(elements(&app.rt).has("session-archived"));
    assert!(app.rt.state.session().archived_len() == 1 && stored(&app, "inbox/dark").is_some(), "reading it leaves it there");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Carry on");
    assert!(app.rt.state.session().chat_button().enabled);
    press(&mut app.rt, Key::Enter, Mods::default());
    assert!(went(&app.rt, "Carry on"));
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("session-archived") && fold(&mut app.rt).is_none());
    until_stored(&mut app, "inbox/dark", false);
}

#[test]
fn the_banner_unarchives_the_open_session() {
    let mut app = inbox().copied().size(TALL).start();
    let row = app.row("inbox/dark");
    click(&mut app.rt, &row);
    settle(&mut app.rt);
    right_click(&mut app.rt, "session-header");
    click(&mut app.rt, "action-archive");
    settle(&mut app.rt);
    assert!(!drawn(&app, "inbox/dark"), "the open session leaves the list as any does");
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid("inbox/dark")), "and stays open");
    right_click(&mut app.rt, "session-header");
    assert!(elements(&app.rt).has("action-unarchive"));
    press(&mut app.rt, Key::Escape, Mods::default());
    click(&mut app.rt, "session-unarchive");
    settle(&mut app.rt);
    assert!(drawn(&app, "inbox/dark") && !elements(&app.rt).has("session-archived"));
    assert!(says(&app.rt).is_none(), "nothing is left to undo");
}

#[test]
fn a_reply_from_a_terminal_brings_a_session_back_unread() {
    let mut app = inbox().copied().size(TALL).start();
    app.land_turn("inbox/dark");
    let (row, id) = (app.row("inbox/dark"), app.sid("inbox/dark"));
    assert_eq!(elements(&app.rt).label_in(&row, "status"), Some("unread"));
    act(&mut app, "inbox/dark", "action-archive");
    click(&mut app.rt, FOLD);
    settle(&mut app.rt);
    reveal(&mut app.rt, &row);
    assert_eq!(elements(&app.rt).label_in(&row, "status"), Some("idle"), "archiving reads it");
    assert!(!app.rt.state.session().data().unread(app.rt.state.session().data().row(&id).unwrap()));
    until_stored(&mut app, "inbox/dark", true);
    app.land_exchange("inbox/dark", "From the terminal.");
    app.poll_until("the row back", |rt| rt.state.session().archived_len() == 0);
    reveal(&mut app.rt, &row);
    assert_eq!(elements(&app.rt).label_in(&row, "status"), Some("unread"));
    until_stored(&mut app, "inbox/dark", false);
}

#[test]
fn a_find_marks_archived_sessions_and_is_archived_narrows_to_them() {
    let mut app = archived(inbox(), &["inbox/login"]).size(TALL).start();
    let mut search = |query: &str| {
        cmd(&mut app.rt, '3');
        app.rt.update(|s, _| s.session_mut().find.query.clear());
        type_text(&mut app.rt, query);
        press(&mut app.rt, Key::Escape, Mods::default());
        cmd(&mut app.rt, '3');
        press(&mut app.rt, Key::Enter, Mods::default());
        let asked = query.to_owned();
        app.pump_until("the hits", move |rt| {
            rt.state.session().find.submitted() == Some(asked.as_str()) && rt.state.session().find.pending().is_none()
        });
        let mut ids: Vec<SessionId> = app.rt.state.session().find.hits().iter().map(|h| h.session.clone()).collect();
        ids.dedup();
        (ids, elements(&app.rt).has("hit-archived"))
    };
    let (narrowed, marked) = search("is:archived from:user");
    let (everything, _) = search("from:user");
    assert_eq!(narrowed, [app.sid("inbox/login")]);
    assert!(marked && everything.len() > 1 && everything.contains(&narrowed[0]));
}

#[test]
fn a_workspace_and_its_sessions_archive_apart() {
    let mut app = start(registry_seed().meta(|meta, ids| {
        meta.sessions.entry(ids["session-2"].clone()).or_insert_with(SessionMeta::default).archived_at_ms = Some(u64::MAX / 4);
    }));
    let picked = |app: &mut TestApp| {
        app.rt.update(|s, _| s.session_mut().set_project(Some(project("selector"))));
        settle(&mut app.rt);
        (app.rt.state.session().visible_len(), app.rt.state.session().archived_len())
    };
    let before = picked(&mut app);
    assert_eq!(before.1, 1);
    put_away(&mut app, "selector");
    assert_eq!(picked(&mut app), before, "an archived workspace still folds its archived sessions");
    assert!(stored(&app, "session-2").is_some());
    app.rt.update(|s, _| s.session_mut().set_project(None));
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().archived_len(), 0, "with no pick its sessions are out of sight, folded ones too");
    let other = app.rt.state.session().data().meta.sessions.values().filter(|m| m.archived_at_ms.is_some()).count();
    assert_eq!(other, 1, "and none was marked with it");
}

/// omarchy with a third session, at rest, its row in view.
fn remote(omarchy: crate::test_app::fleet::Remote) -> (TestApp, SessionId, String) {
    let at_rest = omarchy.session("dotfiles", "Tidy the shell aliases", 3_600_000);
    let mut app = crate::remote::fleet().remotes(vec![at_rest, crate::remote::build_box()]).size(TALL).start();
    crate::remote::named(&mut app);
    let id = app.fleet.as_ref().unwrap().session("omarchy", 2);
    let row = format!("session:{id}");
    reveal(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-archive");
    settle(&mut app.rt);
    (app, id, row)
}

#[test]
fn a_remote_session_is_archived_on_its_own_machine() {
    let (app, id, row) = remote(crate::remote::omarchy().archives());
    assert!(!elements(&app.rt).has(&row));
    let asked =
        |c: &Command| matches!(c, Command::Meta(MetaCommand::SetArchived { sessions, at_ms: Some(_) }) if *sessions == [id.clone()]);
    assert!(app.fleet.as_ref().unwrap().sent_to("omarchy").iter().any(asked));
    let local = MetaStore::new(app.config.meta_json()).load().unwrap().doc;
    assert!(!local.sessions.contains_key(id.as_str()), "and this Mac keeps no mark of it");
}

#[test]
fn a_machine_whose_ccm_is_older_refuses_and_says_so() {
    let (app, _, row) = remote(crate::remote::omarchy());
    assert_eq!(refusal(&app.rt).as_deref(), Some("omarchy runs an older ccm that cannot archive: update it first"));
    assert!(elements(&app.rt).has(&row) && app.rt.state.session().archived_len() == 0);
}

#[test]
fn a_refusal_keeps_the_undo_the_archive_before_it_still_offers() {
    let mut app = busy(inbox().copied().size(TALL), "inbox/login");
    let name = app.rt.state.session().data().name_of(&app.sid("inbox/dark"));
    for by_key in [false, true] {
        act(&mut app, "inbox/dark", "action-archive");
        act(&mut app, "inbox/login", "action-archive");
        assert_eq!(says(&app.rt), Some(format!("Archived {name}")));
        assert_eq!(refusal(&app.rt).as_deref(), Some("Not archived: it is still working or waiting for you"), "its own, not a skip");
        if by_key {
            cmd(&mut app.rt, 'z')
        } else {
            click(&mut app.rt, "archive-undo")
        }
        settle(&mut app.rt);
        assert!(drawn(&app, "inbox/dark") && says(&app.rt).is_none() && refusal(&app.rt).is_none());
    }
}

#[test]
fn an_older_machines_refusal_keeps_it_too() {
    let (mut app, _, row) = remote(crate::remote::omarchy());
    assert!(!elements(&app.rt).has("archive-undo"), "nothing came before it");
    act(&mut app, "inbox/dark", "action-archive");
    assert_eq!(refusal(&app.rt), None, "an archive that took one starts afresh");
    reveal(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-archive");
    settle(&mut app.rt);
    assert!(refusal(&app.rt).is_some_and(|why| why.starts_with("omarchy runs an older ccm")));
    click(&mut app.rt, "archive-undo");
    settle(&mut app.rt);
    assert!(drawn(&app, "inbox/dark"));
}

#[test]
fn archiving_another_session_leaves_the_open_one_among_the_unread() {
    let mut app = every_status(inbox().size(TALL));
    let place = |app: &TestApp, name: &str| shown(app).iter().position(|id| *id == app.sid(name)).unwrap();
    crate::transcript::open(&mut app, "inbox/notes");
    let held = place(&app, "inbox/notes");
    assert!(held < place(&app, "inbox/login"), "read, held among the unread");
    act(&mut app, "inbox/tokens", "action-archive");
    assert_eq!(place(&app, "inbox/notes"), held);
    act(&mut app, "inbox/notes", "action-archive");
    click(&mut app.rt, "archive-undo");
    settle(&mut app.rt);
    assert!(place(&app, "inbox/notes") > place(&app, "inbox/login"), "its own archive read it for good");
}

/// A session of build-box archived while it was away, and build-box back with a `ccm` that cannot keep the mark.
pub fn proved_older(app: &mut TestApp) -> SessionId {
    crate::remote::named(app);
    let fleet = app.fleet.clone().unwrap();
    let id = fleet.session("build-box", 0);
    let row = format!("session:{id}");
    reveal(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-archive");
    settle(&mut app.rt);
    assert!(!shown(app).contains(&id) && refusal(&app.rt).is_none(), "taken as done while it is away");
    fleet.set_online("build-box", true);
    app.pump_until("the refusal", |rt| elements(rt).has("archive-error"));
    let listed = id.clone();
    app.pump_until("the row back", move |rt| rt.state.session().visible().any(|r| r.id == listed));
    app.quiet();
    id
}

/// Nothing says what the machine's `ccm` can do until it connects, so the archive waits for it.
#[test]
fn an_archive_held_for_a_machine_that_proves_older_comes_back_and_says_why() {
    let mut app = crate::remote::fleet().size(TALL).start();
    proved_older(&mut app);
    let told = elements(&app.rt).texts_under("archive-error").join(" ");
    assert!(told.contains("build-box runs an older ccm that cannot archive: update it first"), "it outlasts the list: {told:?}");
    assert!(says(&app.rt).is_none(), "and nothing is left to undo");
    click(&mut app.rt, "archive-error-dismiss");
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("archive-error"));
}

/// The work selector's row that reads `name`, or ends in it as a folder's path does.
fn work(app: &TestApp, name: &str) -> PickerRow {
    let found = rows(app).into_iter().find(|r| r.label.name.ends_with(name));
    found.unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn the_work_selector_counts_and_lights_no_archived_session_and_still_leads_to_its_fold() {
    const WORKER: &str = "Bench worker";
    // The one session in Checkout timeout, and the one in the folder scratch/rune-bench.
    const AWAY: [&str; 2] = ["session-5", "session-14"];
    let seed = registry_seed().and_copy(|root, ids| {
        clone_session("inbox/tokens", root, &uuid(WORKER), &root.join("scratch/alone"), NOW_MS - MIN);
        ids.insert(WORKER.into(), uuid(WORKER));
    });
    let seed = seed.files(|config, ids| {
        ParentsStore::new(config.spawn_parents_json()).record(&uuid(WORKER), &ids["session-5"]).unwrap();
    });
    let mut app = start(running(seed, WORKER, "end"));
    click(&mut app.rt, "filter-project");
    let other = rows(&app).into_iter().find(|r| r.kind == RowKind::Other).unwrap();
    app.rt.update(|s, _| s.session_mut().fold_row(&other));
    let all = |app: &TestApp| app.rt.state.session().visible_len();
    let before = all(&app);
    assert!(work(&app, "Checkout timeout").when.is_some() && work(&app, "scratch/rune-bench").when.is_some());

    let ids: Vec<SessionId> = AWAY.iter().map(|name| app.sid(name)).collect();
    let at_ms = Some(app.now_ms().unsigned_abs());
    app.backend.send(Command::Meta(MetaCommand::SetArchived { sessions: ids, at_ms }));
    app.pump_until("both archived", |rt| rt.state.session().archived_len() == 2);
    assert_eq!(all(&app), before - 2);
    let every = rows(&app).into_iter().find(|r| r.kind == RowKind::All).unwrap();
    assert_eq!(every.when, Some(format!("{} sessions", before - 2)));
    let checkout = work(&app, "Checkout timeout");
    assert_eq!((checkout.count.as_deref(), checkout.when, checkout.status), (Some("no sessions"), None, None));
    let bench = work(&app, "scratch/rune-bench");
    assert_eq!((bench.when.as_deref(), bench.status), (None, None));

    app.rt.update(move |s, _| s.session_mut().set_project(bench.pick));
    settle(&mut app.rt);
    assert_eq!((all(&app), app.rt.state.session().archived_len()), (0, 1), "picked, it shows its fold");
    app.rt.update(|s, _| s.session_mut().set_project(None));
    settle(&mut app.rt);

    // Its worker at work brings the owner back, and lights the owner's Work alone.
    prompt(&mut app, WORKER, SessionState::Running);
    let owner = app.sid("session-5");
    app.pump_until("the owner back", move |rt| rt.state.session().visible().any(|r| r.id == owner));
    let checkout = work(&app, "Checkout timeout");
    assert_eq!((checkout.count, checkout.status), (None, Some(Status::Background)));
    assert!(!rows(&app).iter().any(|r| r.label.name.ends_with("scratch/alone")), "where only a worker ran is no row");
}

#[test]
fn a_saved_work_whose_sessions_are_all_archived_is_kept_and_offered() {
    let only = Worker { project: "elsewhere", ..worker("Rows", ROOT, MIN) };
    let seed = family(vec![only]).settings(|c| c.ui.default_project = "name:elsewhere".into());
    let app = seed
        .meta(|meta, ids| {
            let own = meta.sessions.get_mut(&ids["Rows"]).unwrap();
            (own.promoted, own.archived_at_ms) = (true, Some(NOW_MS.unsigned_abs()));
        })
        .size(TALL)
        .start();
    let s = app.rt.state.session();
    assert!(s.filters.project.is_some(), "its fold is there to see, so it filters the list to something");
    assert_eq!((s.visible_len(), s.archived_len()), (0, 1));
    for menu in [Menu::Project, Menu::DefaultProject] {
        assert!(s.menu_items(menu).iter().any(|i| i.label == "elsewhere"), "{menu:?}");
    }
}
