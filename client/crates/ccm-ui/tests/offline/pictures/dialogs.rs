//! The dialogs' picture cases over the captured sessions: the quit and host guards while hosts run and wait, the delete
//! confirm over a pick of two Claude sessions and an Agy one and its report (the running session refused), the list after
//! a clean delete (no report), the report of a refused delete and a partly refused one confirmed before it was answered, the note and tag editors, Settings at its sessions and About sections, and its pickers' menus.

use ccm_ui::WindowShell;
use ccm_ui::state::quit_request;
use rune::{Key, Mods, Runtime};

use super::{Case, cases};
use crate::support::{CMD, TestApp, click, click_with, cmd, inbox, press, rect, reveal, right_click, settle, type_text};

pub const CASES: [Case; 17] = [
    Case { name: "quit-guard", seed: cases::quit_seed, setup: quit, shows: &["guard", "guard-title", "guard-confirm"], sidebar: false },
    Case { name: "host-guard", seed: cases::rich_live, setup: end_host, shows: &["guard", "guard-confirm"], sidebar: false },
    Case {
        name: "delete-confirm",
        seed: cases::rich_live,
        setup: delete_confirm,
        shows: &["delete-dialog", "delete-title", "delete-trash", "delete-permanent"],
        sidebar: false,
    },
    Case { name: "delete-report", seed: cases::rich_live, setup: delete_report, shows: &["delete-report"], sidebar: true },
    Case { name: "delete-clean", seed: cases::rich_live, setup: delete_clean, shows: &["session-rows"], sidebar: true },
    Case { name: "delete-overlap", seed: cases::rich_live, setup: delete_overlap, shows: &["delete-report"], sidebar: true },
    Case { name: "note-editor", seed: inbox, setup: note, shows: &["note-editor", "note-field"], sidebar: false },
    Case { name: "tag-editor-empty", seed: inbox, setup: tags_empty, shows: &["tags-editor", "no-tags"], sidebar: false },
    Case {
        name: "tag-editor-suggestions",
        seed: inbox,
        setup: tags_suggested,
        shows: &["tag-suggestions", "editor-archived"],
        sidebar: false,
    },
    Case {
        name: "settings-sessions",
        seed: inbox,
        setup: settings_sessions,
        shows: &[
            "settings-sessions",
            "agy-resolved",
            "codex-resolved",
            "setting-codex-auto-approve",
            "setting-codex-sandbox",
            "codex-hint",
        ],
        sidebar: false,
    },
    Case {
        name: "settings-sessions-opencode",
        seed: inbox,
        setup: |app, _| settings_at(&mut app.rt, "opencode-hint"),
        shows: &["opencode-resolved", "setting-opencode-auto-approve", "opencode-hint"],
        sidebar: false,
    },
    Case {
        name: "settings-behavior",
        seed: inbox,
        setup: |app, _| settings_at(&mut app.rt, "settings-behavior"),
        shows: &[
            "settings-behavior",
            "settings-default-project",
            "settings-default-provider",
            "setting-sidebar-collapsed",
            "sidebar-width",
            "sidebar-hint",
        ],
        sidebar: false,
    },
    Case { name: "settings-about", seed: inbox, setup: settings_about, shows: &["settings-about", "about-version"], sidebar: false },
    Case {
        name: "menu-default-project",
        seed: inbox,
        setup: |app, _| picker(&mut app.rt, "settings-default-project"),
        shows: &["menu", "menu-items"],
        sidebar: false,
    },
    Case {
        name: "menu-default-provider",
        seed: inbox,
        setup: |app, _| picker(&mut app.rt, "settings-default-provider"),
        shows: &["menu", "menu-items"],
        sidebar: false,
    },
    Case {
        name: "menu-default-mode",
        seed: inbox,
        setup: |app, _| picker(&mut app.rt, "settings-default-mode"),
        shows: &["menu", "menu-items"],
        sidebar: false,
    },
    Case {
        name: "menu-font",
        seed: inbox,
        setup: |app, _| picker(&mut app.rt, "settings-ui-font"),
        shows: &["menu", "menu-items"],
        sidebar: false,
    },
];

/// Quit while hosts run and wait for an answer.
fn quit(app: &mut TestApp, _: (f32, f32)) {
    cases::statuses(app);
    app.rt.update(|s, tx| {
        quit_request(s, tx);
    });
    app.rt.frame(0.0);
}

/// The Open tab's ✕ on `inbox/login`, whose turn runs.
fn end_host(app: &mut TestApp, _: (f32, f32)) {
    cases::statuses(app);
    let id = app.id("inbox/login").to_owned();
    cmd(&mut app.rt, '4');
    click(&mut app.rt, &format!("host:{id}/close"));
}

