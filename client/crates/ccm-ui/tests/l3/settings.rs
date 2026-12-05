//! Settings (⌘,): opened and closed by ⌘, wherever focus is, closed by Escape after a picker or field takes its own;
//! every control saves the whole document at once; the dialog fits a small window and scrolls; About names the build.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_domain::backend::settings::Config;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use crate::support::{NARROW, click, cmd, elements, escape, focused, menu_item, press, rect, runtime_with, sent, type_text};

/// A window the whole dialog fits in unscrolled, so every control is pressed where it is drawn.
const ROOMY: (f32, f32) = (1280.0, 1800.0);

fn opened(size: (f32, f32)) -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_with(Arc::clone(&backend), size, true);
    cmd(&mut rt, ',');
    assert!(rt.state.settings_open());
    (backend, rt)
}

/// The last document saved.
fn saved(backend: &FakeBackend) -> Option<Config> {
    sent(backend, |c| if let Command::SaveSettings(c) = c { Some(c) } else { None }).pop()
}

/// Presses `key` and checks it saved exactly what was stored with `change` applied.
fn saves(backend: &FakeBackend, rt: &mut Runtime<State>, key: &str, change: impl FnOnce(&mut Config)) {
    let mut want = rt.state.config().clone();
    change(&mut want);
    click(rt, key);
    assert_eq!(saved(backend).as_ref(), Some(&want), "{key} saves the whole document with one change");
    assert_eq!(rt.state.config(), &want, "{key}: the window reads it back at once");
}

/// Opens the picker keyed `picker` and picks its item labelled `label`.
fn pick(backend: &FakeBackend, rt: &mut Runtime<State>, picker: &str, label: &str, change: impl FnOnce(&mut Config)) {
    click(rt, picker);
    let item = menu_item(rt, label);
    saves(backend, rt, &item, change);
    assert!(rt.state.open_menu_kind().is_none(), "a pick closes the picker");
}

fn enter(rt: &mut Runtime<State>) {
    press(rt, Key::Enter, Mods::default());
}

#[test]
fn cmd_comma_opens_and_closes_settings_with_or_without_focus() {
    let mut rt = runtime_with(Arc::new(FakeBackend::new()), ROOMY, true);
    assert_eq!(focused(&rt), None, "the window's own key hook takes ⌘, with nothing focused");
    cmd(&mut rt, ',');
    assert!(elements(&rt).has("settings"));
    cmd(&mut rt, ',');
    assert!(!rt.state.settings_open(), "⌘, from the dialog's own preview closes it");

    click(&mut rt, "session-filter");
    assert_eq!(focused(&rt).as_deref(), Some("session-filter"));
    cmd(&mut rt, ',');
    assert!(rt.state.settings_open(), "the root's preview takes ⌘, from a focused field");
    click(&mut rt, "agy-binary");
    assert_eq!(focused(&rt).as_deref(), Some("agy-binary"));
    cmd(&mut rt, ',');
    assert!(!rt.state.settings_open(), "⌘, closes it from its own field");

    cmd(&mut rt, ',');
    click(&mut rt, "settings-default-mode");
    assert!(rt.state.open_menu_kind().is_some());
    escape(&mut rt);
    assert!(rt.state.open_menu_kind().is_none() && rt.state.settings_open(), "Escape closes the picker first");
    click(&mut rt, "settings-default-mode");
    cmd(&mut rt, ',');
    assert!(rt.state.overlays.layers().is_empty(), "⌘, closes the dialog and the picker over it");
}

#[test]
fn every_control_saves_the_whole_document() {
    let (backend, mut rt) = opened(ROOMY);
    saves(&backend, &mut rt, "theme-system", |c| c.theme = "system".into());
    saves(&backend, &mut rt, "font-size-up", |c| c.typography.font_size = 15);
    saves(&backend, &mut rt, "font-size-down", |c| c.typography.font_size = 14);
    saves(&backend, &mut rt, "density-compact", |c| c.typography.density = "compact".into());
    saves(&backend, &mut rt, "density-comfortable", |c| c.typography.density = "comfortable".into());
    saves(&backend, &mut rt, "reading-wide", |c| c.ui.reading_column = "wide".into());
    saves(&backend, &mut rt, "setting-sidebar-collapsed", |c| c.ui.sidebar_collapsed = true);
    pick(&backend, &mut rt, "settings-default-mode", "Inputs", |c| c.appearance.default_mode = "inputs".into());
    pick(&backend, &mut rt, "settings-ui-font", "Inter", |c| c.typography.ui_font = "inter".into());
    pick(&backend, &mut rt, "settings-default-project", "core", |c| c.ui.default_project = "name:core".into());
    pick(&backend, &mut rt, "settings-default-project", "None", |c| c.ui.default_project.clear());
    saves(&backend, &mut rt, "setting-skip-permissions", |c| c.sessions.even_more_dangerously_skip_permissions = true);
    saves(&backend, &mut rt, "setting-capture-chats", |c| c.sessions.capture_chats = true);
    assert!(!elements(&rt).has("setting-chat-pane"), "the chat pane is always on here, so Settings offers no switch for it");
    saves(&backend, &mut rt, "agy-mode-plan", |c| c.sessions.agy.execution_mode = "plan".into());
    saves(&backend, &mut rt, "setting-agy-auto-approve", |c| c.sessions.agy.auto_approve = false);
    saves(&backend, &mut rt, "setting-agy-sandbox", |c| c.sessions.agy.sandbox = true);
    saves(&backend, &mut rt, "setting-publish-status", |c| c.integrations.publish_status = true);

    click(&mut rt, "agy-binary");
    type_text(&mut rt, " ~/bin/agy ");
    let before = rt.state.config().clone();
    enter(&mut rt);
    let want = Config {
        sessions: {
            let mut s = before.sessions.clone();
            s.agy.binary_path = "~/bin/agy".into();
            s
        },
        ..before
    };
    assert_eq!(saved(&backend), Some(want), "Return saves the trimmed path");
    saves(&backend, &mut rt, "agy-binary-reset", |c| c.sessions.agy.binary_path.clear());
}

