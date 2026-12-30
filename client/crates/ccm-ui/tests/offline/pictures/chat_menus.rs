//! The chat box's menus' picture cases on a session its own host ran (so the box knows the commands and models that CLI
//! listed): the slash menu, a command's ghost after ⇥, the model panel from ⌥P with ultracode off and turned on, its
//! footer after ⌘↵, an Antigravity session's panel (one row per model, its levels on the Effort strip), the panel over a
//! tall draft, the keys sheet, and a new session's model panel and its tabs before any send, Codex's and OpenCode's
//! among them at every window size (`EVERY_SIZE`): every effort inside the panel however narrow.

use ccm_domain::Provider;
use ccm_domain::SessionState::Idle;
use ccm_domain::machines::focus::escape::TurnActivity;
use rune::{Key, Mods};

use super::Case;
use super::chat::{assert_narrow, replied};
use crate::chat::model_chip::{cached_default, unpicked};
use crate::chat::start_tabs::{ASTRA_EFFORTS, both_cached, every_cached};
use crate::chat::{HOSTED, enter};
use crate::support::{Replay, Seed, TestApp, click, cmd, elements, press, rect, settle, type_text};

pub const CASES: [Case; 16] = [
    Case {
        name: "chat-start",
        seed: both_cached,
        setup: start_tabs,
        shows: &["start-recent", "composer-box", "model-menu", "model-tab-claude", "model-tab-agy", "model-row-0", "model-default"],
        sidebar: false,
    },
    Case {
        name: "chat-start-agy-tab",
        seed: both_cached,
        setup: start_agy_tab,
        shows: &["model-menu", "model-tab-claude", "model-tab-agy", "model-row-1", "model-strip", "model-default"],
        sidebar: false,
    },
    Case { name: "chat-slash-menu", seed: hosted, setup: slash_menu, shows: &["slash-menu"], sidebar: false },
    Case { name: "chat-slash-ghost", seed: hosted, setup: slash_ghost, shows: &["slash-ghost"], sidebar: false },
    Case {
        name: "chat-model-claude",
        seed: hosted,
        setup: model_claude,
        shows: &["model-menu", "model-row-0", "model-strip", "ultracode-off", "model-default"],
        sidebar: false,
    },
    Case {
        name: "chat-model-ultracode",
        seed: hosted,
        setup: model_ultracode,
        shows: &["model-menu", "model-strip", "ultracode-on", "model-default"],
        sidebar: false,
    },
    Case {
        name: "chat-model-default-footer",
        seed: hosted,
        setup: default_footer,
        shows: &["model-menu", "model-default", "default-text", "model-save"],
        sidebar: false,
    },
    Case {
        name: "chat-model-agy",
        seed: agy,
        setup: model_agy,
        shows: &["model-menu", "model-row-0", "model-row-1", "model-strip", "model-default", "chip-text"],
        sidebar: false,
    },
    Case {
        name: "chat-agy-neon-minimal",
        seed: agy_neon_minimal_seed,
        setup: agy_neon_minimal,
        shows: &["model-menu", "model-strip", "level-minimal", "chip-text"],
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
    Case {
        name: "chat-model-cold",
        seed: probed,
        setup: model_cold,
        shows: &["model-menu", "model-row-0", "model-default"],
        sidebar: false,
    },
    Case {
        name: "chat-model-chip-default",
        seed: cached_default,
        setup: chip_default,
        shows: &["model-chip", "chip-text", "start-title"],
        sidebar: false,
    },
    Case {
        name: "chat-stash-hint",
        seed: hosted,
        setup: stash_hint,
        shows: &["composer-box", "stash-chip", "stash-count", "stash-hint"],
        sidebar: false,
    },
    Case {
        name: "chat-stash-popover",
        seed: hosted,
        setup: stash_popover,
        shows: &["composer-box", "stash-chip", "stash-popover", "stash-pop", "stash-drop", "stash-foot", "stash-att-0"],
        sidebar: false,
    },
    Case {
        name: "chat-stash-swap",
        seed: hosted,
        setup: stash_swap,
        shows: &["composer-box", "stash-chip", "stash-popover", "stash-pop", "stash-foot", "stash-att-0"],
        sidebar: false,
    },
];

/// Codex's tab on a start screen, at every window size: at high and at persistent; and OpenCode's.
pub const EVERY_SIZE: [Case; 3] = [
    Case {
        name: "chat-start-codex-tab",
        seed: || every_cached().settings(|c| c.typography.font_size = 16),
        setup: |app, _| codex_tab(app, "high"),
        shows: &["model-tab-codex", "model-row-0", "model-strip", "level-persistent", "model-default"],
        sidebar: false,
    },
    Case {
        name: "chat-model-codex",
        seed: every_cached,
        setup: |app, _| codex_tab(app, "persistent"),
        shows: &["model-tab-codex", "model-row-0", "model-strip", "level-persistent", "model-default", "chip-text"],
        sidebar: false,
    },
    Case {
        name: "chat-start-opencode-tab",
        seed: every_cached,
        setup: |app, _| start_tab(app, Provider::OpenCode),
        shows: &["model-tab-opencode", "model-row-0", "model-save", "chip-text"],
        sidebar: false,
    },
];

pub(super) fn hosted() -> Seed {
    Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply"))
}

/// New sessions on Antigravity, each host playing a recorded ACP session whose models come one per level.
fn agy() -> Seed {
    Seed::new().settings(|c| c.ui.default_new_provider = Provider::Agy).replay_agy(Replay::new("agy-wire/acp-session"))
}

/// Claude's probe answered by a recorded `initialize`, for a session no host has run.
fn probed() -> Seed {
    Seed::new().replay_any(Replay::new("claude-wire/turn-reply"))
}

/// `HOSTED` after a turn on its own host, the box focused.
fn command_session(app: &mut TestApp) {
    replied(app, Idle);
    app.pump_until("its CLI's commands and models", |rt| rt.state.session().chat().is_some_and(|c| c.own_info));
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

/// ⌥P, then ↓ to the second model; the strip shows the session's model's efforts.
fn model_claude(app: &mut TestApp, _: (f32, f32)) {
    command_session(app);
    option_p(app);
    press(&mut app.rt, Key::Down, Mods::default());
    settle(&mut app.rt);
}

/// `model_claude` in a pane too narrow for the chip's tail: the chip names the model alone, and the panel drops its
/// part names and key hints so every effort level fits.
pub(super) fn model_narrow(app: &mut TestApp, size: (f32, f32)) {
    model_claude(app, size);
    assert_narrow(app);
    assert_levels_fit(app, &["low", "medium", "high", "xhigh", "max"]);
}

fn assert_levels_fit(app: &TestApp, levels: &[&str]) {
    let [px, py, pw, ph] = rect(&app.rt, "model-strip");
    for name in levels {
        let [x, y, w, h] = rect(&app.rt, &format!("level-{name}"));
        assert!(
            x >= px && x + w <= px + pw && y >= py && y + h <= py + ph,
            "fit every effort button inside the strip: {name} at {x}+{w}, strip {px}+{pw}"
        );
    }
}

/// Fable one step above the medium the session ran at, saved by ⌘↵, then ⌥P again: the footer names what new
/// sessions start on.
fn default_footer(app: &mut TestApp, _: (f32, f32)) {
    command_session(app);
    option_p(app);
    press(&mut app.rt, Key::Text("2".into()), Mods::default());
    option_p(app);
    press(&mut app.rt, Key::Right, Mods::default());
    press(&mut app.rt, Key::Enter, Mods { cmd: true, logo: true, ..Mods::default() });
    settle(&mut app.rt);
    option_p(app);
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text("default-text"), Some("Fable 5.2 · high"));
}

/// An Antigravity session after its first reply, ⌥P: its CLI's models one row each, the ticked one's levels below.
fn model_agy(app: &mut TestApp, _: (f32, f32)) {
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "hi");
    enter(&mut app.rt);
    let replied = |rt: &rune::Runtime<ccm_ui::WindowShell>| {
        rt.state.session().chat().is_some_and(|c| c.own_info && c.hosted()) && rt.state.session().turn() == TurnActivity::Idle
    };
    app.pump_until("agy's reply and its models", replied);
    option_p(app);
    app.pump_until("agy's rows", |rt| rt.find("model-row-1").is_some());
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).label_in("model-chip", "provider"), Some("agy"));
}

