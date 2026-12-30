//! Regenerate title's picture cases: the open row's menu with the item under Rename; a title out, the row and header
//! saying so still with their names muted and the menu opened again over the disabled item; and the danger line a
//! signed-out Claude leaves on the row and header.

use ccm_ui::state::catalog::Retitle;

use super::Case;
use crate::support::{Replay, Seed, TestApp, click, inbox, reveal, right_click, settle};

pub const CASES: [Case; 3] = [
    Case { name: "row-menu-regenerate", seed: inbox, setup: menu, shows: &["row-menu", "action-regenerate-title"], sidebar: true },
    Case {
        name: "row-retitle-asking",
        seed: held,
        setup: asking,
        shows: &["title-status", "session-title-status", "action-regenerate-title"],
        sidebar: true,
    },
    Case { name: "row-retitle-failed", seed: signed_out, setup: failed, shows: &["title-status", "session-title-status"], sidebar: true },
];

const ROW: &str = "inbox/discovery";
const HOLD: &str = "title";

fn held() -> Seed {
    inbox().replay_any(Replay::new("claude-wire/regenerate-title").hold(HOLD, "\"title\":\"Rune"))
}

fn signed_out() -> Seed {
    inbox().replay_any(Replay::new("claude-wire/regenerate-title-signed-out"))
}

/// The open row, its menu opened by a right-click.
fn menu(app: &mut TestApp, _: (f32, f32)) {
    let row = app.row(ROW);
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
    settle(&mut app.rt);
}

fn regenerate(app: &mut TestApp) -> String {
    let row = app.row(ROW);
    menu(app, (0.0, 0.0));
    click(&mut app.rt, "action-regenerate-title");
    row
}

/// A title out for the open row, held before its answer, and the row's menu opened again.
fn asking(app: &mut TestApp, _: (f32, f32)) {
    let row = regenerate(app);
    app.hold(HOLD);
    right_click(&mut app.rt, &row);
    settle(&mut app.rt);
}

/// The open row's title asked of a signed-out Claude.
fn failed(app: &mut TestApp, _: (f32, f32)) {
    regenerate(app);
    let id = app.sid(ROW);
    app.pump_until("the failure", |rt| matches!(rt.state.session().data().retitle(&id), Some(Retitle::Failed(_))));
    settle(&mut app.rt);
}