#[test]
fn capture_is_offered_whatever_the_shared_chat_pane_setting_says() {
    let (backend, mut rt) = opened(ROOMY);
    let mut stored = rt.state.config().clone();
    stored.sessions.chat_pane_enabled = false;
    rt.state.shared().send(Command::SaveSettings(stored));
    rt.frame(0.0);
    assert!(!rt.state.config().sessions.chat_pane_enabled, "the Tauri app's switch, off in the shared file");
    saves(&backend, &mut rt, "setting-capture-chats", |c| c.sessions.capture_chats = true);
    assert!(!rt.state.config().sessions.chat_pane_enabled, "and left as the Tauri app set it");
}

#[test]
fn a_custom_font_is_typed_into_its_own_field() {
    let (backend, mut rt) = opened(ROOMY);
    pick(&backend, &mut rt, "settings-mono-font", "Custom…", |c| c.typography.mono_font.clear());
    assert_eq!(focused(&rt).as_deref(), Some("mono-font-custom"), "picking Custom… focuses the family field");
    type_text(&mut rt, "Iosevka");
    enter(&mut rt);
    assert_eq!(saved(&backend).map(|c| c.typography.mono_font).as_deref(), Some("Iosevka"));
    assert_eq!(elements(&rt).text_in("settings-mono-font", "value"), Some("Iosevka"));
    assert_eq!(family(&rt, "about-version").as_deref(), Some("Menlo"), "drawn in it, else in Menlo after it");
    pick(&backend, &mut rt, "settings-mono-font", "Menlo", |c| c.typography.mono_font = "menlo".into());
    assert!(!elements(&rt).has("mono-font-custom"), "a preset needs no family field");
}

#[test]
fn escape_in_the_binary_field_puts_it_back_and_keeps_the_dialog() {
    let (backend, mut rt) = opened(ROOMY);
    let saves_before = backend.sent().len();
    click(&mut rt, "agy-binary");
    type_text(&mut rt, "/tmp/agy");
    escape(&mut rt);
    assert!(rt.state.settings_open(), "the field took Escape");
    assert_eq!(rt.state.settings_drafts.edit(ccm_ui::state::TextSetting::AgyBinary).text, "", "back to what is stored");
    assert_ne!(focused(&rt).as_deref(), Some("agy-binary"), "and focus left it");
    assert_eq!(backend.sent().len(), saves_before, "nothing was saved, not even on the blur");
    escape(&mut rt);
    assert!(!rt.state.settings_open(), "the next Escape closes the dialog");
}

#[test]
fn a_press_that_blurs_a_typed_field_keeps_both_changes() {
    let (backend, mut rt) = opened(ROOMY);
    click(&mut rt, "agy-binary");
    type_text(&mut rt, "/opt/agy");
    click(&mut rt, "setting-agy-sandbox");
    let Some(last) = saved(&backend) else { panic!("nothing saved") };
    assert_eq!(
        (last.sessions.agy.binary_path.as_str(), last.sessions.agy.sandbox),
        ("/opt/agy", true),
        "the blur's save, then the press's"
    );
}

#[test]
fn the_font_size_stops_at_its_range() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_with(Arc::clone(&backend), ROOMY, true);
    cmd(&mut rt, ',');
    for _ in 0..8 {
        click(&mut rt, "font-size-up");
    }
    assert_eq!(rt.state.config().typography.font_size, 18);
    assert_eq!(elements(&rt).text_in("font-size", "value"), Some("18 pt"));
    let saves = sent(&backend, |c| matches!(c, Command::SaveSettings(_)).then_some(())).len();
    assert_eq!(saves, 4, "14 to 18, then nothing to save");
}

