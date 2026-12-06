//! The main pane's header bar on the surface, as the Tauri app's `TranscriptHeader` draws it: the provider's mark, the
//! project in the accent, the session's name and its latest prompt (when that says more) on one line, then at the right
//! `⑂ Tree` (when the session has a fork or copy family), the appearance mode's menu (⇧⌘D steps through the modes) and
//! the Details button, whose popover is `details`. A right-click on it opens the session's actions. A new session's bar
//! names its folder.

use ccm_domain::appearance;
use ccm_domain::{Provider, SessionRow};
use rune::{El, Icon, row, text};

use super::details::{DETAILS, HEADER};
use super::parts::{button, giving_way, glyph, mono_provider, name_text, short};
use crate::state::{Menu, MenuAnchor, State, display_name};
use crate::tokens::glyphs::FORK_THIN;
use crate::tokens::{Theme, Tone, radii, size};

pub(super) fn header(s: &State, r: &SessionRow, t: &Theme) -> El {
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    let id = r.id.clone();
    let mode = s.mode();
    let changed = mode.id != appearance::default_mode().id;
    let mut controls = row().gap(t.space.sm).center_y();
    if s.has_lineage() {
        let focus = id.clone();
        let tree = bordered("header-tree", "View this session's fork/copy lineage", Some(&FORK_THIN), "Tree", false, t);
        controls = controls.child(tree.on_press(move |s: &mut State| s.open_lineage(focus.clone())));
    }
    let controls = controls
        .child(
            bordered(Menu::Mode.anchor(), "Appearance mode (⌘⇧D)", None, mode.name, changed, t)
                .on_press(|s: &mut State| s.open_menu(Menu::Mode)),
        )
        .child(
            bordered(DETAILS, "This session's id, folder, models, context and note", None, "Details", s.details_open(), t)
                .on_press(State::toggle_details),
        );
    bar(HEADER, t)
        .on_secondary_press(move |s: &mut State, at, _tx| s.open_row_menu(id.clone(), MenuAnchor::Point(at)))
        .child(heading(r.provider, &r.project, name, prompt, t))
        .child(controls)
}

/// A session just created: its folder's name, as nothing is written until its first prompt.
pub(super) fn fresh(provider: Provider, cwd: &str, t: &Theme) -> El {
    let project = cwd.trim_end_matches('/').rsplit('/').next().unwrap_or(cwd);
    bar("new-session-header", t).child(heading(provider, project, "New session".to_owned(), None, t))
}

/// The bar at its height, or taller when the controls wrap under a heading that would go narrower than its least.
fn bar(key: &str, t: &Theme) -> El {
    row()
        .key(key)
        .w_full()
        .min_h(t.header_h)
        .px(t.space.lg)
        .py(t.space.sm)
        .gap(t.space.md)
        .flex_wrap()
        .justify_end()
        .center_y()
        .fill(t.p.surface)
}

/// The mark and project in the accent, the name in the text colour, then the dim `› prompt`, which takes only the room
/// left and gives way before the name.
fn heading(provider: Provider, project_name: &str, name: String, prompt: Option<String>, t: &Theme) -> El {
    let project = giving_way(text(project_name.to_owned()), project_name, t)
        .key("session-project")
        .shrink()
        .max_w(size::HEADER_PROJECT_MAX_W)
        .font(t.font.name)
        .color(t.p.accent);
    let marked = row().gap(t.space.xs).center_y().child(mono_provider(provider, Tone::Accent, t)).child(project);
    // Only a project that gives way lets the pair shrink, and never past its few letters, so the name never covers it.
    let marked = if short(project_name) { marked } else { marked.shrink().min_w(size::PROVIDER_SMALL + t.space.xs + t.min_text_w()) };
    let name = name_text(name, "session-name", t.font.name).min_w(t.min_text_w()).color(t.p.text);
    let line = row().grow(size::FILL).min_w(size::HEADING_MIN_W).gap(t.space.md).center_y().child(marked).child(name);
    match prompt {
        Some(prompt) => line.child(
            name_text(format!("› {prompt}"), "session-prompt", t.font.control).grow(size::FILL).min_w(t.min_text_w()).color(t.p.muted),
        ),
        None => line,
    }
}

/// A header button: bordered, its glyph and text dim, all in the accent while `on` (a mode other than Default, Details
/// open).
fn bordered(key: &str, label: &str, icon: Option<&'static Icon>, says: &str, on: bool, t: &Theme) -> El {
    let (edge, ink) = if on { (t.p.accent, t.p.accent) } else { (t.p.border, t.p.muted) };
    let b = button(row().key(key).label(label).help(label).px(t.space.sm).py(t.space.xs).gap(t.space.xs).center_y().radius(radii::CONTROL))
        .border(size::BORDER, edge)
        .hover_border(t.p.accent)
        .children(icon.map(|i| glyph(i, size::META_ICON).color(ink)));
    b.child(text(says.to_owned()).key("value").font(t.font.control).color(ink))
}
