//! The chat box's menus' picture cases on a session its own host ran (so the box knows the commands and models that CLI
//! listed): the slash menu, a command's ghost after ⇥, the model menu from ⌥P with ultracode off and staged on, the
//! menu over a tall draft, the keys sheet, and a new session's model menu before any send.

use ccm_domain::Provider;
use ccm_domain::SessionState::Idle;
use rune::{Key, Mods};

use super::Case;
use super::chat::replied;
use crate::chat::HOSTED;
use crate::chat::model_chip::{cached_default, unpicked};
use crate::support::{Replay, Seed, TestApp, click, cmd, press, settle, type_text};

pub const CASES: [Case; 8] = [
    Case { name: "chat-slash-menu", seed: hosted, setup: slash_menu, shows: &["slash-menu"], sidebar: false },
    Case { name: "chat-slash-ghost", seed: hosted, setup: slash_ghost, shows: &["slash-ghost"], sidebar: false },
    Case {
        name: "chat-model-claude",
        seed: hosted,
        setup: model_claude,
        shows: &["model-menu", "model-row-0", "model-strip", "ultracode-off", "model-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-model-ultracode",
        seed: hosted,
        setup: model_ultracode,
        shows: &["model-menu", "model-strip", "ultracode-on", "model-keys"],
        sidebar: false,
    },
    Case {
        name: "chat-model-tall-box",
        seed: hosted,
        setup: model_tall_box,
        shows: &["model-menu", "model-chip", "model-strip"],
        sidebar: false,
    },
    Case { name: "chat-keys-sheet", seed: hosted, setup: keys_sheet, shows: &["keys-sheet"], sidebar: false },
    Case { name: "chat-model-cold", seed: probed, setup: model_cold, shows: &["model-menu", "model-row-0", "model-keys"], sidebar: false },
    Case {
        name: "chat-model-chip-default",
        seed: cached_default,
        setup: chip_default,
        shows: &["model-chip", "start-title"],
        sidebar: false,
    },
];

fn hosted() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply"))
}

/// Claude's probe answered by a recorded `initialize`, for a session no host has run.
fn probed() -> Seed {
    Seed::new().replay_any(Replay::new("claude-wire/turn-reply"))
}

/// `HOSTED` after a turn on its own host, the box focused.
fn command_session(app: &mut TestApp) {
    replied(app, Idle);
    app.pump_until("its CLI's commands and models", |rt| rt.state.chat().is_some_and(|c| c.own_info));
    click(&mut app.rt, "composer");
}

fn slash_menu(app: &mut TestApp, _: (f32, f32)) {
    command_session(app);
    type_text(&mut app.rt, "/");
    press(&mut app.rt, Key::Down, Mods::default());
    settle(&mut app.rt);
}

fn slash_ghost(app: &mut TestApp, _: (f32, f32)) {
    command_session(app);
    type_text(&mut app.rt, "/comp");
    press(&mut app.rt, Key::Tab, Mods::default());
    settle(&mut app.rt);
}

fn option_p(app: &mut TestApp) {
    press(&mut app.rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
}

/// ⌥P, then ↓ to the second model, whose efforts the strip shows.
fn model_claude(app: &mut TestApp, _: (f32, f32)) {
    command_session(app);
    option_p(app);
    press(&mut app.rt, Key::Down, Mods::default());
    settle(&mut app.rt);
}

/// The Claude menu with ultracode staged on by U.
fn model_ultracode(app: &mut TestApp, size: (f32, f32)) {
    model_claude(app, size);
    press(&mut app.rt, Key::Text("u".into()), Mods::default());
    settle(&mut app.rt);
}

/// A twelve-line draft, then the chip, whose menu hangs over it rather than over the box's top.
fn model_tall_box(app: &mut TestApp, _: (f32, f32)) {
    command_session(app);
    type_text(&mut app.rt, &["A draft that runs on."; 12].join("\n"));
    click(&mut app.rt, "model-chip");
    settle(&mut app.rt);
}

fn keys_sheet(app: &mut TestApp, _: (f32, f32)) {
    command_session(app);
    cmd(&mut app.rt, '/');
    settle(&mut app.rt);
}

/// A new Claude session on its start screen with nothing picked: the chip names the model its CLI runs it on.
fn chip_default(app: &mut TestApp, _: (f32, f32)) {
    unpicked(app);
    settle(&mut app.rt);
}

/// A new Claude session on its start screen, ⌥P before any send: the models its probe listed.
fn model_cold(app: &mut TestApp, _: (f32, f32)) {
    let cwd = app.listed("inbox/login").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.new_session(Provider::Claude, &cwd));
    app.pump_until("the start screen", |rt| crate::support::elements(rt).has("start-title"));
    click(&mut app.rt, "composer");
    option_p(app);
    app.pump_until("the probed models", |rt| rt.find("model-row-0").is_some());
    settle(&mut app.rt);
}
