//! The model panel on a session its own host runs: a model, an effort and ultracode reach its CLI as they are pressed
//! and are the session's pick at once, a second press before the CLI answers building on the first; with no host
//! running, a change reaches core for the next start; ⌘↵ saves the session's choice and provider for new sessions,
//! and the footer names another provider's default from its cached models; a stored pick that holds a mode never
//! sends it. A press outside the panel or on its chip closes it and still reaches what it lands on; a press inside, a
//! wheel and the box's keys leave it open.

use std::collections::BTreeMap;

use ccm_core::persist::{ConfigStore, InfoStore};
use ccm_domain::Provider;
use ccm_domain::SessionState::{Idle, Running};
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
use ccm_domain::backend::composer::{Pick, default_key, session_key};
use rune::{Key, Mods};

use super::{HOSTED, enter, on_wire, show, text_of};
use crate::support::{INTERRUPT, Replay, Seed, TestApp, click, cursor_over, elements, focused, press, rect, settle, type_text};
use crate::test_app::NOW_MS;
use ccm_ui::state::chat::reveal::{MODEL_MENU, model_row};
use ccm_ui::views::chat::{COMPOSER, MODEL_CHIP};

const MODE: &str = "set_permission_mode";

/// `seed` with `HOSTED` after a turn on its own host, the caret in its box.
fn hosted(seed: Seed) -> TestApp {
    let mut app = seed.replay(HOSTED, Replay::new("claude-wire/turn-reply")).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.until_host(HOSTED, Idle);
    app.pump_until("its CLI's models", |rt| rt.state.session().chat().is_some_and(|c| c.own_info));
    settle(&mut app.rt);
    app
}

