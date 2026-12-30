//! Settings (⌘,): opened and closed by ⌘, wherever focus is, closed by Escape after a picker or field takes its own;
//! every control saves the whole document at once; the dialog fits a small window and scrolls; About names the build.

use ccm_domain::Provider;
use ccm_domain::backend::settings::Config;
use ccm_ui::WindowShell;
use ccm_ui::tokens::layout::{SIDEBAR_MAX, SIDEBAR_MIN};
use rune::{Key, Mods, Runtime};

use crate::support::{
    CMD, NARROW, Replay, Seed, TestApp, click, cmd, elements, escape, focused, inbox, menu_item, press, rect, stored_settings, type_text,
};

/// A window the whole dialog fits in unscrolled, so every control is pressed where it is drawn.
const ROOMY: (f32, f32) = (1280.0, 1800.0);

fn opened(size: (f32, f32)) -> TestApp {
    let mut app = inbox().size(size).start();
    cmd(&mut app.rt, ',');
    assert!(app.rt.state.session().settings_open());
    app
}

/// Frames until `config.json` holds `want`.
fn saved_as(app: &mut TestApp, what: &str, want: &Config) {
    let (config, wanted) = (app.config.clone(), want.clone());
    app.pump_until(what, move |_| ccm_core::persist::ConfigStore::new(config.config_json()).load() == wanted);
}

/// Presses `key` and checks it saved exactly what was stored with `change` applied, and the window reads it back.
fn saves(app: &mut TestApp, key: &str, change: impl FnOnce(&mut Config)) {
    let mut want = app.rt.state.session().config().clone();
    change(&mut want);
    click(&mut app.rt, key);
    saved_as(app, &format!("{key} saving the whole document with one change"), &want);
    app.pump_until(&format!("{key} read back"), |rt| rt.state.session().config() == &want);
}

/// Opens the picker keyed `picker` and picks its item labelled `label`.
fn pick(app: &mut TestApp, picker: &str, label: &str, change: impl FnOnce(&mut Config)) {
    click(&mut app.rt, picker);
    let item = menu_item(&app.rt, label);
    saves(app, &item, change);
    assert!(app.rt.state.session().open_menu_kind().is_none(), "a pick closes the picker");
}

fn enter(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Enter, Mods::default());
}

/// Focuses the agy binary field with what it holds selected, so typing replaces it.
fn agy_field(rt: &mut Runtime<WindowShell>) {
    click(rt, "agy-binary");
    press(rt, Key::Command('a'), CMD);
}

#[test]
fn cmd_comma_opens_and_closes_settings_with_or_without_focus() {
    let mut app = Seed::new().size(ROOMY).start();
    let rt = &mut app.rt;
    assert_eq!(focused(rt), None, "the window's own key hook takes ⌘, with nothing focused");
    cmd(rt, ',');
    assert!(elements(rt).has("settings"));
    cmd(rt, ',');
    assert!(!rt.state.session().settings_open(), "⌘, from the dialog's own preview closes it");

    click(rt, "session-filter");
    assert_eq!(focused(rt).as_deref(), Some("session-filter"));
    cmd(rt, ',');
    assert!(rt.state.session().settings_open(), "the root's preview takes ⌘, from a focused field");
    click(rt, "agy-binary");
    assert_eq!(focused(rt).as_deref(), Some("agy-binary"));
    cmd(rt, ',');
    assert!(!rt.state.session().settings_open(), "⌘, closes it from its own field");

    cmd(rt, ',');
    click(rt, "settings-default-mode");
    assert!(rt.state.session().open_menu_kind().is_some());
    escape(rt);
    assert!(rt.state.session().open_menu_kind().is_none() && rt.state.session().settings_open(), "Escape closes the picker first");
    click(rt, "settings-default-mode");
    cmd(rt, ',');
    assert!(rt.state.session().overlays.layers().is_empty(), "⌘, closes the dialog and the picker over it");
}

