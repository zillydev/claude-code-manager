//! Settings → Theme, Typography (font size, density, the UI and Mono fonts: a preset, or a custom family typed in) and
//! Behavior (the project and appearance mode new windows start with, the reading column, the collapsed sidebar).

use ccm_domain::appearance;
use rune::El;

use super::controls::{Options, checkbox, choice, field, hint, labelled, picker, stepper, tiles};
use super::titled;
use crate::list::ProjectPick;
use crate::list::projects::{choices, pick_label};
use crate::state::{FontKind, Menu, State};
use crate::tokens::typography::font_preset;
use crate::tokens::{Theme, Tone, ems};

const THEMES: &Options = &[("github-dark", "GitHub Dark"), ("light", "Light"), ("system", "System")];
const DENSITIES: &Options = &[("comfortable", "Comfortable"), ("compact", "Compact")];
const READING: &Options = &[("centred", "Centred"), ("wide", "Wide")];
const READING_HINT: &str = "Centred keeps a session's messages to one column of comfortable reading width; Wide uses the whole pane.";

pub(super) fn theme(s: &State, t: &Theme) -> El {
    let theme = tiles("theme", "Theme", THEMES, &s.config().theme, |c, v| v.clone_into(&mut c.theme), t);
    titled("settings-theme", "Theme", t).child(theme)
}

pub(super) fn typography(s: &State, t: &Theme) -> El {
    let c = s.config();
    let density = choice("density", "Density", DENSITIES, &c.typography.density, |c, v| v.clone_into(&mut c.typography.density), t);
    titled("settings-typography", "Typography", t)
        .child(labelled("Font size", stepper(c, t), t))
        .child(labelled("Density", density, t))
        .children(font(s, FontKind::Ui, "UI font", t))
        .children(font(s, FontKind::Mono, "Mono font", t))
}

pub(super) fn behavior(s: &State, t: &Theme) -> El {
    let c = s.config();
    let home = s.shared().home();
    let project = ProjectPick::parse(&c.ui.default_project, home);
    let shown = project.as_ref().map_or_else(|| "None".to_owned(), |p| pick_label(p, &choices(s.rows(), home), home));
    let label = "Default project on launch";
    let project = picker(label, shown, Menu::DefaultProject, project.is_some(), t);
    let mode = appearance::by_id(&c.appearance.default_mode);
    let label_mode = "Default mode for new windows";
    let mode = picker(label_mode, mode.name.to_owned(), Menu::DefaultMode, !std::ptr::eq(mode, appearance::default_mode()), t);
    let reading = choice("reading", "Reading column", READING, &c.ui.reading_column, |c, v| v.clone_into(&mut c.ui.reading_column), t);
    let collapsed = checkbox(
        "setting-sidebar-collapsed",
        "Start with sidebar collapsed",
        c.ui.sidebar_collapsed,
        |c| c.ui.sidebar_collapsed ^= true,
        t,
    );
    titled("settings-behavior", "Behavior", t)
        .child(labelled(label, project, t))
        .child(labelled(label_mode, mode, t))
        .child(labelled("Reading column", reading, t))
        .child(hint("reading-hint", READING_HINT, Tone::Muted, t))
        .child(collapsed)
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
