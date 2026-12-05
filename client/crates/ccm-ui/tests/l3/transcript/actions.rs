//! A turn's actions through Rune's real input: the head's ⋯ shows only while its row is hovered and takes no press while hidden, and sits
//! in its head a gap over the prompt's bubble or the reply's blocks; its menu and a right-click's (`No actions` on a turn that is neither a
//! prompt nor a reply) close on Escape; Bookmark and Remove bookmark round trip into the head's `⚑` and the lane; `copy id` copies the head
//! uuid; and Fork from here opens the fork in the window that asked, and only there, tagged as its source.

use ccm_core::Command;
use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::machines::focus::escape::OverlayKind;
use ccm_ui::State;
use ccm_ui::state::turn_menu::more_key;
use rune::Runtime;

use super::{first_idle, idle_with, opened, reply, turn, user};
use crate::support::{NARROW, SCALE, click, elements, escape, frames, rect, rect_in, right_click, second_window, sent, settle, sid};

/// A prompt, a reply whose fork line is past its head (`a1r`, as a tool result's would be), a system line and a reply
/// whose lines are `a2` and `a2b`.
fn turns() -> Vec<Turn> {
    let mut called = reply("a1", "Hello.");
    called.uuids.push("a1r".into());
    called.fork_uuid = Some("a1r".into());
    let mut merged = reply("a2", "Two lines, one turn.");
    merged.uuids.push("a2b".into());
    vec![user("u1", "Hi."), called, turn("s1", TurnKind::System { text: "A system line.".into() }), merged]
}

fn window() -> Runtime<State> {
    opened(idle_with(turns()), first_idle(), ccm_ui::tokens::WINDOW).1
}

/// The actions' drawn opacity in row `row`.
fn shown(rt: &Runtime<State>, row: &str) -> f32 {
    let all = rt.elements();
    let Some(scope) = all.iter().find(|e| e.key.as_deref() == Some(row) && !e.exiting) else { panic!("no {row}") };
    let inside = format!("{}/", scope.path);
    let found = all.iter().find(|e| e.path.starts_with(&inside) && e.key.as_deref() == Some("actions"));
    let Some(e) = found else { panic!("no actions in {row}") };
    e.opacity
}

/// Moves the pointer over row `row`'s head and lets its hover land.
fn hover(rt: &mut Runtime<State>, row: &str) {
    let [x, y, w, _] = rect_in(rt, row, "head");
    rt.pointer_move(x + w / 2.0, y + 2.0);
    rt.frame(0.0);
}

/// The open turn menu's item keys and labels.
fn items(rt: &Runtime<State>) -> Vec<String> {
    elements(rt).texts_under("turn-menu").into_iter().map(str::to_owned).collect()
}

#[test]
fn the_more_button_shows_only_while_its_turn_is_hovered_and_takes_no_press_hidden() {
    let mut rt = window();
    assert_eq!(shown(&rt, "turn:a1"), 0.0, "hidden at rest");
    let [x, y, w, h] = rect(&rt, &more_key("turn:a1"));
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.0);
    assert!(rt.state.turn_menu().is_none(), "a hidden ⋯ takes no press");
    hover(&mut rt, "turn:a1");
    assert_eq!(shown(&rt, "turn:a1"), 1.0, "shown while its row is hovered");
    assert_eq!(shown(&rt, "turn:u1"), 0.0, "and no other row's");
    click(&mut rt, &more_key("turn:a1"));
    assert_eq!(items(&rt), ["Fork from here", "Bookmark", "Copy as image"]);
    escape(&mut rt);
    assert!(!elements(&rt).has("turn-menu"), "Escape closes it");
}

/// The head keeps the strip's height at rest, so the bordered buttons sit inside it with its gap (`mb-1`) clear above
/// the prompt's bubble or the reply's first block, and showing them moves nothing.
#[test]
fn hover_actions_sit_in_their_head_a_gap_over_the_body_and_move_nothing() {
    let mut rt = window();
    let gap = ccm_ui::tokens::theme(rt.state.config(), true).chat().head;
    for (row, body) in [("turn:u1", "bubble"), ("turn:a1", "blocks")] {
        let rest = rect_in(&rt, row, body);
        hover(&mut rt, row);
        assert_eq!(shown(&rt, row), 1.0, "{row}'s actions show");
        let head = rect_in(&rt, row, "head");
        for button in ["copy-id".to_owned(), more_key(row)] {
            let [_, y, _, h] = rect_in(&rt, row, &button);
            assert!(y >= head[1] - 0.5, "{row}'s {button} at {y} rises above its head at {}", head[1]);
            let clear = rest[1] - (y + h);
            assert!(clear >= gap - 0.5, "{row}'s {button} ends {clear} over its {body}, under the head's gap {gap}");
        }
        assert_eq!(rect_in(&rt, row, body), rest, "showing {row}'s actions moves its {body}");
    }
}