#[test]
fn every_control_saves_the_whole_document() {
    let mut app = opened(ROOMY);
    saves(&mut app, "theme-system", |c| c.theme = "system".into());
    saves(&mut app, "font-size-up", |c| c.typography.font_size = 15);
    saves(&mut app, "font-size-down", |c| c.typography.font_size = 14);
    saves(&mut app, "density-compact", |c| c.typography.density = "compact".into());
    saves(&mut app, "density-comfortable", |c| c.typography.density = "comfortable".into());
    saves(&mut app, "reading-wide", |c| c.ui.reading_column = "wide".into());
    saves(&mut app, "setting-sidebar-collapsed", |c| c.ui.sidebar_collapsed = true);
    saves(&mut app, "sidebar-width-up", |c| c.ui.sidebar_width = 340);
    saves(&mut app, "sidebar-width-down", |c| c.ui.sidebar_width = 320);
    pick(&mut app, "settings-default-mode", "Inputs", |c| c.appearance.default_mode = "inputs".into());
    pick(&mut app, "settings-ui-font", "Inter", |c| c.typography.ui_font = "inter".into());
    pick(&mut app, "settings-default-project", "core", |c| c.ui.default_project = "name:core".into());
    pick(&mut app, "settings-default-project", "None", |c| c.ui.default_project.clear());
    pick(&mut app, "settings-default-provider", "Antigravity (agy)", |c| c.ui.default_provider = Some(Provider::Agy));
    assert_eq!(app.rt.state.session().filters.provider, None, "changing default provider leaves the current window unfiltered");
    assert_eq!(app.rt.state.session().config().ui.default_new_provider, Provider::Claude, "default_new_provider stays independent");
    pick(&mut app, "settings-default-provider", "All providers", |c| c.ui.default_provider = None);
    saves(&mut app, "setting-skip-permissions", |c| c.sessions.even_more_dangerously_skip_permissions = true);
    for retired in ["setting-chat-pane", "setting-capture-chats"] {
        assert!(!elements(&app.rt).has(retired), "{retired}: Settings offers no switch that nothing at runtime reads");
    }
    saves(&mut app, "agy-mode-plan", |c| c.sessions.agy.execution_mode = "plan".into());
    saves(&mut app, "setting-agy-auto-approve", |c| c.sessions.agy.auto_approve = false);
    saves(&mut app, "setting-agy-sandbox", |c| c.sessions.agy.sandbox = true);
    saves(&mut app, "setting-opencode-auto-approve", |c| c.sessions.opencode.auto_approve = false);
    assert!(!elements(&app.rt).has("setting-opencode-sandbox"), "OpenCode has none to switch");
    saves(&mut app, "setting-publish-status", |c| c.integrations.publish_status = true);

    agy_field(&mut app.rt);
    type_text(&mut app.rt, " ~/bin/agy ");
    let mut want = app.rt.state.session().config().clone();
    want.sessions.agy.binary_path = "~/bin/agy".into();
    enter(&mut app.rt);
    saved_as(&mut app, "the trimmed path on Return", &want);
    saves(&mut app, "agy-binary-reset", |c| c.sessions.agy.binary_path.clear());
}

#[test]
fn a_custom_font_is_typed_into_its_own_field() {
    let mut app = opened(ROOMY);
    pick(&mut app, "settings-mono-font", "Custom…", |c| c.typography.mono_font.clear());
    assert_eq!(focused(&app.rt).as_deref(), Some("mono-font-custom"), "picking Custom… focuses the family field");
    type_text(&mut app.rt, "Iosevka");
    let mut want = app.rt.state.session().config().clone();
    want.typography.mono_font = "Iosevka".into();
    enter(&mut app.rt);
    saved_as(&mut app, "the custom family", &want);
    app.pump_until("the family read back", |rt| elements(rt).text_in("settings-mono-font", "value") == Some("Iosevka"));
    assert_eq!(family(&app.rt, "about-version").as_deref(), Some("Menlo"), "drawn in it, else in Menlo after it");
    pick(&mut app, "settings-mono-font", "Menlo", |c| c.typography.mono_font = "menlo".into());
    assert!(!elements(&app.rt).has("mono-font-custom"), "a preset needs no family field");
}

