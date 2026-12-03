//! The theme and typography come from the Config: GitHub Dark by default, GitHub Light or the window's appearance
//! when Settings says so, switched live from the Settings dialog; the font size scales the text.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_ui::State;
use ccm_ui::tokens::palette;
use rune::{ColorScheme, Runtime};

use crate::support::{click, cmd, data, elements, escape, paints_in, runtime, runtime_with, settle};

fn themed(theme: &str, system_dark: bool) -> Runtime<State> {
    let mut d = data("idle");
    d.settings.theme = theme.to_owned();
    runtime_with(Arc::new(FakeBackend::from_data(d)), ccm_ui::tokens::WINDOW, system_dark)
}

/// Whether the window draws `dark`'s palette: its canvas under the main pane and its surface under the sidebar, and
/// neither of the other's (white text on an accent fill reads as GitHub Light's canvas, so only the panes are read).
fn draws(rt: &Runtime<State>, dark: bool) -> bool {
    let (own, other) = (palette(dark), palette(!dark));
    paints_in(rt, "main", own.bg)
        && paints_in(rt, "sidebar", own.surface)
        && !paints_in(rt, "main", other.bg)
        && !paints_in(rt, "sidebar", other.surface)
}

#[test]
fn the_native_chrome_follows_the_theme_pref_not_the_system() {
    for (theme, system_dark, scheme) in
        [("light", true, ColorScheme::Light), ("github-dark", false, ColorScheme::Dark), ("system", true, ColorScheme::System)]
    {
        let rt = themed(theme, system_dark);
        assert_eq!(rt.state.color_scheme(), Some(scheme), "{theme} on a {} Mac", if system_dark { "dark" } else { "light" });
    }
    let mut rt = themed("github-dark", true);
    cmd(&mut rt, ',');
    click(&mut rt, "theme-light");
    assert_eq!(rt.state.color_scheme(), Some(ColorScheme::Light), "a change in Settings reaches the chrome at once");
}

#[test]
fn github_dark_is_the_default() {
    assert!(draws(&runtime("idle"), true));
}

#[test]
fn the_config_picks_light_or_the_system_appearance() {
    assert!(draws(&themed("light", true), false));
    assert!(draws(&themed("system", false), false));
    assert!(draws(&themed("system", true), true));
    assert!(draws(&themed("github-dark", false), true));
}

#[test]
fn a_theme_picked_in_settings_saves_and_restyles_the_window() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_with(Arc::clone(&backend), ccm_ui::tokens::WINDOW, true);
    cmd(&mut rt, ',');
    click(&mut rt, "theme-light");
    assert!(backend.sent().iter().any(|c| matches!(c, Command::SaveSettings(c) if c.theme == "light")));
    assert_eq!(rt.state.config().theme, "light");
    // The picked option's text is white in either theme, so the window is read with the dialog closed.
    escape(&mut rt);
    settle(&mut rt);
    assert!(draws(&rt, false));
    cmd(&mut rt, ',');
    click(&mut rt, "theme-github-dark");
    escape(&mut rt);
    settle(&mut rt);
    assert!(draws(&rt, true));
}

#[test]
fn the_font_size_scales_the_rows() {
    let height = |size: u32| {
        let mut d = data("idle");
        d.settings.typography.font_size = size;
        let rt = runtime_with(Arc::new(FakeBackend::from_data(d)), ccm_ui::tokens::WINDOW, true);
        let tree = elements(&rt);
        assert!(tree.has("session-list"));
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some("title")).map(|e| e.rect[3]).unwrap_or_else(|| panic!("no title"))
    };
    assert!(height(18) > height(12));
}