fn option_p(app: &mut TestApp) {
    press(&mut app.rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    settle(&mut app.rt);
}

fn key(app: &mut TestApp, key: Key) {
    press(&mut app.rt, key, Mods::default());
    settle(&mut app.rt);
}

/// `HOSTED`'s stored pick as every window sees it now.
fn session_pick(app: &TestApp) -> Option<Pick> {
    app.rt.state.shared().composer_doc().picks.get(&session_key(&app.sid(HOSTED))).cloned()
}

fn open(app: &TestApp) -> bool {
    app.rt.state.session().chat.model.is_some()
}

#[test]
fn a_model_an_effort_and_ultracode_reach_the_running_cli_as_they_are_pressed() {
    let mut app = hosted(Seed::new());
    option_p(&mut app);
    assert_eq!(elements(&app.rt).text_in("model-row-0", "label"), Some("Opus 5.5"), "default and opus are one row, by its resolved name");
    key(&mut app, Key::Text("2".into()));
    assert!(!open(&app), "a model closes the panel");
    assert_eq!(session_pick(&app).and_then(|p| p.model).as_deref(), Some("fable"), "the session's pick at once");
    assert_eq!(on_wire(&mut app, HOSTED, "\"model\":\"fable\""), 1, "and on its CLI's wire");
    option_p(&mut app);
    key(&mut app, Key::Right);
    assert!(open(&app), "an effort leaves it open");
    let effort = session_pick(&app).and_then(|p| p.effort);
    assert_eq!(effort.as_deref(), Some("high"), "a step up from medium, the level its file says it ran at");
    assert_eq!(on_wire(&mut app, HOSTED, "\"effortLevel\":\"high\""), 1);
    key(&mut app, Key::Text("u".into()));
    assert_eq!(session_pick(&app).and_then(|p| p.ultracode), Some(true));
    assert_eq!(on_wire(&mut app, HOSTED, "\"ultracode\":true"), 1);
    assert!(app.rt.find("ultracode-on").is_some(), "the toggle shows it at once");
    key(&mut app, Key::Right);
    assert_eq!(on_wire(&mut app, HOSTED, "\"effortLevel\":\"xhigh\""), 1);
    assert_eq!(on_wire(&mut app, HOSTED, "\"ultracode\":true"), 2, "sent again after the effort, which turns it off");
    assert_eq!(app.rt.state.session().chat_chip(false), "Fable 5.2 · xhigh · ultracode");
    assert_eq!(on_wire(&mut app, HOSTED, MODE), 0, "no mode, ever");
}

/// `HOSTED` stored with `pick` (JSON) from an earlier run.
fn picked(pick: serde_json::Value) -> Seed {
    Seed::new().files(move |config, ids| {
        let doc = serde_json::json!({ "version": 1, "picks": { ids[HOSTED].clone(): pick } });
        std::fs::write(config.composer_json(), doc.to_string()).unwrap_or_else(|e| panic!("{e}"));
    })
}

#[test]
fn a_second_step_before_the_cli_answers_builds_on_the_first() {
    let mut app = hosted(picked(serde_json::json!({ "effort": "high", "at_ms": NOW_MS })));
    let effort = app.rt.state.session().chat().and_then(|c| c.settings.effort.clone());
    assert_eq!(effort.as_deref(), Some("high"), "the host started at high");
    option_p(&mut app);
    key(&mut app, Key::Right);
    key(&mut app, Key::Right);
    assert_eq!(session_pick(&app).and_then(|p| p.effort).as_deref(), Some("max"), "high, xhigh, then max");
    assert_eq!((on_wire(&mut app, HOSTED, "\"effortLevel\":\"xhigh\""), on_wire(&mut app, HOSTED, "\"effortLevel\":\"max\"")), (1, 1));
    assert_eq!(app.rt.state.session().model_shown().effort.as_deref(), Some("max"), "the strip marks it before the CLI answers");
    press(&mut app.rt, Key::Enter, Mods { cmd: true, logo: true, ..Mods::default() });
    settle(&mut app.rt);
    let saved = app.rt.state.shared().composer_doc().picks.get(&default_key(Provider::Claude)).and_then(|p| p.effort.clone());
    assert_eq!(saved.as_deref(), Some("max"), "⌘↵ saves what the panel shows");
}

#[test]
fn ultracode_turned_off_with_no_host_running_holds_for_the_next_start() {
    let seed = picked(serde_json::json!({ "ultracode": true, "at_ms": NOW_MS }));
    let mut app = seed.replay(HOSTED, Replay::new("claude-wire/turn-reply").flags(&["--exit-code", "0"])).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.pump_until("its host gone after the turn", |rt| rt.state.session().chat().is_some_and(|c| !c.hosted() && c.exit.is_some()));
    settle(&mut app.rt);
    let wanted = |rt: &rune::Runtime<ccm_ui::WindowShell>| rt.state.session().chat().and_then(|c| c.settings.ultracode);
    assert_eq!(wanted(&app.rt), Some(true), "the host started with ultracode on");
    option_p(&mut app);
    key(&mut app, Key::Text("u".into()));
    assert_eq!(session_pick(&app).and_then(|p| p.ultracode), Some(false));
    app.pump_until("core to keep it off for the next start", move |rt| wanted(rt) == Some(false));
}

#[test]
fn save_as_default_keeps_the_sessions_choice_and_provider_for_new_sessions() {
    let mut app = hosted(Seed::new().settings(|c| c.ui.default_new_provider = Provider::Agy));
    option_p(&mut app);
    key(&mut app, Key::Text("2".into()));
    option_p(&mut app);
    key(&mut app, Key::Right);
    press(&mut app.rt, Key::Enter, Mods { cmd: true, logo: true, ..Mods::default() });
    settle(&mut app.rt);
    assert!(!open(&app), "⌘↵ closes the panel");
    let saved = app.rt.state.shared().composer_doc().picks.get(&default_key(Provider::Claude)).cloned();
    let fable = Pick {
        model: Some("fable".into()),
        effort: Some("high".into()),
        ultracode: Some(false),
        fast: None,
        at_ms: saved.as_ref().map_or(0, |p| p.at_ms),
    };
    assert_eq!(saved, Some(fable));
    assert_eq!(app.rt.state.session().config().ui.default_new_provider, Provider::Claude, "the session's provider");
    let config = app.config.clone();
    app.pump_until("the saved provider", move |_| {
        ConfigStore::new(config.config_json()).load().ui.default_new_provider == Provider::Claude
    });
    option_p(&mut app);
    assert_eq!(text_of(&app.rt, "default-text").as_deref(), Some("Fable 5.2 · high"), "the footer names it");
}

#[test]
fn the_footer_names_another_providers_default_by_its_cached_models() {
    let seed = super::start_tabs::both_cached().settings(|c| c.ui.default_new_provider = Provider::Agy).files(|config, _| {
        let pick = serde_json::json!({ "model": "gemini-4-neon", "effort": "high", "at_ms": NOW_MS });
        let doc = serde_json::json!({ "version": 1, "picks": { default_key(Provider::Agy): pick } });
        std::fs::write(config.composer_json(), doc.to_string()).unwrap_or_else(|e| panic!("{e}"));
    });
    let mut app = seed.start();
    show(&mut app, HOSTED);
    app.pump_until("Claude's cached models", |rt| rt.state.session().chat_info().is_some_and(|i| !i.models.is_empty()));
    option_p(&mut app);
    assert_eq!(app.rt.state.session().chat_provider(), Some(Provider::Claude));
    assert_eq!(text_of(&app.rt, "default-text").as_deref(), Some("Gemini 4 Neon · high"), "never the raw id");
}

#[test]
fn a_pick_stored_with_a_mode_replays_its_model_and_effort_but_never_the_mode() {
    let mut app = hosted(picked(serde_json::json!({ "model": "sonnet", "effort": "low", "mode": "plan", "at_ms": NOW_MS })));
    let applied = app.rt.state.session().chat().map(|c| c.settings.clone()).unwrap_or_default();
    let started = (applied.model.as_deref(), applied.effort.as_deref(), applied.mode.as_deref());
    assert_eq!(started, (Some("sonnet"), Some("low"), None), "the host started on the pick's model and effort, no mode");
    assert_eq!(on_wire(&mut app, HOSTED, MODE), 0, "and none went down its wire");
}

/// The pointer resting on a row lights it without moving the keyboard's highlight, so ⌥P opened under a resting cursor
/// and Enter still pick the row ↑/↓ chose; a press on a row picks that row.
#[test]
fn hovering_a_row_leaves_the_enter_target_and_a_press_picks_the_pressed_row() {
    let active = |app: &TestApp| app.rt.state.session().model_lit();
    let label = |app: &TestApp, i: usize| elements(&app.rt).text_in(&model_row(i), "label").map(str::to_owned).unwrap_or_default();
    let mut app = hosted(Seed::new());
    option_p(&mut app);
    key(&mut app, Key::Down);
    let Some(chosen) = active(&app) else { panic!("↓ highlights a row") };
    let other = if chosen == 0 { 1 } else { chosen - 1 };
    let (want, hovered) = (label(&app, chosen), label(&app, other));
    cursor_over(&mut app.rt, &model_row(other));
    settle(&mut app.rt);
    assert_eq!(active(&app), Some(chosen), "hovering {hovered:?} keeps the highlight on {want:?}");
    key(&mut app, Key::Enter);
    assert!(!open(&app), "Enter picks and closes");
    let chip = app.rt.state.session().chat_chip(false);
    assert!(chip.starts_with(&want), "Enter picks the highlighted {want:?}, not the hovered {hovered:?}: {chip}");
    option_p(&mut app);
    click(&mut app.rt, &model_row(other));
    settle(&mut app.rt);
    assert!(!open(&app), "a press picks and closes");
    let chip = app.rt.state.session().chat_chip(false);
    assert!(chip.starts_with(&hovered), "the press picks the pressed {hovered:?}: {chip}");
}

/// A press at `x`, `y` (window points), then a frame past the double-click interval for its handler's commit.
fn click_at(app: &mut TestApp, x: f32, y: f32) {
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    let past_double_click = app.rt.double_click_interval + 0.01;
    app.rt.frame(past_double_click);
    settle(&mut app.rt);
}

/// A press on empty pane outside the panel closes it, focus landing as that press puts it with no panel open; a second
/// press on the chip closes it with the box keeping the caret; a press on a level or a wheel leaves it open.
#[test]
fn a_press_outside_the_panel_or_on_its_chip_closes_it() {
    let mut app = hosted(Seed::new());
    option_p(&mut app);
    assert!(open(&app), "⌥P opens the panel");
    click(&mut app.rt, "level-high");
    settle(&mut app.rt);
    assert!(open(&app), "a press on a level leaves it open");
    assert_eq!(focused(&app.rt).as_deref(), Some(COMPOSER), "and the box keeps the caret");
    let [x, y, _, _] = app.rt.state.session().chat.pane();
    let [mx, my, mw, mh] = rect(&app.rt, MODEL_MENU);
    let (px, py) = (x + 8.0, y + 8.0);
    assert!(px < mx || px > mx + mw || py < my || py > my + mh, "the press lands outside the panel");
    click_at(&mut app, px, py);
    assert!(!open(&app), "a press on empty pane closes the panel");
    let after = focused(&app.rt);
    click(&mut app.rt, COMPOSER);
    click_at(&mut app, px, py);
    assert_eq!(after, focused(&app.rt), "focus lands as that press puts it with no panel open");
    click(&mut app.rt, COMPOSER);
    click(&mut app.rt, MODEL_CHIP);
    assert!(open(&app), "the chip opens it");
    key(&mut app, Key::Down);
    assert!(app.rt.state.session().chat.model.as_ref().is_some_and(|m| m.moved.is_some()), "↓ reaches it through the box");
    click(&mut app.rt, MODEL_CHIP);
    assert!(!open(&app), "a second press on the chip closes it, not close-then-reopen");
    assert_eq!(focused(&app.rt).as_deref(), Some(COMPOSER));
    option_p(&mut app);
    app.rt.pointer_move(px, py);
    app.rt.wheel(px, py, -40.0);
    settle(&mut app.rt);
    assert!(open(&app), "a wheel is no press and leaves the panel open");
}

/// A press on a label in the panel (the footer's "New sessions" line) is inside it: the panel stays open and the box
/// keeps the caret.
#[test]
fn a_press_on_a_label_inside_the_panel_leaves_it_open() {
    let mut app = hosted(Seed::new());
    option_p(&mut app);
    click(&mut app.rt, "default-text");
    assert!(open(&app), "the footer's label is inside the panel");
    assert_eq!(focused(&app.rt).as_deref(), Some(COMPOSER), "and the box keeps the caret");
}

/// The press that closes the panel still reaches what it lands on: Stop stops the running turn, and a press in the
/// draft moves the caret there.
#[test]
fn the_press_that_closes_the_panel_still_stops_the_turn_and_moves_the_caret() {
    let mut app = super::sent(Seed::new(), Replay::new("claude-wire/turn-interrupt-text"), "Explain it slowly.", Running);
    option_p(&mut app);
    assert!(open(&app));
    click(&mut app.rt, "chat-action");
    settle(&mut app.rt);
    assert!(!open(&app), "a press on Stop closes the panel");
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains(INTERRUPT));
    assert!(stopped, "and stops the turn: {}", app.wire(HOSTED));
    type_text(&mut app.rt, "hello world");
    key(&mut app, Key::Home);
    let caret = |app: &TestApp| app.rt.state.session().chat.draft.focus;
    assert_eq!(caret(&app), 0);
    option_p(&mut app);
    // The panel hangs over the draft from the chip; press the draft right of it, past the text's end.
    let [x, y, w, h] = rect(&app.rt, COMPOSER);
    let [mx, _, mw, _] = rect(&app.rt, MODEL_MENU);
    let px = x + w - 4.0;
    assert!(px > mx + mw, "the draft reaches past the panel");
    click_at(&mut app, px, y + h * 0.5);
    assert!(!open(&app), "a press in the draft closes the panel");
    assert_eq!(caret(&app), "hello world".len(), "and puts the caret where it landed");
    assert_eq!(focused(&app.rt).as_deref(), Some(COMPOSER));
}

