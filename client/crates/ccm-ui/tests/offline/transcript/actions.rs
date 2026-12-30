//! A turn's actions through Rune's real input: the head's ⋯ shows only while its row is hovered and takes no press while hidden, and sits
//! in its head a gap over the prompt's bubble or the reply's blocks; its menu and a right-click's (`No actions` on a turn that is neither a
//! prompt nor a reply) close on Escape; Bookmark and Remove bookmark round trip into the head's `⚑` and the lane; `copy id` copies the head
//! uuid; and Fork from here opens the fork in the window that asked, and only there, tagged as its source.

use ccm_core::Command;
use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::backend::transcript::TurnKind;
use ccm_domain::machines::focus::escape::OverlayKind;
use ccm_ui::WindowShell;
use ccm_ui::state::turn_menu::more_key;
use rune::Runtime;

use super::{open, opened};
use crate::support::{
    NARROW, SCALE, Seed, TestApp, click, elements, escape, frames, prompt, reading_column, rect, rect_in, reply, right_click, settle,
};
use crate::test_app::session_file;

/// `inbox/discovery`: a prompt, then a reply headed by its Read call whose fork line is its closing text, past the head.
const SESSION: &str = "inbox/discovery";

fn window() -> TestApp {
    opened(Seed::new(), SESSION)
}

/// The prompt's row and the reply's.
fn rows() -> (String, String) {
    (format!("turn:{}", prompt(SESSION, 0)), format!("turn:{}", reply(SESSION, 0)))
}

/// The actions' drawn opacity in row `row`.
fn shown(rt: &Runtime<WindowShell>, row: &str) -> f32 {
    let all = rt.elements();
    let Some(scope) = all.iter().find(|e| e.key.as_deref() == Some(row) && !e.exiting) else { panic!("no {row}") };
    let inside = format!("{}/", scope.path);
    let found = all.iter().find(|e| e.path.starts_with(&inside) && e.key.as_deref() == Some("actions"));
    let Some(e) = found else { panic!("no actions in {row}") };
    e.opacity
}

/// Moves the pointer over row `row`'s head and lets its hover land.
fn hover(rt: &mut Runtime<WindowShell>, row: &str) {
    let [x, y, w, _] = rect_in(rt, row, "head");
    rt.pointer_move(x + w / 2.0, y + 2.0);
    rt.frame(0.0);
}

/// The open turn menu's item keys and labels.
fn items(rt: &Runtime<WindowShell>) -> Vec<String> {
    elements(rt).texts_under("turn-menu").into_iter().map(str::to_owned).collect()
}

#[test]
fn the_more_button_shows_only_while_its_turn_is_hovered_and_takes_no_press_hidden() {
    let mut app = window();
    let (u1, a1) = rows();
    let rt = &mut app.rt;
    assert_eq!(shown(rt, &a1), 0.0, "hidden at rest");
    let [x, y, w, h] = rect(rt, &more_key(&a1));
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.0);
    assert!(rt.state.session().turn_menu().is_none(), "a hidden ⋯ takes no press");
    hover(rt, &a1);
    assert_eq!(shown(rt, &a1), 1.0, "shown while its row is hovered");
    assert_eq!(shown(rt, &u1), 0.0, "and no other row's");
    click(rt, &more_key(&a1));
    assert_eq!(items(rt), ["Fork from here", "Bookmark", "Copy as image"]);
    escape(rt);
    assert!(!elements(rt).has("turn-menu"), "Escape closes it");
}

/// The head keeps the strip's height at rest, so the bordered buttons sit inside it with its gap (`mb-1`) clear above
/// the prompt's bubble or the reply's first block, and showing them moves nothing.
#[test]
fn hover_actions_sit_in_their_head_a_gap_over_the_body_and_move_nothing() {
    let mut app = window();
    let (u1, a1) = rows();
    let rt = &mut app.rt;
    let gap = ccm_ui::tokens::theme(rt.state.session().config(), true).chat().head;
    for (row, body) in [(u1.as_str(), "bubble"), (a1.as_str(), "blocks")] {
        let rest = rect_in(rt, row, body);
        hover(rt, row);
        assert_eq!(shown(rt, row), 1.0, "{row}'s actions show");
        let head = rect_in(rt, row, "head");
        for button in ["copy-id".to_owned(), more_key(row)] {
            let [_, y, _, h] = rect_in(rt, row, &button);
            assert!(y >= head[1] - 0.5, "{row}'s {button} at {y} rises above its head at {}", head[1]);
            let clear = rest[1] - (y + h);
            assert!(clear >= gap - 0.5, "{row}'s {button} ends {clear} over its {body}, under the head's gap {gap}");
        }
        assert_eq!(rect_in(rt, row, body), rest, "showing {row}'s actions moves its {body}");
    }
}