/// A later save is the witness: a save the blur had made would be on disk before it.
#[test]
fn escape_in_the_binary_field_puts_it_back_and_keeps_the_dialog() {
    let mut app = opened(ROOMY);
    let stored = app.rt.state.session().config().sessions.agy.binary_path.clone();
    agy_field(&mut app.rt);
    type_text(&mut app.rt, "/tmp/agy");
    escape(&mut app.rt);
    let rt = &app.rt;
    assert!(rt.state.session().settings_open(), "the field took Escape");
    assert_eq!(rt.state.session().settings_drafts.edit(ccm_ui::state::TextSetting::AgyBinary).text, stored, "back to what is stored");
    assert_ne!(focused(rt).as_deref(), Some("agy-binary"), "and focus left it");
    saves(&mut app, "density-compact", |c| c.typography.density = "compact".into());
    assert_eq!(stored_settings(&app).sessions.agy.binary_path, stored, "nothing was saved, not even on the blur");
    escape(&mut app.rt);
    assert!(!app.rt.state.session().settings_open(), "the next Escape closes the dialog");
}

#[test]
fn a_press_that_blurs_a_typed_field_keeps_both_changes() {
    let mut app = opened(ROOMY);
    agy_field(&mut app.rt);
    type_text(&mut app.rt, "/opt/agy");
    click(&mut app.rt, "setting-agy-sandbox");
    let config = app.config.clone();
    let both = move |_: &Runtime<WindowShell>| {
        let last = ccm_core::persist::ConfigStore::new(config.config_json()).load();
        (last.sessions.agy.binary_path.as_str(), last.sessions.agy.sandbox) == ("/opt/agy", true)
    };
    app.pump_until("the blur's save, then the press's", both);
}

#[test]
fn the_font_size_stops_at_its_range() {
    let mut app = opened(ROOMY);
    for _ in 0..8 {
        click(&mut app.rt, "font-size-up");
    }
    assert_eq!(app.rt.state.session().config().typography.font_size, 18);
    assert_eq!(elements(&app.rt).text_in("font-size", "value"), Some("18 pt"));
    let config = app.config.clone();
    app.pump_until("18 pt saved", move |_| ccm_core::persist::ConfigStore::new(config.config_json()).load().typography.font_size == 18);
}

#[test]
fn the_sidebar_width_stops_at_the_range_a_drag_has() {
    let mut app = opened(ROOMY);
    for _ in 0..16 {
        click(&mut app.rt, "sidebar-width-up");
    }
    assert_eq!(app.rt.state.session().config().ui.sidebar_width, SIDEBAR_MAX);
    assert_eq!(elements(&app.rt).text_in("sidebar-width", "value"), Some("600 pt"));
    for _ in 0..24 {
        click(&mut app.rt, "sidebar-width-down");
    }
    assert_eq!(app.rt.state.session().config().ui.sidebar_width, SIDEBAR_MIN);
    let config = app.config.clone();
    app.pump_until("200 pt saved", move |_| {
        ccm_core::persist::ConfigStore::new(config.config_json()).load().ui.sidebar_width == SIDEBAR_MIN
    });
}

#[test]
fn the_dialog_fits_a_small_window_and_scrolls_to_about() {
    let mut app = opened(NARROW);
    let rt = &mut app.rt;
    let [x, y, w, h] = rect(rt, "settings");
    assert!(x >= 0.0 && y >= 0.0 && x + w <= NARROW.0 && y + h <= NARROW.1, "the dialog inside the window: {:?}", [x, y, w, h]);
    let body = rect(rt, "settings-body");
    let about = |rt: &Runtime<WindowShell>| rect(rt, "about-version")[1];
    assert!(about(rt) > body[1] + body[3], "About starts below the fold");
    for _ in 0..40 {
        rt.wheel(body[0] + body[2] / 2.0, body[1] + body[3] / 2.0, -200.0);
        rt.frame(1.0 / 60.0);
    }
    assert!(about(rt) < body[1] + body[3], "the body scrolls to About");
}

