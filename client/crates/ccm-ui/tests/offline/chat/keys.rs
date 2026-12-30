//! The stop keys between turns: with Claude's turn over and its background task still running (the row's dot says so),
//! Esc in the box hides it, and neither Esc, ⌃C nor ⌘. sends the CLI an interrupt, which would cancel that work. The
//! recorded `background` trace ends its turn with a `sleep 6` task still running and is held before the task ends.

use ccm_domain::machines::focus::escape::{KeyFocus, TurnActivity};
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime};

use super::{HOSTED, enter, on_wire, show};
use crate::support::{CMD, INTERRUPT, Replay, Seed, click, elements, escape, press, type_text};

fn ctrl_c(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Text("c".into()), Mods { ctrl: true, ..Mods::default() });
}

#[test]
fn keys_between_turns_leave_claudes_background_task_alone() {
    let play = Replay::new("claude-wire/background").hold("task", "\"subtype\":\"task_updated\"");
    let mut app = Seed::new().replay(HOSTED, play).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Start the dev server in the background.");
    enter(&mut app.rt);
    app.hold("task");
    let row = app.row(HOSTED);
    let dot = |rt: &Runtime<WindowShell>| elements(rt).label_in(&row, "status").map(str::to_owned);
    app.pump_until("the turn over, its task running in background", |rt| {
        rt.state.session().turn() == TurnActivity::Idle && dot(rt).as_deref() == Some("background")
    });
    click(&mut app.rt, "composer");
    escape(&mut app.rt);
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Body, "Esc hides the box");
    escape(&mut app.rt);
    click(&mut app.rt, "composer");
    ctrl_c(&mut app.rt);
    press(&mut app.rt, Key::Command('.'), CMD);
    assert_eq!(on_wire(&mut app, HOSTED, INTERRUPT), 0, "no key stopped the background task");
    app.release("task");
}
