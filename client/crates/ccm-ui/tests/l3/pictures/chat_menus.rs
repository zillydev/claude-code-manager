//! What hangs over the dock, in picture cases: the `/` menu open on a query (and its rows' tags and footer), the
//! argument hint after a completed command, the model menu for Claude (efforts, More models, the session's tick, the
//! ultracode toggle off and on, and over its chip in a tall box), for Agy (modes) and for a new Agy session before its
//! first send (its empty line when agy cannot say), and the ⌘/ sheet. The `/` cases' session also shows a local
//! command's `⎿` output.

use ccm_core::fake::{FakeProbe, ScenarioData};
use ccm_domain::Provider;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::Case;
use crate::session_rows::ns;
use crate::support::{click, cmd, press, settle, type_text};
use crate::transcript::open;

pub const CASES: [Case; 9] = [
    Case {
        name: "chat-slash-menu",
        scenario: "slash-output",
        data: plain,
        setup: slash_menu,
        shows: &["slash-menu", "slash:compact", "slash:context"],
        sidebar: false,
    },
    Case { name: "chat-slash-ghost", scenario: "slash-output", data: plain, setup: slash_ghost, shows: &["slash-ghost"], sidebar: false },
    Case {
        name: "chat-model-claude",
        scenario: "slash-output",
        data: plain,
        setup: model_claude,
        shows: &["model-menu", "model-row-0", "model-session", "model-more", "model-strip", "ultracode-off", "model-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-model-ultracode",
        scenario: "slash-output",
        data: plain,
        setup: model_ultracode,
        shows: &["model-menu", "model-strip", "model-ultracode", "ultracode-on", "model-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-model-tall-box",
        scenario: "slash-output",
        data: plain,
        setup: model_tall_box,
        shows: &["model-menu", "model-chip", "model-strip"],
        sidebar: false,
    },
    Case {
        name: "chat-model-agy",
        scenario: "agy-streaming",
        data: plain,
        setup: model_agy,
        shows: &["model-menu", "model-strip", "model-running"],
        sidebar: false,
    },
    Case { name: "chat-keys-sheet", scenario: "slash-output", data: plain, setup: keys_sheet, shows: &["keys-sheet"], sidebar: false },
    Case {
        name: "chat-model-cold",
        scenario: "chat-start",
        data: plain,
        setup: model_cold,
        shows: &["model-menu", "model-row-0", "model-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-model-cold-signed-out",
        scenario: "chat-start",
        data: signed_out,
        setup: model_cold,
        shows: &["model-menu", "model-empty"],
        sidebar: false,
    },
];

fn plain(_: &mut ScenarioData) {}

/// agy cannot say what it offers, as when it is signed out.
fn signed_out(data: &mut ScenarioData) {
    data.probes.insert(Provider::Agy, FakeProbe::Fail("Antigravity is signed out".into()));
}

/// The session whose `/context` ran, its box focused.
fn command_session(rt: &mut Runtime<State>) {
    open(rt, &ns(0xc01));
    click(rt, "composer");
}

fn slash_menu(rt: &mut Runtime<State>, _: (f32, f32)) {
    command_session(rt);
    type_text(rt, "/co");
    press(rt, Key::Down, Mods::default());
    settle(rt);
}

fn slash_ghost(rt: &mut Runtime<State>, _: (f32, f32)) {
    command_session(rt);
    type_text(rt, "/comp");
    press(rt, Key::Tab, Mods::default());
    settle(rt);
}

fn option_p(rt: &mut Runtime<State>) {
    press(rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
}

/// ⌥P, then ↓ to the second model, whose efforts the strip shows.
fn model_claude(rt: &mut Runtime<State>, _: (f32, f32)) {
    command_session(rt);
    option_p(rt);
    press(rt, Key::Down, Mods::default());
    settle(rt);
}

/// The Claude menu with ultracode staged on by U.
fn model_ultracode(rt: &mut Runtime<State>, size: (f32, f32)) {
    model_claude(rt, size);
    press(rt, Key::Text("u".into()), Mods::default());
    settle(rt);
}

/// A twelve-line draft, then the chip, whose menu hangs over it rather than over the box's top.
fn model_tall_box(rt: &mut Runtime<State>, _: (f32, f32)) {
    command_session(rt);
    type_text(rt, &["A draft that runs on."; 12].join("\n"));
    click(rt, "model-chip");
    settle(rt);
}

fn model_agy(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, &ns(0x301));
    click(rt, "composer");
    option_p(rt);
    press(rt, Key::Down, Mods::default());
    settle(rt);
}

/// A new Agy session on its start screen, ⌥P before any send.
fn model_cold(rt: &mut Runtime<State>, _: (f32, f32)) {
    rt.update(|s, _| s.new_session(Provider::Agy, "/fake/code/web-app"));
    settle(rt);
    click(rt, "composer");
    option_p(rt);
    settle(rt);
}

fn keys_sheet(rt: &mut Runtime<State>, _: (f32, f32)) {
    command_session(rt);
    cmd(rt, '/');
    settle(rt);
}
