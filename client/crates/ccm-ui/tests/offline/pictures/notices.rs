//! The notices' picture cases: a refused link and a failed load (a rename the Manager could not save) and Open in Zed's failure for a folder that is gone, over the main
//! pane; the chat dock's notice for a server error; the line under a command the CLI does not list, with Send anyway; a
//! fork made here, opened with no notice over its rows, and one its read-only folder refused; and the banner of a jump
//! that missed onto a rewound branch.

use ccm_domain::SessionState::Idle;
use ccm_ui::state::open_url;
use rune::{Key, Mods};

use super::chat::replied;
use super::{Case, plain};
use crate::chat::{HOSTED, enter};
use crate::support::{Replay, Seed, TestApp, click, cmd, inbox, press, prompt, reply, right_click, settle, type_text};
use crate::test_app::session_file;
use crate::transcript::open;

pub const CASES: [Case; 9] = [
    Case { name: "deep-link", seed: inbox, setup: deep_link, shows: &["deep-link", "deep-link-dismiss"], sidebar: false },
    Case { name: "load-error", seed: inbox, setup: load_error, shows: &["load-error", "bookmark-list"], sidebar: true },
    Case { name: "zed-error", seed: inbox, setup: zed_error, shows: &["zed-error", "zed-error-dismiss", "open-in-zed"], sidebar: false },
    Case { name: "chat-server-error", seed: server_error, setup: |app, _| replied(app, Idle), shows: &["chat-notice"], sidebar: false },
    Case { name: "chat-refused", seed: hosted, setup: refused, shows: &["chat-line", "line-send-anyway", "line-dismiss"], sidebar: false },
    Case { name: "fork-opened", seed: copied, setup: fork, shows: &["fork-marker"], sidebar: false },
    Case { name: "fork-error", seed: copied, setup: fork_refused, shows: &["fork-error"], sidebar: false },
    Case { name: "miss-branch", seed: plain, setup: missed, shows: &["miss-banner", "miss-branch"], sidebar: false },
    Case { name: "miss-branch-dismissed", seed: plain, setup: missed_dismissed, shows: &["transcript-scroll"], sidebar: false },
];

fn server_error() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/errors-server"))
}

fn hosted() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply"))
}

fn copied() -> Seed {
    Seed::new().copied()
}

/// The OS hands the window a link that is not the app's.
fn deep_link(app: &mut TestApp, _: (f32, f32)) {
    app.rt.update(|s, tx| open_url(s, "https://example.com/not-a-session", tx));
    app.pump_until("the router refuses the link", |rt| rt.state.session().link_refused().is_some());
    settle(&mut app.rt);
}

/// The captured `/tmp/demo` sessions name a folder this Mac does not have: Open in Zed refuses it.
fn zed_error(app: &mut TestApp, _: (f32, f32)) {
    let demo = app.rt.state.session().rows().iter().find(|r| r.cwd.as_deref() == Some("/tmp/demo")).map(|r| r.id.clone());
    let demo = demo.unwrap_or_else(|| panic!("no session in /tmp/demo"));
    app.rt.update(|s, _| s.session_mut().select(&demo));
    app.until_shown(&demo);
    click(&mut app.rt, "open-in-zed");
    app.pump_until("the refusal", |rt| crate::support::elements(rt).has("zed-error"));
    settle(&mut app.rt);
}

/// A rename the Manager cannot save (its folder read-only), then the Bookmarks tab under the failure.
fn load_error(app: &mut TestApp, _: (f32, f32)) {
    use std::os::unix::fs::PermissionsExt;
    let folder = app.config.path().to_path_buf();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap_or_else(|e| panic!("{e}"));
    let row = app.row("inbox/store");
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-rename");
    type_text(&mut app.rt, "Unsaved");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the load error", |rt| crate::support::elements(rt).has("load-error"));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap_or_else(|e| panic!("{e}"));
    cmd(&mut app.rt, '2');
    settle(&mut app.rt);
}

/// A command `HOSTED`'s own CLI does not list, refused under the box.
fn refused(app: &mut TestApp, _: (f32, f32)) {
    replied(app, Idle);
    app.pump_until("its CLI's commands", |rt| rt.state.session().chat().is_some_and(|c| c.own_info));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "/frobnicate now");
    enter(&mut app.rt);
    app.pump_until("the refusal", |rt| rt.find("line-send-anyway").is_some());
    settle(&mut app.rt);
}

/// Fork from here on `inbox/login`'s reply, from its right-click menu, until the fork is open: the source's own
/// `fork-marker` (its forks) can draw before the window moves to the fork.
fn fork(app: &mut TestApp, _: (f32, f32)) {
    open(app, "inbox/login");
    let from = app.id("inbox/login").to_owned();
    let row = format!("turn:{}", reply("inbox/login", 0));
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "turn-fork");
    app.pump_until("the fork", |rt| {
        rt.state.session().active_id().is_some_and(|s| s.as_str() != from) && !rt.state.session().transcript_view().turns().is_empty()
    });
    settle(&mut app.rt);
}

/// The same fork with the session's project folder read-only, so the copy cannot be written.
fn fork_refused(app: &mut TestApp, _: (f32, f32)) {
    use std::os::unix::fs::PermissionsExt;
    open(app, "inbox/login");
    let folder = session_file(&app.root, app.id("inbox/login")).parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap_or_else(|e| panic!("{e}"));
    let row = format!("turn:{}", reply("inbox/login", 0));
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "turn-fork");
    app.pump_until("the fork's failure", |rt| crate::support::elements(rt).has("fork-error"));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap_or_else(|e| panic!("{e}"));
    settle(&mut app.rt);
}

/// A jump to the prompt `rewound-branch` rewound away from.
fn missed(app: &mut TestApp, _: (f32, f32)) {
    open(app, "rewound-branch");
    let id = app.sid("rewound-branch");
    app.rt.state.session_mut().open_at(&id, prompt("rewound-branch", 1));
    settle(&mut app.rt);
}

fn missed_dismissed(app: &mut TestApp, size: (f32, f32)) {
    missed(app, size);
    click(&mut app.rt, "miss-dismiss");
    settle(&mut app.rt);
}