#[test]
fn a_right_click_opens_a_turns_menu_and_a_system_line_has_no_actions() {
    let mut app = window();
    let (u1, _) = rows();
    right_click(&mut app.rt, &u1);
    assert_eq!(items(&app.rt), ["Fork from here", "Bookmark", "Copy as image"]);
    escape(&mut app.rt);
    assert!(!elements(&app.rt).has("turn-menu"));
    open(&mut app, "rich");
    let neither = |k: &TurnKind| !matches!(k, TurnKind::User { .. } | TurnKind::Assistant { .. });
    let system = app.rt.state.session().transcript_view().turns().iter().find(|t| neither(&t.kind)).map(|t| t.uuid.clone());
    let Some(system) = system else { panic!("rich holds a compaction") };
    let key = format!("turn:{system}");
    crate::support::reveal_turn(&mut app.rt, &key);
    right_click(&mut app.rt, &key);
    assert_eq!(items(&app.rt), ["No actions"]);
}

#[test]
fn bookmark_and_remove_bookmark_round_trip_through_the_head_and_the_lane() {
    let mut app = window();
    let (_, a1) = rows();
    let session = app.sid(SESSION);
    let Some(turn) = app.rt.state.session().transcript_view().turns().iter().find(|t| format!("turn:{}", t.uuid) == a1).cloned() else {
        panic!("no reply")
    };
    let (head, line) = (turn.uuid.clone(), turn.uuids.iter().find(|u| **u != turn.uuid).cloned().unwrap_or_default());
    right_click(&mut app.rt, &a1);
    click(&mut app.rt, "turn-bookmark");
    let marks = |rt: &Runtime<WindowShell>| {
        let all = rt.state.session().data().meta.sessions.get(session.as_str()).map(|m| m.bookmarks.clone()).unwrap_or_default();
        all.into_iter().filter(|b| turn.uuids.contains(b)).collect::<Vec<_>>()
    };
    app.pump_until("the bookmark", |rt| !marks(rt).is_empty());
    settle(&mut app.rt);
    assert_eq!(marks(&app.rt), [head], "the head uuid");
    assert!(elements(&app.rt).has("mark-lane"), "a ⚑ tick at once");
    assert_eq!(app.rt.state.session().transcript_view().lane().iter().filter(|m| m.bookmarked).count(), 1);
    assert!(elements(&app.rt).texts_under(&a1).contains(&"⚑"), "and a ⚑ in its head");
    app.rt.state.shared().send(Command::Meta(ccm_domain::backend::MetaCommand::ToggleBookmark { session: session.clone(), message: line }));
    app.pump_until("the second line's bookmark", |rt| marks(rt).len() == 2);
    right_click(&mut app.rt, &a1);
    assert_eq!(items(&app.rt), ["Fork from here", "Remove bookmark", "Copy as image"]);
    click(&mut app.rt, "turn-bookmark");
    app.pump_until("no bookmark", |rt| marks(rt).is_empty());
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("mark-lane"), "one Remove clears every line's bookmark");
}

#[test]
fn copy_id_draws_in_the_accent_under_the_pointer() {
    let mut app = window();
    let (_, a2) = rows();
    let rt = &mut app.rt;
    hover(rt, &a2);
    let says = |rt: &Runtime<WindowShell>| {
        let all = rt.elements();
        let under = |e: &&rune::ElementInfo| !e.exiting && e.path.contains(&format!("/{a2}/")) && e.path.contains("/copy-id/");
        all.iter().filter(under).find(|e| e.text.is_some()).and_then(|e| e.text_color)
    };
    let p = ccm_ui::tokens::palette(true);
    assert_eq!(says(rt), Some(p.muted), "dim at rest");
    let [x, y, w, h] = rect_in(rt, &a2, "copy-id");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(rt);
    assert_eq!(says(rt), Some(p.accent), "in the accent under the pointer");
}