#[test]
fn a_right_click_opens_a_turns_menu_and_a_system_line_has_no_actions() {
    let mut rt = window();
    right_click(&mut rt, "turn:u1");
    assert_eq!(items(&rt), ["Fork from here", "Bookmark", "Copy as image"]);
    escape(&mut rt);
    assert!(!elements(&rt).has("turn-menu"));
    right_click(&mut rt, "turn:s1");
    assert_eq!(items(&rt), ["No actions"]);
}

#[test]
fn bookmark_and_remove_bookmark_round_trip_through_the_head_and_the_lane() {
    let mut rt = window();
    right_click(&mut rt, "turn:a2");
    click(&mut rt, "turn-bookmark");
    settle(&mut rt);
    let marks = |rt: &Runtime<State>| {
        let all = rt.state.data().meta.sessions.get(first_idle()).map(|m| m.bookmarks.clone()).unwrap_or_default();
        all.into_iter().filter(|b| b.starts_with("a2")).collect::<Vec<_>>()
    };
    assert_eq!(marks(&rt), ["a2"], "the head uuid");
    assert!(elements(&rt).has("mark-lane"), "a ⚑ tick at once");
    assert_eq!(rt.state.transcript_view().lane().iter().filter(|m| m.bookmarked).count(), 1);
    assert!(elements(&rt).texts_under("turn:a2").contains(&"⚑"), "and a ⚑ in its head");
    rt.state
        .shared()
        .send(Command::Meta(ccm_domain::backend::MetaCommand::ToggleBookmark { session: sid(first_idle()), message: "a2b".into() }));
    settle(&mut rt);
    right_click(&mut rt, "turn:a2");
    assert_eq!(items(&rt), ["Fork from here", "Remove bookmark", "Copy as image"]);
    click(&mut rt, "turn-bookmark");
    settle(&mut rt);
    assert!(marks(&rt).is_empty(), "one Remove clears every line's bookmark: {:?}", marks(&rt));
    assert!(!elements(&rt).has("mark-lane"));
}

#[test]
fn copy_id_draws_in_the_accent_under_the_pointer() {
    let mut rt = window();
    hover(&mut rt, "turn:a2");
    let says = |rt: &Runtime<State>| {
        let all = rt.elements();
        let under = |e: &&rune::ElementInfo| !e.exiting && e.path.contains("/turn:a2/") && e.path.contains("/copy-id/");
        all.iter().filter(under).find(|e| e.text.is_some()).and_then(|e| e.text_color)
    };
    let p = ccm_ui::tokens::palette(true);
    assert_eq!(says(&rt), Some(p.muted), "dim at rest");
    let [x, y, w, h] = rect_in(&rt, "turn:a2", "copy-id");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(&mut rt);
    assert_eq!(says(&rt), Some(p.accent), "in the accent under the pointer");
}

#[test]
fn copy_id_copies_the_head_uuid() {
    let mut rt = window();
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    hover(&mut rt, "turn:a2");
    let [x, y, w, h] = rect_in(&rt, "turn:a2", "copy-id");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.0);
    assert_eq!(board.content().map(|c| c.text().to_owned()).as_deref(), Some("a2"));
    assert!(elements(&rt).texts_under("turn:a2").contains(&"copied ✓"));
}

/// Fork from here on `turn:a1`, its menu opened by `menu`, in one of two windows on the session: the fork opens in the
/// asking window alone, tagged as its source.
fn fork_in_one_of_two_windows(menu: fn(&mut Runtime<State>)) {
    let mut d = idle_with(turns());
    let tags = vec!["infra".to_owned()];
    d.meta.sessions.insert(first_idle().to_owned(), SessionMeta { tags: tags.clone(), ..SessionMeta::default() });
    let (backend, mut rt) = opened(d, first_idle(), ccm_ui::tokens::WINDOW);
    let (_, mut other) = second_window(&rt, Some(sid(first_idle())));
    settle(&mut other);
    menu(&mut rt);
    click(&mut rt, "turn-fork");
    let forks = sent(&backend, |c| match c {
        Command::Fork { session, at_message, .. } => Some((session.to_string(), at_message)),
        _ => None,
    });
    assert_eq!(forks, [(first_idle().to_owned(), "a1r".to_owned())], "at the turn's fork line, past its head");
    for _ in 0..4 {
        frames(&mut [&mut rt, &mut other]);
    }
    settle(&mut rt);
    let made = rt.state.active_id().cloned().unwrap_or_else(|| panic!("nothing open"));
    assert_ne!(made.as_str(), first_idle(), "the asking window opened the fork");
    assert_eq!(other.state.active_id().map(|s| s.as_str()), Some(first_idle()), "the other window stays");
    assert_eq!(rt.state.data().meta.sessions.get(made.as_str()).map(|m| m.tags.clone()), Some(tags), "its source's tags");
    assert!(elements(&rt).has("fork-banner"), "✓ New session created");
    assert!(elements(&rt).texts_under("fork-banner").iter().any(|t| t.contains(made.as_str())), "with its resume command");
    assert!(!elements(&other).has("fork-banner"), "the other window says nothing of it");
    click(&mut rt, "fork-dismiss");
    assert!(!elements(&rt).has("fork-banner"));
}

