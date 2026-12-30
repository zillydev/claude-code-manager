//! The theme and typography come from the Config: GitHub Dark by default, GitHub Light or the window's appearance
//! when Settings says so, switched live from the Settings dialog; the font size scales the text.

use ccm_ui::WindowShell;
use ccm_ui::tokens::palette;
use rune::{ColorScheme, Runtime};

use crate::support::{Seed, TestApp, click, cmd, elements, escape, paints_in, settle, stored_settings};

/// The app with Settings' theme `theme` on a Mac whose appearance is dark or light.
fn themed(theme: &str, system_dark: bool) -> TestApp {
    let theme = theme.to_owned();
    let seed = if system_dark { Seed::new() } else { Seed::new().light() };
    seed.settings(move |c| c.theme = theme).start()
}

/// Whether the window draws `dark`'s palette: its canvas under the main pane and its surface under the sidebar, and
/// neither of the other's (white text on an accent fill reads as GitHub Light's canvas, so only the panes are read).
fn draws(rt: &Runtime<WindowShell>, dark: bool) -> bool {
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
        let app = themed(theme, system_dark);
        assert_eq!(app.rt.state.color_scheme(), Some(scheme), "{theme} on a {} Mac", if system_dark { "dark" } else { "light" });
    }
    let mut app = themed("github-dark", true);
    cmd(&mut app.rt, ',');
    click(&mut app.rt, "theme-light");
    assert_eq!(app.rt.state.color_scheme(), Some(ColorScheme::Light), "a change in Settings reaches the chrome at once");
}

#[test]
fn github_dark_is_the_default() {
    assert!(draws(&TestApp::read_only().rt, true));
}

#[test]
fn the_config_picks_light_or_the_system_appearance() {
    assert!(draws(&themed("light", true).rt, false));
    assert!(draws(&themed("system", false).rt, false));
    assert!(draws(&themed("system", true).rt, true));
    assert!(draws(&themed("github-dark", false).rt, true));
}

#[test]
fn a_theme_picked_in_settings_saves_and_restyles_the_window() {
    let mut app = Seed::new().start();
    cmd(&mut app.rt, ',');
    click(&mut app.rt, "theme-light");
    assert_eq!(app.rt.state.session().config().theme, "light");
    let config = app.config.clone();
    app.pump_until("the saved theme", move |_| ccm_core::persist::ConfigStore::new(config.config_json()).load().theme == "light");
    assert_eq!(stored_settings(&app).theme, "light");
    let rt = &mut app.rt;
    // The picked option's text is white in either theme, so the window is read with the dialog closed.
    escape(rt);
    settle(rt);
    assert!(draws(rt, false));
    cmd(rt, ',');
    click(rt, "theme-github-dark");
    escape(rt);
    settle(rt);
    assert!(draws(rt, true));
}

#[test]
fn the_font_size_scales_the_rows() {
    let height = |size: u32| {
        let app = Seed::new().settings(move |c| c.typography.font_size = size).start();
        let rt = &app.rt;
        let tree = elements(rt);
        assert!(tree.has("session-list"));
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some("title")).map(|e| e.rect[3]).unwrap_or_else(|| panic!("no title"))
    };
    assert!(height(18) > height(12));
}