#[test]
fn the_scroll_bar_runs_down_the_cards_edge_clear_of_every_text_and_control() {
    let mut app = opened(NARROW);
    let rt = &mut app.rt;
    bar_clear(rt, "at the top");
    let body = rect(rt, "settings-body");
    for _ in 0..40 {
        rt.wheel(body[0] + body[2] / 2.0, body[1] + body[3] / 2.0, -200.0);
        rt.frame(1.0 / 60.0);
    }
    bar_clear(rt, "scrolled to the end");
}

/// The body's scroll bar shows at rest while it overflows and runs down the card's own right edge, in a gutter of its
/// own: no text or control reaches under it, at the top of the body or scrolled to its end, since the body keeps its
/// padding inside the scroll.
fn bar_clear(rt: &Runtime<WindowShell>, when: &str) {
    let all = rt.elements();
    let in_body = |path: &str, part: &str| path.contains(&format!("settings-body-scroll-area/{part}"));
    let Some(bar) = all.iter().find(|e| !e.exiting && in_body(&e.path, "scroll-bar") && e.key.as_deref() == Some("scroll-bar")) else {
        panic!("{when}: Settings' body has no scroll bar")
    };
    let thumb = all.iter().find(|e| in_body(&e.path, "scroll-bar/") && e.key.as_deref() == Some("thumb")).map(|e| e.rect);
    assert!(bar.opacity == 1.0 && thumb.is_some_and(|r| r[3] > 0.0), "{when}: the bar shows at rest: {bar:?} {thumb:?}");
    let [cx, _, cw, _] = rect(rt, "settings");
    let edge = cx + cw - ccm_ui::tokens::size::BORDER;
    assert!((bar.rect[0] + bar.rect[2] - edge).abs() < 1.0, "{when}: the bar {:?} runs down the card's edge at {edge}", bar.rect);
    let crosses = |r: [f32; 4]| {
        let (x0, y0) = (r[0].max(bar.rect[0]), r[1].max(bar.rect[1]));
        (r[0] + r[2]).min(bar.rect[0] + bar.rect[2]) > x0 && (r[1] + r[3]).min(bar.rect[1] + bar.rect[3]) > y0
    };
    let under: Vec<String> = all
        .iter()
        .filter(|e| !e.exiting && in_body(&e.path, "settings-body/") && (e.text.is_some() || e.focusable))
        .filter(|e| e.visible[2] > 0.0 && e.visible[3] > 0.0 && crosses(e.visible))
        .map(|e| format!("{} {:?}", e.key.clone().unwrap_or_else(|| e.path.clone()), e.visible))
        .collect();
    assert!(under.is_empty(), "{when}: under the bar {:?}: {under:#?}", bar.rect);
}

#[test]
fn about_names_the_build_and_integrations_the_status_file() {
    let app = opened(ROOMY);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("about-name"), Some(ccm_ui::TITLE));
    assert_eq!(tree.text("about-version"), Some(env!("CARGO_PKG_VERSION")));
    assert_eq!(tree.text("about-rune"), Some(ccm_ui::RUNE_REV));
    let folder = app.config.path().file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    assert!(
        tree.text("about-config-dir").is_some_and(|t| t.ends_with(&folder)),
        "the Manager's folder: {:?}",
        tree.text("about-config-dir")
    );
    assert!(tree.text("publish-status-hint").is_some_and(|t| t.contains("session-status.json") && !t.contains("Tauri")));
    assert!(tree.text("skip-permissions-hint").is_some_and(|t| t.contains("dangerous")));
}

/// The family the element keyed `key` is drawn in, as the text stack resolved it.
fn family(rt: &Runtime<WindowShell>, key: &str) -> Option<String> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting)?.text_style?.family
}