#[test]
fn the_dialog_fits_a_small_window_and_scrolls_to_about() {
    let (_, mut rt) = opened(NARROW);
    let [x, y, w, h] = rect(&rt, "settings");
    assert!(x >= 0.0 && y >= 0.0 && x + w <= NARROW.0 && y + h <= NARROW.1, "the dialog inside the window: {:?}", [x, y, w, h]);
    let body = rect(&rt, "settings-body");
    let about = |rt: &Runtime<State>| rect(rt, "about-version")[1];
    assert!(about(&rt) > body[1] + body[3], "About starts below the fold");
    for _ in 0..40 {
        rt.wheel(body[0] + body[2] / 2.0, body[1] + body[3] / 2.0, -200.0);
        rt.frame(1.0 / 60.0);
    }
    assert!(about(&rt) < body[1] + body[3], "the body scrolls to About");
}

/// The body's scroll bar shows at rest while it overflows and runs down the card's own right edge, in a gutter of its
/// own: no text or control reaches under it, at the top of the body or scrolled to its end, as `Settings.tsx`'s
/// `overflow-auto p-4` keeps its padding inside the scroll.
#[test]
fn the_scroll_bar_runs_down_the_cards_edge_clear_of_every_text_and_control() {
    let (_, mut rt) = opened(NARROW);
    bar_clear(&rt, "at the top");
    let body = rect(&rt, "settings-body");
    for _ in 0..40 {
        rt.wheel(body[0] + body[2] / 2.0, body[1] + body[3] / 2.0, -200.0);
        rt.frame(1.0 / 60.0);
    }
    bar_clear(&rt, "scrolled to the end");
}

fn bar_clear(rt: &Runtime<State>, when: &str) {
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
    let (_, rt) = opened(ROOMY);
    let tree = elements(&rt);
    assert_eq!(tree.text("about-name"), Some(ccm_ui::TITLE));
    assert_eq!(tree.text("about-version"), Some(env!("CARGO_PKG_VERSION")));
    assert_eq!(tree.text("about-rune"), Some(ccm_ui::RUNE_REV));
    assert_eq!(tree.text("about-config-dir"), Some("None: this backend keeps everything in memory"));
    assert!(tree.text("publish-status-hint").is_some_and(|t| t.contains("session-status.rune.json")));
    assert!(tree.text("skip-permissions-hint").is_some_and(|t| t.contains("dangerous")));
}

/// The family the element keyed `key` is drawn in, as the text stack resolved it.
fn family(rt: &Runtime<State>, key: &str) -> Option<String> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting)?.text_style?.family
}

#[test]
fn the_ui_and_mono_fonts_reach_what_the_window_draws() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_with(Arc::clone(&backend), ROOMY, true);
    click(&mut rt, &format!("session:{}", ccm_core::fake::SESSION_IDS[0]));
    let cwd = |rt: &mut Runtime<State>| {
        click(rt, "header-details");
        let family = family(rt, "details-cwd");
        escape(rt);
        family
    };
    let (ui, mono) = (family(&rt, "session-name"), cwd(&mut rt));
    assert_ne!(ui, mono, "the session's folder is code, drawn in the mono font: {ui:?} {mono:?}");
    cmd(&mut rt, ',');
    pick(&backend, &mut rt, "settings-ui-font", "Helvetica Neue", |c| c.typography.ui_font = "helvetica".into());
    pick(&backend, &mut rt, "settings-mono-font", "Menlo", |c| c.typography.mono_font = "menlo".into());
    escape(&mut rt);
    assert_eq!(family(&rt, "session-name").as_deref(), Some("Helvetica Neue"), "the session's name in the UI font");
    assert_eq!(cwd(&mut rt).as_deref(), Some("Menlo"), "its folder in the mono font");
}

#[test]
fn settings_close_a_menu_open_under_them() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_with(Arc::clone(&backend), ROOMY, true);
    click(&mut rt, "filter-time");
    assert!(elements(&rt).has("menu"));
    cmd(&mut rt, ',');
    assert!(rt.state.settings_open() && !elements(&rt).has("menu"), "⌘, from inside a menu leaves no menu under Settings");
    escape(&mut rt);
    assert!(!rt.state.settings_open() && !elements(&rt).has("menu"), "Escape leaves nothing behind");
}

#[test]
fn the_agy_binary_says_which_agy_it_runs_or_why_none() {
    let (_backend, mut rt) = opened(ROOMY);
    assert_eq!(elements(&rt).text("agy-resolved"), Some(format!("Runs {}", ccm_core::fake::FAKE_AGY).as_str()));
    click(&mut rt, "agy-binary");
    type_text(&mut rt, "/nope/agy");
    enter(&mut rt);
    rt.frame(0.0);
    let says = elements(&rt).text("agy-resolved").map(str::to_owned).unwrap_or_default();
    assert!(says.contains("/nope/agy is not an executable"), "{says}");
}
