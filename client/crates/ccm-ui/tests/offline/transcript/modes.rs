//! A mode switch keeps the reader's place: scrolled up, the row at the top of the view stays where it is while the rows
//! around it open or close; at the bottom, the view stays at the bottom; and a jump the mode missed lands once a mode
//! draws its message.

use ccm_ui::WindowShell;
use rune::Runtime;

use ccm_domain::backend::transcript::TurnKind;

use super::{at_bottom, drawn_rows, long, opened, viewport, wheel};
use crate::support::{Seed, settle};

/// A turn Conversation leaves out: `claude-subagent-badges`' task notification.
fn hidden(kind: &TurnKind) -> bool {
    matches!(kind, TurnKind::TaskNotification { .. })
}

/// The first row the viewport shows, and its top below the viewport's.
fn top(rt: &Runtime<WindowShell>) -> (String, f32) {
    let [_, y, _, _] = viewport(rt);
    let Some((key, rect)) = drawn_rows(rt).into_iter().find(|(_, r)| r[1] + r[3] > y) else { panic!("no rows drawn") };
    (key, rect[1] - y)
}

/// Row `key`'s top below the viewport's, while it is drawn.
fn top_of(rt: &Runtime<WindowShell>, key: &str) -> Option<f32> {
    let [_, y, _, _] = viewport(rt);
    drawn_rows(rt).into_iter().find(|(k, _)| k == key).map(|(_, r)| r[1] - y)
}

#[test]
fn a_mode_switch_keeps_the_row_at_the_top_of_the_view_in_place() {
    let mut app = long();
    let rt = &mut app.rt;
    for _ in 0..6 {
        wheel(rt, 700.0);
    }
    let (key, at) = top(rt);
    rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(rt);
    let now = top_of(rt, &key).unwrap_or_else(|| panic!("{key} left the view"));
    assert!((now - at).abs() <= 0.5, "{key} sat {at} below the top and now {now}");
    assert_eq!(rt.paint_keep_mismatches(), 0);
}

#[test]
fn a_mode_switch_at_the_bottom_stays_at_the_bottom() {
    let mut app = long();
    let rt = &mut app.rt;
    assert!(at_bottom(rt));
    rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(rt);
    assert!(at_bottom(rt), "Everything's taller rows leave the bottom in view");
    rt.update(|s, _| s.session_mut().set_mode("conversation"));
    settle(rt);
    assert!(at_bottom(rt));
}

/// A jump the mode missed looks again when the mode changes: a mode that draws the message lands on it and the banner
/// goes, rather than naming a mode that draws it. `claude-subagent-badges`' task notification, bookmarked, is the
/// message Conversation hides.
#[test]
fn a_jump_the_mode_missed_lands_once_another_mode_draws_its_message() {
    let mut app = opened(Seed::new(), "claude-subagent-badges");
    let tv = app.rt.state.session().transcript_view();
    let note = tv.turns().iter().find(|t| hidden(&t.kind)).map(|t| t.uuid.clone()).unwrap_or_else(|| panic!("no task notification"));
    let session = app.sid("claude-subagent-badges");
    let toggle = ccm_domain::backend::MetaCommand::ToggleBookmark { session, message: note };
    app.rt.state.shared().send(ccm_core::Command::Meta(toggle));
    app.pump_until("the notification's mark", |rt| !rt.state.session().transcript_view().lane().is_empty());
    let rt = &mut app.rt;
    rt.update(|s, _| s.session_mut().set_mode("conversation"));
    settle(rt);
    let tv = rt.state.session().transcript_view();
    let Some(target) = tv.lane().iter().find(|m| m.hidden).map(|m| m.target.clone()) else { panic!("no hidden mark") };
    rt.update(|s, _| s.session_mut().jump_to_mark(target.clone()));
    settle(rt);
    assert!(rt.state.session().transcript_view().miss().is_some(), "Conversation hides it");

    rt.update(|s, _| s.session_mut().set_mode("everything"));
    settle(rt);
    let tv = rt.state.session().transcript_view();
    assert_eq!(tv.miss(), None, "Everything draws it: no banner");
    let landed = tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone());
    assert_eq!(landed, Some(target), "the jump lands on it");
}