#[test]
fn copy_id_copies_the_head_uuid() {
    let mut app = window();
    let (_, a2) = rows();
    let head = reply(SESSION, 0);
    let rt = &mut app.rt;
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    hover(rt, &a2);
    let [x, y, w, h] = rect_in(rt, &a2, "copy-id");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.0);
    assert_eq!(board.content().map(|c| c.text().to_owned()), Some(head));
    assert!(elements(rt).texts_under(&a2).contains(&"copied ✓"));
}

/// Frames both windows until the asking one shows a session other than `from`: the fork it asked for.
fn forked(app: &mut TestApp, other: &mut Runtime<WindowShell>, from: &str) -> ccm_domain::SessionId {
    app.pump_with(&mut [other], "the fork", |rt, _| {
        rt.state.session().active_id().is_some_and(|s| s.as_str() != from) && !rt.state.session().transcript_view().turns().is_empty()
    });
    settle(&mut app.rt);
    app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("nothing open"))
}

/// Fork from here on the reply, its menu opened by `menu`, in one of two windows on the session: the fork opens in the
/// asking window alone, tagged as its source, cut at the reply's fork line, with no notice over its rows.
fn fork_in_one_of_two_windows(menu: fn(&mut Runtime<WindowShell>, &str)) {
    let tags = vec!["infra".to_owned()];
    let tagged = tags.clone();
    let seed = Seed::new().copied().meta(move |m, ids| {
        m.sessions.insert(ids[SESSION].clone(), SessionMeta { tags: tagged, ..SessionMeta::default() });
    });
    let mut app = opened(seed, SESSION);
    let (from, (_, a1)) = (app.id(SESSION).to_owned(), rows());
    let (_, mut other) = app.second_window(Some(app.sid(SESSION)));
    app.pump_with(&mut [&mut other], "the second window's transcript", |_, others| {
        !others[0].state.session().transcript_view().turns().is_empty()
    });
    settle(&mut other);
    menu(&mut app.rt, &a1);
    click(&mut app.rt, "turn-fork");
    let made = forked(&mut app, &mut other, &from);
    let cut = app.rt.state.session().transcript().map(|t| t.turns.len());
    assert_eq!(cut, Some(2), "at the reply's fork line: the prompt and the whole reply");
    assert_eq!(other.state.session().active_id().map(|s| s.as_str()), Some(from.as_str()), "the other window stays");
    let config = app.config.clone();
    let has_tags = |_: &Runtime<WindowShell>| {
        let doc = ccm_core::persist::MetaStore::new(config.meta_json()).load().map(|s| s.doc).unwrap_or_default();
        doc.sessions.get(made.as_str()).is_some_and(|m| m.tags == tags)
    };
    app.pump_until("its source's tags", has_tags);
    let tree = elements(&app.rt);
    assert!(tree.has(&format!("open:{from}")), "the fork opens on its own transcript, its cut naming its source");
    assert!(!tree.has("fork-slot"), "and nothing over its first row");
    let said = tree.texts_under("transcript");
    assert!(!said.iter().any(|t| t.contains("New session created") || t.contains("--resume")), "no resume card: {said:?}");
    assert!(!elements(&other).has("fork-slot"), "the other window says nothing of it");
}

#[test]
fn fork_from_here_opens_the_fork_in_the_asking_window_alone_with_its_sources_tags() {
    fork_in_one_of_two_windows(|rt, a1| {
        hover(rt, a1);
        click(rt, &more_key(a1));
    });
}

#[test]
fn fork_from_the_right_click_menu_opens_the_fork_in_the_asking_window_alone() {
    fork_in_one_of_two_windows(right_click);
}

