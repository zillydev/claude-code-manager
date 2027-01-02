//! The archived sessions' picture cases: the list with them folded at its end, the fold open over their muted rows with the
//! open one's menu, an archived pick's footer, an archived session read under its banner with the archive's Undo in the sidebar,
//! what a working session's refusal says, the notice of a machine that turned one down later, and a find's mark on an archived hit.

use ccm_ui::state::archive::FOLD;
use rune::{Key, Mods};

use super::Case;
use crate::archive::{act, archived};
use crate::support::{CMD, Replay, Seed, TestApp, click, click_with, cmd, elements, inbox, press, reveal, right_click, settle, type_text};

pub const CASES: [Case; 7] = [
    Case { name: "archive-folded", seed: folded, setup: to_fold, shows: &[FOLD], sidebar: true },
    Case { name: "archive-open", seed: folded, setup: opened, shows: &[FOLD, "action-unarchive"], sidebar: true },
    Case { name: "archive-pick", seed: folded, setup: pick, shows: &["bulk-archive", "bulk-delete", "bulk-clear"], sidebar: true },
    Case { name: "archive-banner", seed: fresh, setup: banner, shows: &["session-archived", "archive-strip", "composer"], sidebar: true },
    Case { name: "archive-refused", seed: working, setup: refused, shows: &["archive-strip"], sidebar: true },
    Case { name: "archive-error", seed: crate::remote::fleet, setup: error, shows: &["archive-error"], sidebar: false },
    Case { name: "archive-find", seed: folded, setup: find, shows: &["hit-archived"], sidebar: true },
];

const AWAY: &[&str] = &["inbox/login", "inbox/long-names", "agy-tool-cards"];

fn folded() -> Seed {
    archived(inbox(), AWAY)
}

fn fresh() -> Seed {
    inbox().copied()
}

fn working() -> Seed {
    fresh().replay("inbox/login", Replay::new("claude-wire/turn-reply").hold("end", crate::support::BEFORE_RESULT))
}

fn to_fold(app: &mut TestApp, _: (f32, f32)) {
    reveal(&mut app.rt, FOLD);
}

fn open(app: &mut TestApp) {
    click(&mut app.rt, FOLD);
    settle(&mut app.rt);
}

fn opened(app: &mut TestApp, _: (f32, f32)) {
    open(app);
    let last = app.rt.state.session().visible().last().map(|r| format!("session:{}", r.id)).unwrap_or_default();
    reveal(&mut app.rt, &last);
    let row = app.row("inbox/login");
    reveal(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
}

fn pick(app: &mut TestApp, _: (f32, f32)) {
    open(app);
    for name in ["inbox/login", "inbox/long-names"] {
        let row = app.row(name);
        click_with(&mut app.rt, &row, CMD);
    }
    settle(&mut app.rt);
}

fn banner(app: &mut TestApp, _: (f32, f32)) {
    let (row, id) = (app.row("inbox/dark"), app.sid("inbox/dark"));
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    app.until_shown(&id);
    act(app, "inbox/dark", "action-archive");
}

fn refused(app: &mut TestApp, _: (f32, f32)) {
    app.send("inbox/login", "Fix it without a retry.");
    app.hold("end");
    app.until_host("inbox/login", ccm_domain::SessionState::Running);
    for name in ["inbox/login", "inbox/dark"] {
        let row = app.row(name);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-archive");
    settle(&mut app.rt);
}

fn error(app: &mut TestApp, _: (f32, f32)) {
    crate::archive::proved_older(app);
}

fn find(app: &mut TestApp, _: (f32, f32)) {
    cmd(&mut app.rt, '3');
    app.rt.update(|s, _| s.session_mut().find.query.clear());
    type_text(&mut app.rt, "is:archived from:user");
    press(&mut app.rt, Key::Escape, Mods::default());
    cmd(&mut app.rt, '3');
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the archived hits", |rt| elements(rt).has("hit-archived"));
}
