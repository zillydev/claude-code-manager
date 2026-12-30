//! Automations: the tab that lists them (⌘5) and what the main pane shows of one, its overview or one of its runs, with
//! the popover of its setup.

mod details;
mod overview;
mod run;
mod sessions;
mod tab;

use crate::WindowShell;
use ccm_domain::backend::automations::RunStatus;
use rune::{El, Icon, TextStyle, col, el, row, text};

use super::header;
use super::parts::{PREFIX_GIVES_WAY, button, giving_way, glyph, hairline, name_text, short};
use crate::state::automations::{AutomationName, Page};
use crate::state::{Menu, State};
use crate::tokens::glyphs::chat::CHEVRON_DOWN;
use crate::tokens::glyphs::{ARROW_LEFT, CHEVRON_RIGHT, MORE};
use crate::tokens::{Theme, Tone, opacity, radii, runs, size};

pub(super) use details::details;
pub(super) use tab::pane;

/// The page's header, which its popovers hang under.
const HEADER: &str = "automation-header";
/// What parts two facts on one line.
const BETWEEN: &str = "·";

pub(super) fn page(s: &State, page: &Page, t: &Theme) -> El {
    let body = match page {
        Page::Overview { automation } => overview::overview(s, automation, t),
        Page::Run { automation, .. } => run::run(s, automation, page, t),
    };
    body.key("automation-page").w_full().grow(size::FILL).min_h(size::ZERO)
}

/// Above the header of a session an automation owns: the way back to its run or its overview.
pub(super) fn crumb(s: &State, t: &Theme) -> Option<El> {
    let page = s.automation_crumb()?;
    let to = page.clone();
    let back = back(t).on_press(move |s: &mut WindowShell| s.session_mut().show_page(to.clone()));
    let name = s.automation_name(page.automation());
    let says = if matches!(page, Page::Run { .. }) { run_name(s.run_number(&page)) } else { "Session".to_owned() };
    let line = path(back, &name, t.font.control, t).child(text(says).key("crumb-run").font(t.font.control).color(t.p.text));
    let line = line.key("automation-crumb").px(t.space.lg).py(t.space.xs + t.space.xxs).fill(t.p.surface);
    Some(line)
}

fn run_name(number: Option<u64>) -> String {
    number.filter(|n| *n > 0).map_or_else(|| "Run".to_owned(), |n| format!("Run #{n}"))
}

fn back(t: &Theme) -> El {
    let shape = row().key("automation-back").label("Back").help("Back").size(size::TOOL, size::TOOL).center().radius(radii::CONTROL);
    button(shape.hover_fill(t.p.hover)).child(glyph(&ARROW_LEFT, size::TOOL_ICON).color(t.p.muted))
}

/// `←` and what the page or session is under, in `font`.
fn path(back: El, name: &AutomationName, font: TextStyle, t: &Theme) -> El {
    row().w_full().gap(t.space.sm).center_y().child(back).child(title(name, font, false, t)).child(text("/").font(font).color(t.p.dim))
}

/// `yabai · Upstream sync`, the place in the accent and giving way before the name, which is muted once something of its
/// own follows it.
fn title(name: &AutomationName, font: TextStyle, leads: bool, t: &Theme) -> El {
    let place = giving_way(text(name.place.clone()).font(font), &name.place, t).key("automation-place").color(t.p.accent);
    let place = if short(&name.place) { place } else { place.shrink_by(PREFIX_GIVES_WAY) };
    let own = if name.untitled { font.italic() } else { font };
    let says = giving_way(text(name.name.clone()).font(own), &name.name, t).key("automation-name");
    row()
        .key("automation-title")
        .shrink()
        .min_w(size::ZERO)
        .gap(t.space.sm)
        .center_y()
        .child(place)
        .child(text(BETWEEN).font(font).color(t.p.dim))
        .child(says.color(if leads { t.p.text } else { t.p.muted }))
}

/// The page's bar: what it is of at the left, its actions at the right.
fn bar(left: El, actions: Vec<El>, t: &Theme) -> El {
    let left = left.grow(size::FILL).min_w(size::HEADING_MIN_W);
    header::bar(HEADER, t).child(left).child(row().gap(t.space.sm).center_y().children(actions))
}

/// A header button; one that cannot act now is dimmed and takes no press.
fn action(key: &str, label: &str, icon: Option<&'static Icon>, says: &str, enabled: bool, t: &Theme) -> El {
    if enabled {
        return header::bordered(key, label, icon, says, false, t);
    }
    let ink = t.p.muted;
    let shape = row().key(key).label(label).help(label).role("button").px(t.space.sm).py(t.space.xs).gap(t.space.xs).center_y();
    shape
        .radius(radii::CONTROL)
        .border(size::BORDER, t.p.border)
        .disabled(true)
        .opacity(opacity::DISABLED)
        .children(icon.map(|i| glyph(i, size::META_ICON).color(ink)))
        .child(text(says.to_owned()).key("value").font(t.font.control).color(ink))
}