/// An Agy session whose transcript recorded `gemini-4-neon-high` shows the CLI's display name (`Gemini Neon`) in its
/// reply header and Session Details, and selecting a model offering `minimal` shows `◌ minimal` in the effort strip.
#[test]
fn agy_reply_header_details_and_minimal_effort_use_cli_display_names() {
    const AGY_SID: &str = "33333333-4444-5555-6666-777777777777";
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
    let mut app = Seed::new()
        .copy(|root, ids| {
            let store = ccm_core::real::agy_store(&root.join("agy-home"));
            let batch = [ccm_core::testkit::AgyStep::Prompt("Hi"), ccm_core::testkit::AgyStep::Reply("Hello back.")];
            ccm_core::testkit::agy_appends(&store, AGY_SID, root, &[&batch]).unwrap_or_else(|e| panic!("{e}"));
            ids.insert("agy-neon".into(), AGY_SID.into());
        })
        .files(move |config, _| {
            let mut infos = BTreeMap::new();
            infos.insert(Provider::Agy, agy_info.clone());
            InfoStore::new(config.chat_info_json()).save(&infos).unwrap_or_else(|e| panic!("{e}"));
        })
        .start();
    app.pump_until("agy's cached models", |rt| rt.state.session().data().info_on(&ccm_domain::MachineId::Local, Provider::Agy).is_some());
    show(&mut app, "agy-neon");
    app.pump_until("the agy reply", |rt| elements(rt).text_in("reading-column", "model").is_some());
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text_in("reading-column", "model"), Some("Gemini Neon"), "reply header uses CLI display name");

    click(&mut app.rt, "header-details");
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text("model-0"), Some("Gemini Neon ×1 (high)"), "details popover uses CLI display name");
    key(&mut app, Key::Escape);

    click(&mut app.rt, COMPOSER);
    option_p(&mut app);
    click(&mut app.rt, &model_row(1));
    settle(&mut app.rt);
    option_p(&mut app);
    assert!(elements(&app.rt).has("level-minimal"), "Helium's minimal level appears in the effort strip");
    assert_eq!(elements(&app.rt).texts_under("level-minimal"), vec!["◌", "minimal"]);
    click(&mut app.rt, "level-minimal");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().chat_chip(false), "Gemini Helium · minimal");
}