#[test]
fn two_windows_forking_one_session_at_once_each_open_their_own_fork() {
    let mut app = opened(Seed::new().copied(), SESSION);
    let (from, (u1, a1)) = (app.id(SESSION).to_owned(), rows());
    let (_, mut other) = app.second_window(Some(app.sid(SESSION)));
    app.pump_with(&mut [&mut other], "the second window's transcript", |_, others| {
        !others[0].state.session().transcript_view().turns().is_empty()
    });
    settle(&mut other);
    // Both ask before either hears an answer, so both answers land in one drain.
    app.rt.update(|s, _| s.session_mut().fork_from(&a1));
    other.update(|s, _| s.session_mut().fork_from(&u1));
    let opened_fork = |rt: &Runtime<WindowShell>| {
        rt.state.session().active_id().is_some_and(|s| s.as_str() != from) && !rt.state.session().transcript_view().turns().is_empty()
    };
    app.pump_with(&mut [&mut other], "both forks", |rt, others| opened_fork(rt) && opened_fork(others[0]));
    settle(&mut app.rt);
    settle(&mut other);
    let (mine, theirs) = (app.rt.state.session().active_id().cloned(), other.state.session().active_id().cloned());
    assert_ne!(mine, theirs, "each window opened the fork it asked for");
    let cut = |rt: &Runtime<WindowShell>| rt.state.session().transcript().map(|t| t.turns.len());
    assert_eq!((cut(&app.rt), cut(&other)), (Some(2), Some(1)), "the reply's fork ends at its reply, the prompt's at the prompt");
}

/// The session's project folder is read-only, so the fork cannot write its copy.
#[test]
fn a_forks_failure_shows_in_the_asking_window_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mut app = opened(Seed::new().copied(), SESSION);
    let (from, (_, a1)) = (app.id(SESSION).to_owned(), rows());
    let (_, mut other) = app.second_window(Some(app.sid(SESSION)));
    let folder = session_file(&app.root, &from).parent().map(std::path::Path::to_path_buf).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    right_click(&mut app.rt, &a1);
    click(&mut app.rt, "turn-fork");
    app.pump_with(&mut [&mut other], "the fork's failure", |rt, _| elements(rt).has("fork-error"));
    for _ in 0..4 {
        frames(&mut [&mut app.rt, &mut other]);
    }
    let says = elements(&app.rt).text("fork-error").map(str::to_owned);
    assert!(says.as_deref().is_some_and(|s| !s.is_empty()), "{says:?}");
    assert_eq!(app.rt.state.session().active_id().map(|s| s.as_str()), Some(from.as_str()), "nothing opened");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let tree = elements(&other);
    assert!(!tree.has("fork-error") && !tree.has("load-error"), "the other window shows nothing of it");
}

/// The ⋯ sits in the row's memoised body, which a width change keeps: its menu reads the column's width when it opens,
/// as a right-click's does, so Copy as image draws the turn as wide as it shows.
#[test]
fn the_more_menu_after_a_width_change_copies_at_the_columns_width_now() {
    let mut app = window();
    let (_, a1) = rows();
    let rt = &mut app.rt;
    rt.set_viewport(NARROW, SCALE);
    settle(rt);
    hover(rt, &a1);
    click(rt, &more_key(&a1));
    let Some(more) = rt.state.session().turn_menu().map(|m| m.look) else { panic!("no menu") };
    escape(rt);
    right_click(rt, &a1);
    let Some(point) = rt.state.session().turn_menu().map(|m| m.look) else { panic!("no menu") };
    assert_eq!(more, point, "both menus copy in the look the transcript draws in now");
    let column = reading_column(rt)[2];
    assert!((more.text_w - column).abs() < 0.5, "the copy is {} wide where the column is {column}", more.text_w);
}

/// A turn's menu and an image over the window name the shown session's rows and images: another session shown
/// (here from outside the window, as a fork's answer does) closes them, so no unseen modal takes the next Escape.
#[test]
fn showing_another_session_closes_the_turn_menu_and_the_lightbox() {
    let mut app = window();
    let ((_, a1), here, there) = (rows(), app.sid(SESSION), app.sid("inbox/login"));
    let rt = &mut app.rt;
    right_click(rt, &a1);
    assert!(rt.state.session().turn_menu().is_some());
    rt.state.session_mut().select(&there);
    settle(rt);
    assert!(rt.state.session().turn_menu().is_none(), "the menu closed with its transcript");

    rt.state.session_mut().select(&here);
    settle(rt);
    rt.state.session_mut().open_image(1);
    rt.state.session_mut().select(&there);
    settle(rt);
    assert!(!elements(rt).has("lightbox-scrim"));
    let modal = rt.state.session().esc_snapshot().overlays.into_iter().any(|o| o.kind == OverlayKind::Modal);
    assert!(!modal, "nothing modal is left to take Escape");
}
