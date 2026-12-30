//! The lane's, the banners' and the turn actions' picture cases: the 2,000-turn session scrolled up with its mark lane
//! beside the scroll; a fork whose reply it was cut after is far taller than the window, landed by its origin tick on the
//! origin divider at the reply's end; `rewound-branch` shown at its rewound branch under the frozen banner; a jump to a message
//! Conversation hides, under its banner; a reply's right-click menu; and a reply's and a prompt's hover actions over
//! their heads.

use ccm_core::Command;
use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::transcript::TurnKind;
use ccm_ui::WindowShell;
use rune::Runtime;

use super::transcript::{long_seed, open, up};
use super::{Case, plain};
use crate::support::{Seed, TestApp, click, prompt, rect_in, right_click, settle};
use crate::test_app::fixtures::tall_fork_origin;

pub const CASES: [Case; 7] = [
    Case { name: "lane-long", seed: long_seed, setup: lane, shows: &["mark-lane", "jump-latest"], sidebar: false },
    Case { name: "lane-fork-origin", seed: tall_fork, setup: fork_origin, shows: &["mark-lane", "tick-0"], sidebar: false },
    Case { name: "branch-frozen", seed: plain, setup: branch, shows: &["branch-banner"], sidebar: false },
    Case { name: "miss-hidden", seed: plain, setup: hidden, shows: &["miss-banner"], sidebar: false },
    Case { name: "turn-menu", seed: long_seed, setup: menu, shows: &["turn-menu", "turn-fork"], sidebar: false },
    Case { name: "turn-actions", seed: long_seed, setup: actions, shows: &["actions", "copy-id"], sidebar: false },
    Case { name: "turn-actions-prompt", seed: long_seed, setup: prompt_actions, shows: &["actions", "copy-id", "bubble"], sidebar: false },
];

/// How far `lane-long` wheels up from the end.
const UP: f32 = 6000.0;

/// Bookmarks the open session's turns `pick` names through ToggleBookmark, and frames until the lane holds them.
fn mark(app: &mut TestApp, pick: fn(&TurnKind) -> bool, every: usize) {
    let Some(session) = app.rt.state.session().active_id().cloned() else { panic!("nothing open") };
    let picked: Vec<String> =
        app.rt.state.session().transcript_view().turns().iter().filter(|t| pick(&t.kind)).step_by(every).map(|t| t.uuid.clone()).collect();
    for message in &picked {
        app.rt.state.shared().send(Command::Meta(MetaCommand::ToggleBookmark { session: session.clone(), message: message.clone() }));
    }
    app.pump_until("the marks", |rt| rt.state.session().transcript_view().lane().len() >= picked.len());
    settle(&mut app.rt);
}

/// Every 150th prompt of the 2,000-turn session bookmarked, then wheeled up from the end.
fn lane(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
    mark(app, |k| matches!(k, TurnKind::User { .. }), 150);
    up(app, UP);
}

fn tall_fork() -> Seed {
    Seed::new().copy(tall_fork_origin)
}

/// `lineage-family/fork-a`, its reply grown far taller than the window, from its top, its origin tick pressed.
fn fork_origin(app: &mut TestApp, _: (f32, f32)) {
    open(app, "lineage-family/fork-a");
    app.pump_until("the origin's mark", |rt| rt.state.session().transcript_view().lane().iter().any(|m| m.origin));
    app.rt.update(|s, tx| s.session_mut().jump_top(tx));
    settle(&mut app.rt);
    settle(&mut app.rt);
    click(&mut app.rt, "tick-0");
    settle(&mut app.rt);
}

/// The rewound branch's prompt opened, then shown on its branch.
fn branch(app: &mut TestApp, _: (f32, f32)) {
    open(app, "rewound-branch");
    let id = app.sid("rewound-branch");
    app.rt.state.session_mut().open_at(&id, prompt("rewound-branch", 1));
    settle(&mut app.rt);
    click(&mut app.rt, "miss-branch");
    app.pump_until("the branch view", |rt| {
        rt.state.session().transcript_view().branch().is_some() && !rt.state.session().transcript_view().turns().is_empty()
    });
    settle(&mut app.rt);
}

/// `claude-subagent-badges`' task notification bookmarked, then jumped to in Conversation, which hides it.
fn hidden(app: &mut TestApp, _: (f32, f32)) {
    open(app, "claude-subagent-badges");
    mark(app, |k| matches!(k, TurnKind::TaskNotification { .. }), 1);
    app.rt.update(|s, _| s.session_mut().set_mode("conversation"));
    settle(&mut app.rt);
    let Some(target) = app.rt.state.session().transcript_view().lane().iter().find(|m| m.hidden).map(|m| m.target.clone()) else {
        panic!("no hidden mark")
    };
    app.rt.update(|s, _| s.session_mut().jump_to_mark(target));
    settle(&mut app.rt);
}

/// The last turn of a kind `is` picks that the transcript shows whole.
fn last_shown(rt: &Runtime<WindowShell>, is: fn(&TurnKind) -> bool) -> String {
    let tv = rt.state.session().transcript_view();
    let viewport = crate::support::rect(rt, "transcript-scroll");
    let shown: std::collections::HashSet<String> = rt
        .elements()
        .into_iter()
        .filter(|e| e.rect[1] >= viewport[1] && e.rect[1] + e.rect[3] <= viewport[1] + viewport[3])
        .filter_map(|e| e.key)
        .collect();
    let turns = tv.rows().iter().rev().filter(|r| r.key.starts_with("turn:") && is(&tv.turns()[r.turn].kind));
    let Some(row) = turns.map(|r| r.key.clone()).find(|k| shown.contains(k)) else { panic!("no such turn in view") };
    row
}

fn last_reply(rt: &Runtime<WindowShell>) -> String {
    last_shown(rt, |k| matches!(k, TurnKind::Assistant { .. }))
}

fn menu(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
    let row = last_reply(&app.rt);
    right_click(&mut app.rt, &row);
}

fn actions(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
    let row = last_reply(&app.rt);
    hover_head(&mut app.rt, &row);
}

fn prompt_actions(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
    let row = last_shown(&app.rt, |k| matches!(k, TurnKind::User { .. }));
    hover_head(&mut app.rt, &row);
}

fn hover_head(rt: &mut Runtime<WindowShell>, row: &str) {
    let [x, y, w, _] = rect_in(rt, row, "head");
    rt.pointer_move(x + w / 2.0, y + 2.0);
    rt.frame(0.0);
}