fn more(s: &State, t: &Theme) -> El {
    let open = matches!(s.open_menu_kind(), Some(Menu::AutomationMore | Menu::AutomationRepo));
    let shape = row().key(Menu::AutomationMore.anchor()).label("Automation actions").px(t.space.sm).py(t.space.xs).center();
    button(shape.radius(radii::CONTROL).border(size::BORDER, if open { t.p.accent } else { t.p.border }))
        .hover_border(t.p.accent)
        .on_press(|s: &mut WindowShell| s.session_mut().open_menu(Menu::AutomationMore))
        .child(glyph(&MORE, size::TOOL_ICON).color(if open { t.p.accent } else { t.p.muted }))
}

/// A section's caption: `RUNS`, `SPAWNED SESSIONS (1)`.
fn caption(says: String, key: &str, t: &Theme) -> El {
    text(says).key(key).font(t.font.t.caption_caps).color(t.p.muted)
}

/// An overview's list, keyed `key`, under its caption and the control at the right of it.
fn section(key: &str, caption: El, control: El, t: &Theme) -> El {
    let head = row().w_full().pb(t.space.sm).center_y().child(caption).child(el().grow(size::FILL)).child(control);
    col().key(key).w_full().child(head).child(hairline(t))
}

/// The bordered control beside a section's caption, its edge in the accent while `set`.
fn section_control(key: &str, label: String, set: bool, t: &Theme) -> El {
    let shape = row().key(key).label(label).px(t.space.sm).py(t.space.xs).gap(t.space.xs).center_y().radius(radii::CONTROL);
    button(shape).border(size::BORDER, if set { t.p.accent } else { t.p.border }).hover_fill(t.p.hover)
}

/// A line of a section's list: what `mark` says in its slot, before the rest.
fn line(key: String, label: String, mark: El, t: &Theme) -> El {
    let shape = row().key(key).label(label).w_full().py(t.space.sm + t.space.xxs).gap(t.space.sm).center_y();
    button(shape).hover_fill(t.p.surface).child(row().w(runs::MARK_W).center().child(mark))
}

/// The line that stands for those a list folds, which it shows under it while `open`.
fn fold_line(key: String, says: String, open: bool, t: &Theme) -> El {
    let chevron = glyph(if open { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(t.p.muted);
    let label = says.clone();
    let says = name_text(says, "fold-says", t.font.item).grow(size::FILL).min_w(size::ZERO).color(t.p.muted);
    line(key, label, chevron, t).child(says)
}

/// What stands in a list with nothing to show.
fn note(key: &str, says: String, tone: Tone, t: &Theme) -> El {
    col().w_full().py(t.space.md).child(text(says).key(key).wrap().w_full().font(t.font.control).color(t.p.tone(tone)))
}

/// A run's status in words: in a capsule of its colour while it says something, else plain in the same place.
fn status_pill(status: RunStatus, t: &Theme) -> El {
    let p = t.p;
    let tint = match status {
        RunStatus::Waiting | RunStatus::Retrying => Some(p.warning),
        RunStatus::Attention => Some(p.accent),
        RunStatus::Failed => Some(p.danger),
        RunStatus::Running | RunStatus::Settling | RunStatus::Canceling | RunStatus::Pending => Some(p.working),
        RunStatus::Quiet | RunStatus::Canceled | RunStatus::Missed | RunStatus::Skipped => None,
    };
    let shape = row().key("run-status").px(t.space.sm).py(t.space.xxs).center_y().radius(radii::PILL);
    let ink = tint.map_or(p.muted, |tint| p.tag_ink(tint));
    let shape = match tint {
        Some(tint) => shape.fill(p.tag_fill(tint)).border(size::BORDER, p.tag_border(tint)),
        None => shape.border(size::BORDER, p.clear),
    };
    shape.child(text(status.label()).font(t.font.control).color(ink))
}

/// `says` with a dim dot before each but the first.
fn facts(says: Vec<El>, gap: f32, t: &Theme) -> El {
    let mut line = row().shrink().min_w(size::ZERO).gap(gap).center_y();
    for (at, fact) in says.into_iter().enumerate() {
        if at > 0 {
            line = line.child(text(BETWEEN).font(t.font.control).color(t.p.dim));
        }
        line = line.child(fact);
    }
    line
}

/// The scrolling body of a page, its blocks one under another at the page's inset.
fn blocks(children: Vec<El>, t: &Theme) -> El {
    col().w_full().px(t.space.lg).pt(t.space.lg + t.space.xs).pb(t.space.lg).gap(runs::BLOCK_GAP).children(children)
}

/// Room between two blocks beyond their gap, before a section's caption.
fn section_gap() -> El {
    el().h(runs::SECTION_GAP - runs::BLOCK_GAP)
}