#[test]
fn the_ui_and_mono_fonts_reach_what_the_window_draws() {
    let mut app = Seed::new().size(ROOMY).start();
    let login = app.row("inbox/login");
    click(&mut app.rt, &login);
    let cwd = |rt: &mut Runtime<WindowShell>| {
        click(rt, "header-details");
        let family = family(rt, "details-cwd");
        escape(rt);
        family
    };
    let (ui, mono) = (family(&app.rt, "session-name"), cwd(&mut app.rt));
    assert_ne!(ui, mono, "the session's folder is code, drawn in the mono font: {ui:?} {mono:?}");
    cmd(&mut app.rt, ',');
    pick(&mut app, "settings-ui-font", "Helvetica Neue", |c| c.typography.ui_font = "helvetica".into());
    pick(&mut app, "settings-mono-font", "Menlo", |c| c.typography.mono_font = "menlo".into());
    escape(&mut app.rt);
    assert_eq!(family(&app.rt, "session-name").as_deref(), Some("Helvetica Neue"), "the session's name in the UI font");
    assert_eq!(cwd(&mut app.rt).as_deref(), Some("Menlo"), "its folder in the mono font");
}

#[test]
fn settings_close_a_menu_open_under_them() {
    let mut app = Seed::new().size(ROOMY).start();
    let rt = &mut app.rt;
    click(rt, "filter-time");
    assert!(elements(rt).has("menu"));
    cmd(rt, ',');
    assert!(rt.state.session().settings_open() && !elements(rt).has("menu"), "⌘, from inside a menu leaves no menu under Settings");
    escape(rt);
    assert!(!rt.state.session().settings_open() && !elements(rt).has("menu"), "Escape leaves nothing behind");
}

#[test]
fn the_agy_binary_says_which_agy_it_runs_or_why_none() {
    let says = |rt: &Runtime<WindowShell>| elements(rt).text("agy-resolved").map(str::to_owned).unwrap_or_default();
    let mut refused = opened(ROOMY);
    refused.pump_until("why this copy runs no agy", |rt| says(rt).contains("Set CCM_AGY_HOME to a separate home"));

    let mut app = inbox().size(ROOMY).replay_agy(Replay::new("agy-wire/acp-session")).start();
    cmd(&mut app.rt, ',');
    let ours = app.config.path().join("cli/agy").display().to_string();
    app.pump_until("the agy it runs", |rt| says(rt) == format!("Runs {ours}"));
    agy_field(&mut app.rt);
    type_text(&mut app.rt, "/nope/agy");
    enter(&mut app.rt);
    app.pump_until("why none runs", |rt| says(rt).contains("/nope/agy is not an executable"));
}

/// The Codex hint says what the two checkboxes make Codex do now, never a setting and its alternative.
#[test]
fn the_codex_hint_says_what_codex_does_for_each_pair_of_checkboxes() {
    let says = |rt: &Runtime<WindowShell>| elements(rt).text("codex-hint").map(str::to_owned).unwrap_or_default();
    let after = " Applies to sessions started after the change.";
    let mut app = opened(ROOMY);
    let want = format!(
        "Codex runs commands without asking (approvalPolicy never) and with full disk and network access (sandbox \
         danger-full-access).{after}"
    );
    assert_eq!(says(&app.rt), want, "the defaults: auto-approve on, sandbox off");
    saves(&mut app, "setting-codex-sandbox", |c| c.sessions.codex.sandbox = true);
    let want = format!(
        "Codex runs commands without asking (approvalPolicy never) and writes only inside the session's folder (sandbox \
         workspace-write).{after}"
    );
    assert_eq!(says(&app.rt), want);
    saves(&mut app, "setting-codex-auto-approve", |c| c.sessions.codex.auto_approve = false);
    let want = format!(
        "Codex asks before commands that need approval (approvalPolicy on-request) and writes only inside the session's \
         folder (sandbox workspace-write).{after}"
    );
    assert_eq!(says(&app.rt), want);
    saves(&mut app, "setting-codex-sandbox", |c| c.sessions.codex.sandbox = false);
    let want = format!(
        "Codex asks before commands that need approval (approvalPolicy on-request) and runs them with full disk and \
         network access (sandbox danger-full-access).{after}"
    );
    assert_eq!(says(&app.rt), want);
}