/// A new session's start screen with both providers' models cached, ⌥P: both tabs, on the default provider's.
fn start_tabs(app: &mut TestApp, _: (f32, f32)) {
    let cwd = app.listed("inbox/login").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    app.pump_until("both providers' models", |rt| rt.state.session().data().infos.len() == 2);
    click(&mut app.rt, "composer");
    option_p(app);
    settle(&mut app.rt);
}

/// `start_tabs`, then Tab: Antigravity's tab, its rows and the ticked model's levels.
fn start_agy_tab(app: &mut TestApp, size: (f32, f32)) {
    start_tabs(app, size);
    press(&mut app.rt, Key::Tab, Mods::default());
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().start_tab(), Some(Provider::Agy));
}

/// A new session's start screen with every provider cached, ⌥P, Tab until `provider`'s tab shows.
pub(super) fn start_tab(app: &mut TestApp, provider: Provider) {
    let cwd = app.listed("inbox/login").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    app.pump_until("every provider's models", |rt| rt.state.session().data().infos.len() == Provider::ALL.len());
    click(&mut app.rt, "composer");
    option_p(app);
    for _ in Provider::ALL.iter().take_while(|p| **p != provider) {
        press(&mut app.rt, Key::Tab, Mods::default());
    }
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().start_tab(), Some(provider));
}

