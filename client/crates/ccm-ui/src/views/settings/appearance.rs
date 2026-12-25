//! Settings → Theme, Typography (font size, density, the UI and Mono fonts: a preset, or a custom family typed in) and
//! Behavior (the project, provider and sidebar new windows start with, the default appearance mode, and the reading column).

use ccm_domain::appearance;
use ccm_domain::backend::settings::Config;
use rune::El;

use super::controls::{Options, Stepper, checkbox, choice, field, hint, labelled, picker, stepper, tiles};
use super::titled;
use crate::list::ProjectPick;
use crate::list::projects::{groups, pick_label};
use crate::state::menus::provider_filter_label;
use crate::state::{FontKind, Menu, State};
use crate::tokens::typography::{base_size, font_preset};
use crate::tokens::{Theme, Tone, ems};

const THEMES: &Options = &[("github-dark", "GitHub Dark"), ("light", "Light"), ("system", "System")];
const DENSITIES: &Options = &[("comfortable", "Comfortable"), ("compact", "Compact")];
const READING: &Options = &[("centred", "Centred"), ("wide", "Wide")];
const READING_HINT: &str = "Centred keeps a session's messages to one column of comfortable reading width; Wide uses the whole pane.";
const SIDEBAR_HINT: &str = "⌘B and dragging the sidebar's edge change only the window they are in.";
/// How far one press of the sidebar width's stepper moves it.
const SIDEBAR_STEP: i32 = 20;

pub(super) fn theme(s: &State, t: &Theme) -> El {
    let theme = tiles("theme", "Theme", THEMES, &s.config().theme, |c, v| v.clone_into(&mut c.theme), t);
    titled("settings-theme", "Theme", t).child(theme)
}

pub(super) fn typography(s: &State, t: &Theme) -> El {
    let c = s.config();
    let density = choice("density", "Density", DENSITIES, &c.typography.density, |c, v| v.clone_into(&mut c.typography.density), t);
    titled("settings-typography", "Typography", t)
        .child(labelled("Font size", font_size(c, t), t))
        .child(labelled("Density", density, t))
        .children(font(s, FontKind::Ui, "UI font", t))
        .children(font(s, FontKind::Mono, "Mono font", t))
}

pub(super) fn behavior(s: &State, t: &Theme) -> El {
    let c = s.config();
    let places = s.data().places();
    let project = ProjectPick::parse(&c.ui.default_project, &places);
    let shown = project.as_ref().map_or_else(|| "None".to_owned(), |p| pick_label(p, &groups(s.rows()), &places, &s.data().projects));
    let label = "Default work on launch";
    let project = picker(label, shown, Menu::DefaultProject, project.is_some(), t);
    let label_provider = "Default provider on launch";
    let provider = picker(
        label_provider,
        provider_filter_label(c.ui.default_provider).to_owned(),
        Menu::DefaultProvider,
        c.ui.default_provider.is_some(),
        t,
    );
    let mode = appearance::by_id(&c.appearance.default_mode);
    let label_mode = "Default appearance mode";
    let mode = picker(label_mode, mode.name.to_owned(), Menu::DefaultMode, !std::ptr::eq(mode, appearance::default_mode()), t);
    let reading = choice("reading", "Reading column", READING, &c.ui.reading_column, |c, v| v.clone_into(&mut c.ui.reading_column), t);
    let collapsed = checkbox(
        "setting-sidebar-collapsed",
        "New windows start with the sidebar collapsed",
        c.ui.sidebar_collapsed,
        |c| c.ui.sidebar_collapsed ^= true,
        t,
    );
    let label_width = "Sidebar width for new windows";
    let width = stepper(
        Stepper {
            key: "sidebar-width",
            label: label_width,
            less: "Narrower sidebar",
            more: "Wider sidebar",
            shown: format!("{} pt", c.ui.sidebar_width),
            value_w: t.em(ems::STEP_VALUE_WIDE),
            step: |c, by| c.ui.sidebar_width = c.ui.sidebar_width.saturating_add_signed(by * SIDEBAR_STEP),
        },
        t,
    );
    titled("settings-behavior", "Behavior", t)
        .child(labelled(label, project, t))
        .child(labelled(label_provider, provider, t))
        .child(labelled(label_mode, mode, t))
        .child(labelled("Reading column", reading, t))
        .child(hint("reading-hint", READING_HINT, Tone::Muted, t))
        .child(collapsed)
        .child(labelled(label_width, width, t))
        .child(hint("sidebar-hint", SIDEBAR_HINT, Tone::Muted, t))
}

/// Font size, in points, within the range Settings stores.
fn font_size(c: &Config, t: &Theme) -> El {
    let stepper_ = Stepper {
        key: "font-size",
        label: "Font size",
        less: "Smaller text",
        more: "Larger text",
        shown: format!("{} pt", base_size(&c.typography)),
        value_w: t.em(ems::STEP_VALUE),
        step: |c, by| c.typography.font_size = c.typography.font_size.saturating_add_signed(by),
    };
    stepper(stepper_, t)
}

/// A font's picker, and its family field while the stored value is no preset.
fn font(s: &State, kind: FontKind, label: &str, t: &Theme) -> Vec<El> {
    let stored = kind.field().stored(s.config());
    let preset = font_preset(kind.presets(), stored);
    let shown = preset.map_or_else(|| if stored.is_empty() { "Custom…".to_owned() } else { stored.to_owned() }, |p| p.label.to_owned());
    let mut rows = vec![labelled(label, picker(label, shown, Menu::Font(kind), false, t), t)];
    if preset.is_none() {
        let family = field(s, kind.field(), &format!("{label} family"), "Font family name", t.em(ems::FONT_FIELD), t);
        rows.push(labelled("", family, t));
    }
    rows
}
