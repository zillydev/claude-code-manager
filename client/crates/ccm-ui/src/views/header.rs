//! The main pane's header bar on the surface: the provider's mark, the
//! project in the accent, the session's name and its latest prompt (when that says more) on one line, then at the right
//! the workers' count (when it, or what it works for, spawned any), `⑂ Tree` (when it has a fork or copy family), Open in Zed, the appearance mode's menu (⇧⌘D steps through the modes) and
//! the Details button, whose popover is `details`. A right-click on it opens the session's actions. While a regenerated
//! title is out the name is muted and its state stands in the prompt's place, as on the row. A new session's bar names
//! its folder and opens it in Zed.

use crate::WindowShell;
use ccm_domain::appearance;
use ccm_domain::{Provider, SessionRow};
use rune::text::measure;
use rune::{El, Icon, row, text};

use super::details::{DETAILS, HEADER};
use super::parts::{button, glyph, mono_provider, name_text, project_label, short};
use super::{workers, zed};
use crate::list::registry::Label;
use crate::state::{Menu, MenuAnchor, State, TitleStatus, display_name, title_status};
use crate::tokens::glyphs::FORK_THIN;
use crate::tokens::{Theme, Tone, radii, size};

pub(super) fn header(s: &State, r: &SessionRow, t: &Theme) -> El {
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    let id = r.id.clone();
    let mode = s.mode();
    let changed = mode.id != appearance::default_mode().id;
    let mut controls = row().gap(t.space.sm).center_y();
    controls = controls.children(workers::header_button(s, t));
    if s.has_lineage() {
        let focus = id.clone();
        let tree = bordered("header-tree", "View this session's fork/copy lineage", Some(&FORK_THIN), "Tree", false, t);
        controls = controls.child(tree.on_press(move |s: &mut WindowShell| s.session_mut().open_lineage(focus.clone())));
    }
    let controls = controls
        .children(zed::control(s, t))
        .children(super::board::header_button(s, t))
        .child(
            bordered(Menu::Mode.anchor(), "Appearance mode (⌘⇧D)", None, mode.name, changed, t)
                .on_press(|s: &mut WindowShell| s.session_mut().open_menu(Menu::Mode)),
        )
        .child(
            bordered(DETAILS, "This session's id, folder, models, context and note", None, "Details", s.details_open(), t)
                .on_press(|w: &mut WindowShell| w.session_mut().toggle_details()),
        );
    let aside = match (title_status(s.data(), &r.id), prompt) {
        (Some(retitle), _) => Some(Aside::Title(retitle)),
        (None, prompt) => prompt.map(Aside::Prompt),
    };
    bar(HEADER, t)
        .on_secondary_press(move |s: &mut WindowShell, at, _tx| s.session_mut().open_row_menu(id.clone(), MenuAnchor::Point(at)))
        .child(heading(r.provider, &s.project_label(r), name, aside, t))
        .child(controls)
}

/// What follows the name: the latest prompt, or a regenerated title's state in its place.
enum Aside {
    Prompt(String),
    Title(TitleStatus),
}

/// A session with no file yet, or whose workspace its first send makes: its project, and Open in Zed once it has a folder.
pub(super) fn fresh(s: &State, provider: Provider, project: &Label, t: &Theme) -> El {
    let heading = heading(provider, project, "New session".to_owned(), None, t);
    bar("new-session-header", t).child(heading).children(zed::control(s, t))
}

/// The bar at its height, or taller when the controls wrap under a heading that would go narrower than its least.
pub(super) fn bar(key: &str, t: &Theme) -> El {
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
/// left and gives way before the name, or a title's state, which the name gives way to.
fn heading(provider: Provider, label: &Label, name: String, aside: Option<Aside>, t: &Theme) -> El {
    let project = project_label(label, "session-project", t.font.name, Tone::Accent, t).shrink().max_w(size::HEADER_PROJECT_MAX_W);
    let marked = row().gap(t.space.xs).center_y().child(mono_provider(provider, Tone::Accent, t)).child(project);
    // Only a project that gives way lets the pair shrink, and never past its few letters, so the name never covers it.
    let before = label.prefix.as_ref().map_or(size::ZERO, |prefix| {
        let least = if short(prefix) { measure(&format!("{prefix} ·"), &[], t.font.name, None).0 } else { t.min_text_w() };
        least + t.space.xs
    });
    let least = size::PROVIDER_SMALL + t.space.xs + before + t.min_text_w();
    let marked = if short(&label.text()) { marked } else { marked.shrink_by(BEFORE_STATUS).min_w(least) };
    let asking = matches!(&aside, Some(Aside::Title(retitle)) if !retitle.failed);
    let name = name_text(name, "session-name", t.font.name).shrink_by(BEFORE_STATUS).min_w(t.min_text_w()).color(if asking {
        t.p.muted
    } else {
        t.p.text
    });
    let line = row().grow(size::FILL).min_w(size::HEADING_MIN_W).gap(t.space.md).center_y().child(marked).child(name);
    match aside {
        Some(Aside::Prompt(prompt)) => line.child(
            name_text(format!("› {prompt}"), "session-prompt", t.font.control).grow(size::FILL).min_w(t.min_text_w()).color(t.p.muted),
        ),
        // A title's state gives way only once the name has: it says what is happening now.
        Some(Aside::Title(TitleStatus { says, failed })) => {
            line.child(name_text(says, "session-title-status", t.font.control).shrink().min_w(t.min_text_w()).color(if failed {
                t.p.danger
            } else {
                t.p.muted
            }))
        }
        None => line,
    }
}

/// How many times faster than a title's state the project and name beside it shrink. The state's own weight stays 1: flex
/// hands out only a weight's fraction of the shortfall when those still shrinking sum to less.
const BEFORE_STATUS: f32 = 1000.0;

/// A header button: bordered, its glyph and text dim, all in the accent while `on` (a mode other than Default, Details
/// open).
pub(super) fn bordered(key: &str, label: &str, icon: Option<&'static Icon>, says: &str, on: bool, t: &Theme) -> El {
    let ink = if on { t.p.accent } else { t.p.muted };
    let b = button(row().key(key).label(label).help(label).px(t.space.sm).py(t.space.xs).gap(t.space.xs).center_y());
    let b = edged(b, on, t).children(icon.map(|i| glyph(i, size::META_ICON).color(ink)));
    b.child(text(says.to_owned()).key("value").font(t.font.control).color(ink))
}

/// A header control's rounded edge, in the accent while `on` or hovered.
pub(super) fn edged(el: El, on: bool, t: &Theme) -> El {
    el.radius(radii::CONTROL).border(size::BORDER, if on { t.p.accent } else { t.p.border }).hover_border(t.p.accent)
}