/// Codex's tab, at `level` pressed on its strip, whose last level lies inside the panel.
pub(super) fn codex_tab(app: &mut TestApp, level: &str) {
    start_tab(app, Provider::Codex);
    click(&mut app.rt, &format!("level-{level}"));
    settle(&mut app.rt);
    assert!(app.rt.state.session().chat_chip(false).ends_with(level), "{}", app.rt.state.session().chat_chip(false));
    assert_levels_fit(app, &ASTRA_EFFORTS);
}

/// The Claude panel with ultracode turned on by U.
fn model_ultracode(app: &mut TestApp, size: (f32, f32)) {
    model_claude(app, size);
    press(&mut app.rt, Key::Text("u".into()), Mods::default());
    settle(&mut app.rt);
}

/// A twelve-line draft, then the chip, whose panel hangs over it rather than over the box's top.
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
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| crate::support::elements(rt).has("start-title"));
    click(&mut app.rt, "composer");
    option_p(app);
    app.pump_until("the probed models", |rt| rt.find("model-row-0").is_some());
    settle(&mut app.rt);
}

fn seed_three_stashes(app: &mut TestApp) {
    command_session(app);
    // 3rd oldest: single-line prompt
    type_text(&mut app.rt, "Check if Cmd+S conflicts with any Rune keymap handler");
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
    // 2nd oldest: multi-line prompt
    app.advance_clock(46 * 60 * 1000);
    type_text(
        &mut app.rt,
        "Write unit tests for ComposerDoc::swept() covering the\n30-day expiration boundary and orphan attachment blob cleanup",
    );
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
    // Newest: multi-line prompt + 2 image attachments
    app.advance_clock(14 * 60 * 1000);
    type_text(
        &mut app.rt,
        "Before refactoring ComposerDoc, let's check how multi-machine\nmerge_composer handles remote drafts when offline",
    );
    crate::chat::images::paste(app, 24);
    crate::chat::images::attached(app, 1);
    crate::chat::images::paste(app, 16);
    crate::chat::images::attached(app, 2);
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
}

/// Immediately after ⌘S: cleared composer with `Stash 3` chip and inline `✓ Stashed · ⌘S to recall` hint.
fn stash_hint(app: &mut TestApp, _: (f32, f32)) {
    seed_three_stashes(app);
}

/// Empty composer with Stash Popover open above it (3 stashed prompts, newest with 2 image attachment chips).
fn stash_popover(app: &mut TestApp, _: (f32, f32)) {
    seed_three_stashes(app);
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
}