/// A pick of two Claude sessions (one running) and the Agy one, so the confirm says where each CLI's go.
fn delete_confirm(app: &mut TestApp, _: (f32, f32)) {
    cases::statuses(app);
    for name in ["inbox/discovery", "agy-tool-cards", "inbox/login"] {
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-delete");
}

/// The confirm's Delete: two go, and the running `inbox/login` is refused.
fn delete_report(app: &mut TestApp, size: (f32, f32)) {
    delete_confirm(app, size);
    click(&mut app.rt, "delete-confirm");
    app.pump_until("the report", |rt| crate::support::elements(rt).has("delete-report"));
    settle(&mut app.rt);
}

/// Two idle Claude sessions deleted: they leave the list and nothing is reported.
fn delete_clean(app: &mut TestApp, _: (f32, f32)) {
    let ids = [app.sid("inbox/discovery"), app.sid("inbox/dark")];
    for name in ["inbox/discovery", "inbox/dark"] {
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        click_with(&mut app.rt, &row, CMD);
    }
    click(&mut app.rt, "bulk-delete");
    click(&mut app.rt, "delete-confirm");
    app.pump_until("the delete's answer", |rt| {
        rt.state.session().data().deleted.iter().any(|(_, d)| ids.iter().all(|id| d.sessions.contains(id)))
    });
    settle(&mut app.rt);
    assert!(!crate::support::elements(&app.rt).has("delete-report"), "a clean delete reports nothing");
}

/// The running `inbox/login` asked to go, then the idle `inbox/discovery` and the waiting `inbox/dark` before that is
/// answered: both answers fold in one frame, and the report keeps both refusals beside the one session that went.
fn delete_overlap(app: &mut TestApp, _: (f32, f32)) {
    cases::statuses(app);
    let discovery = app.id("inbox/discovery").to_owned();
    app.rt.state.shared().hold_events_for_test(true);
    for pick in [&["inbox/login"][..], &["inbox/discovery", "inbox/dark"]] {
        for name in pick {
            let row = app.row(name);
            reveal(&mut app.rt, &row);
            click_with(&mut app.rt, &row, CMD);
        }
        click(&mut app.rt, "bulk-delete");
        click(&mut app.rt, "delete-confirm");
    }
    app.rt.state.shared().hold_events_for_test(false);
    app.pump_until("both answers and the report", |rt| {
        rt.state.session().data().deleted.len() == 2
            && rt.state.session().delete_report().is_some_and(|r| r.refused.len() == 2 && r.sessions.len() == 1)
            && !rt.state.session().rows().iter().any(|r| r.id.as_str() == discovery)
    });
    settle(&mut app.rt);
}

fn edit(app: &mut TestApp, name: &str, action: &str) {
    let row = app.row(name);
    reveal(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, action);
}

/// The note on two lines.
fn note(app: &mut TestApp, _: (f32, f32)) {
    edit(app, "inbox/discovery", "action-note");
    press(&mut app.rt, Key::Enter, Mods::default());
    type_text(&mut app.rt, "Then profile again.");
}

fn tags_empty(app: &mut TestApp, _: (f32, f32)) {
    edit(app, "inbox/discovery", "action-tags");
}

/// The archived tags shown too, and ↓ highlighting the first suggestion.
fn tags_suggested(app: &mut TestApp, _: (f32, f32)) {
    edit(app, "inbox/discovery", "action-tags");
    click(&mut app.rt, "editor-archived");
    press(&mut app.rt, Key::Down, Mods::default());
}

/// How many wheels bring a section to the top of the Settings body: each moves it all the way, so two suffice.
const WHEELS: usize = 4;

/// Opens Settings and wheels its body until `key`'s top meets the body's, or the body can scroll no further.
fn settings_at(rt: &mut Runtime<WindowShell>, key: &str) {
    cmd(rt, ',');
    settle(rt);
    for _ in 0..WHEELS {
        let [x, y, w, h] = rect(rt, "settings-body");
        let top = rect(rt, key)[1];
        if (top - y).abs() < 1.0 {
            break;
        }
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        rt.pointer_move(cx, cy);
        rt.wheel(cx, cy, y - top);
        settle(rt);
        if rect(rt, key)[1] == top {
            break;
        }
    }
    rt.pointer_leave();
    rest_scroll_bar(rt);
}

/// Lets the overlay scroll bar a wheel or a reveal showed fade once its hold has passed, as it would before anyone
/// looks: the hold is a deadline no frame is asked for.
fn rest_scroll_bar(rt: &mut Runtime<WindowShell>) {
    rt.frame(SCROLL_BAR_HOLD);
    settle(rt);
}

/// Past the overlay scroll bar's hold after a wheel (750 ms in Rune).
const SCROLL_BAR_HOLD: f64 = 1.0;

fn settings_sessions(app: &mut TestApp, _: (f32, f32)) {
    settings_at(&mut app.rt, "settings-sessions");
}

fn settings_about(app: &mut TestApp, _: (f32, f32)) {
    settings_at(&mut app.rt, "settings-about");
}

/// Settings wheeled to `key`'s picker, then its menu open.
fn picker(rt: &mut Runtime<WindowShell>, key: &str) {
    settings_at(rt, key);
    click(rt, key);
    rest_scroll_bar(rt);
}
