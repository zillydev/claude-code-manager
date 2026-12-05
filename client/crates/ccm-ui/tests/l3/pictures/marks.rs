//! The lane's, the banners' and the turn actions' picture cases: `long-session` scrolled up with its mark lane beside
//! the scroll; `rewound-branch` shown at its rewound branch under the frozen banner; a jump to a message Conversation
//! hides, under its banner; a reply's right-click menu; and a reply's and a prompt's hover actions over their heads.

use ccm_domain::backend::transcript::TurnKind;
use ccm_ui::State;
use rune::Runtime;

use super::Case;
use super::transcript::{open, plain, up};
use crate::support::{click, rect_in, right_click, settle, sid};

pub const CASES: [Case; 6] = [
    Case { name: "lane-long", scenario: "long-session", data: plain, setup: lane, shows: &["mark-lane", "jump-latest"], sidebar: false },
    Case { name: "branch-frozen", scenario: "rewound-branch", data: plain, setup: branch, shows: &["branch-banner"], sidebar: false },
    Case {
        name: "miss-hidden",
        scenario: "long-session",
        data: plain,
        setup: hidden,
        shows: &["miss-banner", "mark-lane"],
        sidebar: false,
    },
    Case { name: "turn-menu", scenario: "long-session", data: plain, setup: menu, shows: &["turn-menu", "turn-fork"], sidebar: false },
    Case { name: "turn-actions", scenario: "long-session", data: plain, setup: actions, shows: &["actions", "copy-id"], sidebar: false },
    Case {
        name: "turn-actions-prompt",
        scenario: "long-session",
        data: plain,
        setup: prompt_actions,
        shows: &["actions", "copy-id", "bubble"],
        sidebar: false,
    },
];

/// How far `lane-long` wheels up from the end.
const UP: f32 = 6000.0;

fn lane(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    up(rt, UP);
}

fn branch(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xd01);
    let leaf = rt.state.data().rows.iter().find(|r| r.id == sid(&crate::session_rows::ns(0xd01))).map(|r| r.id.clone());
    let Some(id) = leaf else { panic!("no rewound session") };
    let Some(scenario) = ccm_core::fake::scenario_data("rewound-branch") else { panic!("no scenario") };
    let Some(tip) = scenario.branches.first().and_then(|b| b.branch.clone()) else { panic!("no branch") };
    rt.state.open_at(&id, tip);
    settle(rt);
    click(rt, "miss-branch");
    settle(rt);
}

fn hidden(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    rt.update(|s, _| s.set_mode("conversation"));
    settle(rt);
    let Some(target) = rt.state.transcript_view().lane().iter().find(|m| m.hidden).map(|m| m.target.clone()) else {
        panic!("no hidden mark")
    };
    rt.update(|s, _| s.jump_to_mark(target));
    settle(rt);
}

/// The last turn of a kind `is` picks that the transcript shows whole.
fn last_shown(rt: &Runtime<State>, is: fn(&TurnKind) -> bool) -> String {
    let tv = rt.state.transcript_view();
    let viewport = crate::support::rect(rt, "transcript-scroll");
    let shown = |key: &str| {
        rt.elements()
            .into_iter()
            .any(|e| e.key.as_deref() == Some(key) && e.rect[1] >= viewport[1] && e.rect[1] + e.rect[3] <= viewport[1] + viewport[3])
    };
    let turns = tv.rows().iter().filter(|r| r.key.starts_with("turn:") && is(&tv.turns()[r.turn].kind));
    let Some(row) = turns.map(|r| r.key.clone()).filter(|k| shown(k)).last() else { panic!("no such turn in view") };
    row
}

fn last_reply(rt: &Runtime<State>) -> String {
    last_shown(rt, |k| matches!(k, TurnKind::Assistant { .. }))
}

fn menu(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    let row = last_reply(rt);
    right_click(rt, &row);
}

fn actions(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    let row = last_reply(rt);
    hover_head(rt, &row);
}

fn prompt_actions(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    let row = last_shown(rt, |k| matches!(k, TurnKind::User { .. }));
    hover_head(rt, &row);
}

fn hover_head(rt: &mut Runtime<State>, row: &str) {
    let [x, y, w, _] = rect_in(rt, row, "head");
    rt.pointer_move(x + w / 2.0, y + 2.0);
    rt.frame(0.0);
}