/// Non-empty composer with Stash Popover open showing `Swap ↵`, missing-blob degraded chip and an image-only entry.
fn stash_swap(app: &mut TestApp, _: (f32, f32)) {
    use ccm_domain::backend::composer::{ComposerCommand, StashAttachment, StashEntry, session_key};
    command_session(app);
    // Image-only draft
    crate::chat::images::paste(app, 20);
    crate::chat::images::attached(app, 1);
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
    // Entry with a missing attachment blob
    app.advance_clock(2 * 86_400_000);
    let key = session_key(&app.sid(HOSTED));
    let missing_blob = format!("{}.png", "b".repeat(64));
    let entry = StashEntry {
        id: "stash-missing".into(),
        text: "Compare this error screenshot with the light theme layout".into(),
        attachments: vec![StashAttachment {
            blob: missing_blob,
            name: Some("broken-shot.png".into()),
            media_type: "image/png".into(),
            bytes: 48_000,
        }],
        at_ms: 0,
    };
    app.rt.update(|s, _| s.shared().compose_for_test(ComposerCommand::PushStash { key, entry }));
    app.pump_until("2 stashes", |rt| rt.state.session().stash_count() == 2);
    settle(&mut app.rt);
    app.advance_clock(3 * 86_400_000);
    type_text(&mut app.rt, "Quick question: does make test-client cover ccm-domain?");
    click(&mut app.rt, "stash-chip");
    app.pump_until("missing blob settled", |rt| elements(rt).texts_under("stash-att-0").iter().any(|t| t.contains("missing")));
    settle(&mut app.rt);
}

/// Narrow pane (< 30 em): collapsed Stash chip showing archive icon + tabular count without the "Stash" label.
pub(super) fn stash_narrow(app: &mut TestApp, _: (f32, f32)) {
    seed_three_stashes(app);
    assert_narrow(app);
    assert!(!elements(&app.rt).has("stash-label"));
}

fn agy_neon_minimal_seed() -> Seed {
    use ccm_core::persist::InfoStore;
    use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
    use std::collections::BTreeMap;
    const AGY_SID: &str = "44444444-5555-6666-7777-888888888888";
    let model = |id: &str, label: &str, efforts: &[&str]| ModelChoice {
        id: id.into(),
        label: label.into(),
        efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
        ..ModelChoice::default()
    };
    let agy_info = ChatInfo {
        provider: Provider::Agy,
        models: vec![
            model("gemini-4-neon", "Gemini Neon", &["low", "medium", "high", "xhigh"]),
            model("gemini-helium", "Gemini Helium", &["minimal", "low", "medium", "high", "xhigh"]),
        ],
        default_model: Some("gemini-4-neon".into()),
        ..ChatInfo::default()
    };
    Seed::new()
        .copy(|root, ids| {
            let store = ccm_core::real::agy_store(&root.join("agy-home"));
            let batch = [ccm_core::testkit::AgyStep::Prompt("Hi"), ccm_core::testkit::AgyStep::Reply("Ready to help.")];
            ccm_core::testkit::agy_appends(&store, AGY_SID, root, &[&batch]).unwrap_or_else(|e| panic!("{e}"));
            ids.insert("agy-neon".into(), AGY_SID.into());
        })
        .files(move |config, _| {
            let mut infos = BTreeMap::new();
            infos.insert(Provider::Agy, agy_info.clone());
            InfoStore::new(config.chat_info_json()).save(&infos).unwrap_or_else(|e| panic!("{e}"));
        })
}

/// An Agy reply showing `Gemini Neon` in its header while the model picker selects `Gemini Helium` at `minimal`.
fn agy_neon_minimal(app: &mut TestApp, _: (f32, f32)) {
    app.pump_until("agy's cached models", |rt| rt.state.session().data().info_on(&ccm_domain::MachineId::Local, Provider::Agy).is_some());
    crate::chat::show(app, "agy-neon");
    app.pump_until("the agy reply", |rt| elements(rt).text_in("reading-column", "model") == Some("Gemini Neon"));
    option_p(app);
    settle(&mut app.rt);
    click(&mut app.rt, "model-row-1");
    settle(&mut app.rt);
    option_p(app);
    settle(&mut app.rt);
    click(&mut app.rt, "level-minimal");
    settle(&mut app.rt);
    assert_levels_fit(app, &["minimal", "low", "medium", "high", "xhigh"]);
}