#[test]
fn fork_from_here_opens_the_fork_in_the_asking_window_alone_with_its_sources_tags() {
    fork_in_one_of_two_windows(|rt| {
        hover(rt, "turn:a1");
        click(rt, &more_key("turn:a1"));
    });
}

#[test]
fn fork_from_the_right_click_menu_opens_the_fork_in_the_asking_window_alone() {
    fork_in_one_of_two_windows(|rt| right_click(rt, "turn:a1"));
}

#[test]
fn two_windows_forking_one_session_at_once_each_open_their_own_fork() {
    let (_backend, mut rt) = opened(idle_with(turns()), first_idle(), ccm_ui::tokens::WINDOW);
    let (_, mut other) = second_window(&rt, Some(sid(first_idle())));
    settle(&mut other);
    // Both ask before either hears an answer, so both answers land in one drain.
    rt.update(|s, _| s.fork_from("turn:a1"));
    other.update(|s, _| s.fork_from("turn:u1"));
    for _ in 0..4 {
        frames(&mut [&mut rt, &mut other]);
    }
    settle(&mut rt);
    settle(&mut other);
    let (mine, theirs) = (rt.state.active_id().cloned(), other.state.active_id().cloned());
    assert!(mine.as_ref().is_some_and(|m| m.as_str() != first_idle()), "{mine:?}");
    assert!(theirs.as_ref().is_some_and(|t| t.as_str() != first_idle()), "{theirs:?}");
    assert_ne!(mine, theirs, "each window opened the fork it asked for");
    let cut = |rt: &Runtime<State>| rt.state.transcript().map(|t| t.turns.len());
    assert_eq!((cut(&rt), cut(&other)), (Some(2), Some(1)), "a1's fork ends at its reply, u1's at the prompt");
}

#[test]
fn a_forks_failure_shows_in_the_asking_window_alone() {
    let mut gone = turns();
    gone[1].fork_uuid = Some("gone".into());
    let (_backend, mut rt) = opened(idle_with(gone), first_idle(), ccm_ui::tokens::WINDOW);
    let (_, mut other) = second_window(&rt, Some(sid(first_idle())));
    right_click(&mut rt, "turn:a1");
    click(&mut rt, "turn-fork");
    for _ in 0..4 {
        frames(&mut [&mut rt, &mut other]);
    }
    settle(&mut rt);
    settle(&mut other);
    let says = elements(&rt).text("fork-error").map(str::to_owned);
    assert!(says.as_deref().is_some_and(|s| s.contains("gone")), "{says:?}");
    assert_eq!(rt.state.active_id().map(|s| s.as_str()), Some(first_idle()), "nothing opened");
    let tree = elements(&other);
    assert!(!tree.has("fork-error") && !tree.has("load-error"), "the other window shows nothing of it");
}

/// The ⋯ sits in the row's memoised body, which a width change keeps: its menu reads the column's width when it opens,
/// as a right-click's does, so Copy as image draws the turn as wide as it shows.
#[test]
fn the_more_menu_after_a_width_change_copies_at_the_columns_width_now() {
    let mut rt = window();
    rt.set_viewport(NARROW, SCALE);
    settle(&mut rt);
    hover(&mut rt, "turn:a1");
    click(&mut rt, &more_key("turn:a1"));
    let Some(more) = rt.state.turn_menu().map(|m| m.look) else { panic!("no menu") };
    escape(&mut rt);
    right_click(&mut rt, "turn:a1");
    let Some(point) = rt.state.turn_menu().map(|m| m.look) else { panic!("no menu") };
    assert_eq!(more, point, "both menus copy in the look the transcript draws in now");
    let column = rect(&rt, "reading-column")[2];
    assert!((more.text_w - column).abs() < 0.5, "the copy is {} wide where the column is {column}", more.text_w);
}

/// A turn's menu and an image over the window name the shown session's rows and images: another session shown
/// (here from outside the window, as a fork's answer does) closes them, so no unseen modal takes the next Escape.
#[test]
fn showing_another_session_closes_the_turn_menu_and_the_lightbox() {
    let mut rt = window();
    right_click(&mut rt, "turn:a1");
    assert!(rt.state.turn_menu().is_some());
    rt.state.select(&sid(ccm_core::fake::SESSION_IDS[1]));
    settle(&mut rt);
    assert!(rt.state.turn_menu().is_none(), "the menu closed with its transcript");

    rt.state.select(&sid(first_idle()));
    settle(&mut rt);
    rt.state.open_image(1);
    rt.state.select(&sid(ccm_core::fake::SESSION_IDS[1]));
    settle(&mut rt);
    assert!(!elements(&rt).has("lightbox-scrim"));
    let modal = rt.state.esc_snapshot().overlays.into_iter().any(|o| o.kind == OverlayKind::Modal);
    assert!(!modal, "nothing modal is left to take Escape");
}
