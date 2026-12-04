//! The dialogs' picture cases over `inbox`: the quit guard and the Open tab's end-this-CLI guard while hosts run, the
//! footer's delete confirm and the report after it, the Rename and Note editors, the tag editor empty and with its
//! suggestions highlighted and archived ones shown, Settings wheeled down to Sessions and to About, and the Settings
//! pickers' menus.

use ccm_core::fake::ScenarioData;
use ccm_ui::State;
use ccm_ui::state::quit_request;
use rune::{Key, Mods, Runtime};

use super::Case;
use crate::session_rows::ns;
use crate::support::{CMD, click, click_with, cmd, press, rect, reveal, right_click, settle, type_text};

pub const CASES: [Case; 13] = [
    Case {
        name: "quit-guard",
        scenario: "inbox",
        data: plain,
        setup: quit,
        shows: &["guard", "guard-title", "guard-confirm"],
        sidebar: false,
    },
    Case { name: "host-guard", scenario: "inbox", data: plain, setup: end_host, shows: &["guard", "guard-confirm"], sidebar: false },
    Case {
        name: "delete-confirm",
        scenario: "inbox",
        data: plain,
        setup: delete_confirm,
        shows: &["delete-dialog", "delete-title", "delete-trash", "delete-permanent"],
        sidebar: false,
    },
    Case { name: "delete-report", scenario: "inbox", data: plain, setup: delete_report, shows: &["delete-report"], sidebar: true },
    Case {
        name: "rename-editor",
        scenario: "inbox",
        data: plain,
        setup: rename,
        shows: &["rename-editor", "rename-field"],
        sidebar: false,
    },
    Case { name: "note-editor", scenario: "inbox", data: plain, setup: note, shows: &["note-editor", "note-field"], sidebar: false },
    Case {
        name: "tag-editor-empty",
        scenario: "inbox",
        data: plain,
        setup: tags_empty,
        shows: &["tags-editor", "no-tags"],
        sidebar: false,
    },
    Case {
        name: "tag-editor-suggestions",
        scenario: "inbox",
        data: plain,
        setup: tags_suggested,
        shows: &["tag-suggestions", "editor-archived"],
        sidebar: false,
    },
    Case {
        name: "settings-sessions",
        scenario: "inbox",
        data: plain,
        setup: settings_sessions,
        shows: &["settings-sessions", "agy-resolved"],
        sidebar: false,
    },
    Case {
        name: "settings-about",
        scenario: "inbox",
        data: plain,
        setup: settings_about,
        shows: &["settings-about", "about-version"],
        sidebar: false,
    },
    Case {
        name: "menu-default-project",
        scenario: "inbox",
        data: plain,
        setup: |rt, _| picker(rt, "settings-default-project"),
        shows: &["menu", "menu-items"],
        sidebar: false,
    },
    Case {
        name: "menu-default-mode",
        scenario: "inbox",
        data: plain,
        setup: |rt, _| picker(rt, "settings-default-mode"),
        shows: &["menu", "menu-items"],
        sidebar: false,
    },
    Case {
        name: "menu-font",
        scenario: "inbox",
        data: plain,
        setup: |rt, _| picker(rt, "settings-ui-font"),
        shows: &["menu", "menu-items"],
        sidebar: false,
    },
];

fn plain(_: &mut ScenarioData) {}

fn row(n: u32) -> String {
    format!("session:{}", ns(n))
}

/// Quit while two hosts run and two wait for an answer.
fn quit(rt: &mut Runtime<State>, _: (f32, f32)) {
    rt.update(|s, tx| {
        quit_request(s, tx);
    });
    rt.frame(0.0);
}

/// The Open tab's ✕ on `0x101`, whose turn runs.
fn end_host(rt: &mut Runtime<State>, _: (f32, f32)) {
    cmd(rt, '4');
    click(rt, &format!("host:{}/close", ns(0x101)));
}

/// A pick of two Claude sessions and an Agy one, so the confirm says where each CLI's go.
fn delete_confirm(rt: &mut Runtime<State>, _: (f32, f32)) {
    for n in [0x104, 0x108, 0x101] {
        reveal(rt, &row(n));
        click_with(rt, &row(n), CMD);
    }
    click(rt, "bulk-delete");
}

/// The confirm's Delete: two go, and the running `0x101` is refused.
fn delete_report(rt: &mut Runtime<State>, size: (f32, f32)) {
    delete_confirm(rt, size);
    click(rt, "delete-confirm");
    settle(rt);
}

fn edit(rt: &mut Runtime<State>, n: u32, action: &str) {
    reveal(rt, &row(n));
    right_click(rt, &row(n));
    click(rt, action);
}

fn rename(rt: &mut Runtime<State>, _: (f32, f32)) {
    edit(rt, 0x104, "action-rename");
}

/// The note on two lines.
fn note(rt: &mut Runtime<State>, _: (f32, f32)) {
    edit(rt, 0x104, "action-note");
    press(rt, Key::Enter, Mods::default());
    type_text(rt, "Then profile again.");
}

fn tags_empty(rt: &mut Runtime<State>, _: (f32, f32)) {
    edit(rt, 0x104, "action-tags");
}

/// The archived tags shown too, and ↓ highlighting the first suggestion.
fn tags_suggested(rt: &mut Runtime<State>, _: (f32, f32)) {
    edit(rt, 0x104, "action-tags");
    click(rt, "editor-archived");
    press(rt, Key::Down, Mods::default());
}

/// How many wheels bring a section to the top of the Settings body: each moves it all the way, so two suffice.
const WHEELS: usize = 4;

/// Opens Settings and wheels its body until `key`'s top meets the body's, or the body can scroll no further.
fn settings_at(rt: &mut Runtime<State>, key: &str) {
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
fn rest_scroll_bar(rt: &mut Runtime<State>) {
    rt.frame(SCROLL_BAR_HOLD);
    settle(rt);
}

/// Past the overlay scroll bar's hold after a wheel (750 ms in Rune).
const SCROLL_BAR_HOLD: f64 = 1.0;

fn settings_sessions(rt: &mut Runtime<State>, _: (f32, f32)) {
    settings_at(rt, "settings-sessions");
}

fn settings_about(rt: &mut Runtime<State>, _: (f32, f32)) {
    settings_at(rt, "settings-about");
}

/// Settings wheeled to `key`'s picker, then its menu open.
fn picker(rt: &mut Runtime<State>, key: &str) {
    settings_at(rt, key);
    click(rt, key);
    rest_scroll_bar(rt);
}
