//! The main pane's header bar on the surface, as the Tauri app's `TranscriptHeader` draws it: the provider's mark, the
//! project in the accent, the session's name and its latest prompt (when that says more) on one line, then the
//! appearance mode's menu and the Details button at the right. A right-click on it opens the session's actions; Details
//! opens a popover with the session's id (and its resume command to copy), folder, branch, context size and note. A new
//! session's bar names its folder.

use ccm_domain::appearance;
use ccm_domain::{Provider, SessionRow};
use rune::{Align, El, Side, Tx, col, row, text};

use super::parts::{button, giving_way, menu_surface, mono_provider, name_text, small_button};
use crate::list::paths::abbreviate;
use crate::state::{Menu, MenuAnchor, State, display_name, keys, resume_command, tokens_label};
use crate::tokens::{Theme, Tone, radii, size};

/// The Details button's key, which its popover anchors under.
const DETAILS: &str = "header-details";

pub(super) fn header(s: &State, r: &SessionRow, t: &Theme) -> El {
    let (name, prompt) = display_name(r, s.data().meta.sessions.get(r.id.as_str()));
    let id = r.id.clone();
    let mode = s.mode();
    let changed = mode.id != appearance::default_mode().id;
    let controls = row()
        .gap(t.space.sm)
        .center_y()
        .child(bordered(Menu::Mode.anchor(), "Appearance mode", mode.name, changed, t).on_press(|s: &mut State| s.open_menu(Menu::Mode)))
        .child(bordered(DETAILS, "Session details", "Details", s.details_open(), t).on_press(State::toggle_details));
    bar("session-header", t)
        .on_secondary_press(move |s: &mut State, at, _tx| s.open_row_menu(id.clone(), MenuAnchor::Point(at)))
        .child(heading(r.provider, &r.project, name, prompt, t))
        .child(controls)
}

/// A session just created: its folder's name, as nothing is written until its first prompt.
pub(super) fn fresh(provider: Provider, cwd: &str, t: &Theme) -> El {
    let project = cwd.trim_end_matches('/').rsplit('/').next().unwrap_or(cwd);
    bar("new-session-header", t).child(heading(provider, project, "New session".to_owned(), None, t))
}

fn bar(key: &str, t: &Theme) -> El {
    row().key(key).w_full().h(t.header_h).px(t.space.lg).gap(t.space.md).center_y().fill(t.p.surface)
}

/// The mark and project in the accent, the name in the text colour, then the dim `› prompt`, which takes only the room
/// left and gives way before the name.
fn heading(provider: Provider, project: &str, name: String, prompt: Option<String>, t: &Theme) -> El {
    let project = giving_way(text(project.to_owned()), project, t)
        .key("session-project")
        .max_w(size::HEADER_PROJECT_MAX_W)
        .font(t.font.name)
        .color(t.p.accent);
    let marked = row().gap(t.space.xs).center_y().child(mono_provider(provider, Tone::Accent, t)).child(project);
    let name = name_text(name, "session-name", t.font.name).min_w(t.min_text_w()).color(t.p.text);
    let line = row().grow(size::FILL).min_w(size::ZERO).gap(t.space.md).center_y().child(marked).child(name);
    match prompt {
        Some(prompt) => line.child(
            name_text(format!("› {prompt}"), "session-prompt", t.font.control).grow(size::FILL).min_w(t.min_text_w()).color(t.p.muted),
        ),
        None => line,
    }
}

/// A header button: bordered, its text dim, both in the accent while `on` (a mode other than Default, Details open).
fn bordered(key: &str, label: &str, says: &str, on: bool, t: &Theme) -> El {
    let (edge, ink) = if on { (t.p.accent, t.p.accent) } else { (t.p.border, t.p.muted) };
    button(row().key(key).label(label).px(t.space.sm).py(t.space.xs).center_y().radius(radii::CONTROL).border(size::BORDER, edge))
        .hover_border(t.p.accent)
        .child(text(says.to_owned()).key("value").font(t.font.control).color(ink))
}

/// The open session's details under the Details button; a press outside or Escape closes them.
pub(super) fn details(s: &State, t: &Theme) -> Option<El> {
    let r = s.active()?;
    let resume = resume_command(r.provider, &r.id);
    let copy = small_button("details-copy-resume", "copy resume", &format!("Copy: {resume}"), t)
        .on_press_tx(move |_s: &mut State, tx: &mut Tx| tx.copy(resume.clone()));
    let id =
        text(r.id.to_string()).key("details-session").shrink().truncate().min_w(t.min_text_w()).font(t.font.mono_control).color(t.p.text);
    let mut lines = vec![fact("session", row().gap(t.space.sm).center_y().child(id).child(copy), t)];
    if let Some(cwd) = &r.cwd {
        let says = text(abbreviate(cwd, s.shared().home())).key("details-cwd").wrap().w_full().font(t.font.mono_control).color(t.p.text);
        lines.push(fact("cwd", says, t));
    }
    if let Some(branch) = &r.git_branch {
        lines.push(fact(
            "branch",
            text(branch.clone()).key("details-branch").wrap().w_full().font(t.font.mono_control).color(t.p.accent),
            t,
        ));
    }
    let context = row()
        .gap(t.space.md)
        .center_y()
        .child(text(format!("{} tokens", tokens_label(r.total_tokens))).key("details-context").font(t.font.control).color(t.p.text))
        .child(text("current window size").font(t.font.control).color(t.p.muted));
    lines.push(fact("context", context, t));
    if let Some(note) = s.data().meta.sessions.get(r.id.as_str()).and_then(|m| m.note.as_deref()) {
        lines.push(fact("note", text(note.to_owned()).key("details-note").wrap().w_full().font(t.font.control).color(t.p.text), t));
    }
    let surface = col()
        .key("details")
        .role("dialog")
        .label("Session details")
        .anchored_fit(DETAILS, Side::Bottom, Align::End, size::MENU_GAP)
        .w(size::DETAILS_W)
        .gap(t.space.xs);
    Some(menu_surface(surface, t).px(t.space.lg).py(t.space.md).on_key_preview(keys::on_preview).children(lines))
}

/// One line of the popover: its dim label, right-aligned in a column, then its value.
fn fact(label: &str, value: El, t: &Theme) -> El {
    let label = row().w(size::DETAILS_LABEL_W).justify_end().child(text(label.to_owned()).font(t.font.control).color(t.p.muted));
    row().w_full().gap(t.space.md).child(label).child(col().grow(size::FILL).min_w(size::ZERO).child(value))
}
