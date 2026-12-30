//! The background tasks' chip at the activity row's right end (its kind or a dot, its label, a chevron) and the panel
//! it opens upward, right edges lined up: a title, a row per task newest first (its kind, title and badge, its command
//! in mono or its progress, its clock and, where the CLI can, Stop), and the keys in its foot. Like the model panel it
//! never takes focus: the box keeps the caret and routes ↑/↓ and ⌘⌫ (`State::tasks_press`).

use crate::WindowShell;
use ccm_domain::backend::chat::BackgroundTaskKind;
use rune::{Align, Cx, El, Icon, col, el, row, text};

use super::model::close_outside;
use super::slash::{foot, room, surface_at};
use crate::chat::tasks::{Badge, Chip, ChipMark, Row, Stop, title};
use crate::state::State;
use crate::state::chat::reveal::{self, TASKS_PANEL};
use crate::tokens::chat::{TASK_CHIP_H, TASK_ENDED_OPACITY, TASK_ICON, TASK_STOP, TASK_STOP_ICON};
use crate::tokens::glyphs::CLOCK;
use crate::tokens::glyphs::chat::{CHEVRON_DOWN, SQUARE_FILLED, SQUARE_TERMINAL, USER, WORKFLOW};
use crate::tokens::transcript::{BOTTOM_RULE, TOP_RULE};
use crate::tokens::{Theme, radii, size};
use crate::views::parts::{button, glyph, padded_scrolling};

/// The chip, and the slot around it the panel hangs over: it stays while the panel is open, so the panel keeps its
/// place once every task ended.
pub const TASKS_CHIP: &str = "tasks-chip";
pub const TASKS_SLOT: &str = "tasks-slot";

fn kind_icon(kind: BackgroundTaskKind) -> &'static Icon {
    match kind {
        BackgroundTaskKind::Shell | BackgroundTaskKind::Other => &SQUARE_TERMINAL,
        BackgroundTaskKind::Subagent => &USER,
        BackgroundTaskKind::Timer => &CLOCK,
        BackgroundTaskKind::Workflow => &WORKFLOW,
    }
}

/// A kind's glyph in its tone: a subagent in the accent, a timer amber, a command in the tool colour.
fn kind_glyph(kind: BackgroundTaskKind, t: &Theme) -> El {
    let tone = match kind {
        BackgroundTaskKind::Subagent | BackgroundTaskKind::Workflow => t.p.accent,
        BackgroundTaskKind::Timer => t.p.warning,
        BackgroundTaskKind::Shell | BackgroundTaskKind::Other => t.p.tool,
    };
    glyph(kind_icon(kind), TASK_ICON).color(tone)
}

/// The activity row's right end: the chip, or while the panel is open and no task runs, the empty slot it hangs from.
pub(super) fn slot(c: Option<&Chip>, open: bool, t: &Theme) -> Option<El> {
    (c.is_some() || open).then(|| row().key(TASKS_SLOT).h(TASK_CHIP_H).center_y().children(c.map(|c| chip(c, open, t))))
}

/// The chip, pressable, ringed while its panel is open.
fn chip(c: &Chip, open: bool, t: &Theme) -> El {
    let p = t.p;
    let mark = match c.mark {
        ChipMark::Kind(kind) => kind_glyph(kind, t),
        ChipMark::Working | ChipMark::Still => {
            let tone = if c.mark == ChipMark::Working { p.working } else { p.warning };
            el().key("tasks-dot").size(size::ROW_DOT, size::ROW_DOT).radius(radii::PILL).fill(tone)
        }
    };
    let says = text(c.label.clone()).key("tasks-chip-text").shrink().min_w(size::ZERO).truncate().font(t.font.t.meta).color(p.text);
    let shell = row().key(TASKS_CHIP).label("Background tasks").help(c.tooltip.clone()).checked(open);
    button(shell)
        .h(TASK_CHIP_H)
        .max_w(t.task_chip_max_w())
        .shrink()
        .min_w(size::ZERO)
        .px(t.chip_pad())
        .gap(t.space.xs)
        .center_y()
        .radius(radii::CONTROL)
        .fill(p.hover)
        .border(size::BORDER, if open { p.accent } else { p.hover })
        .hover_border(p.accent)
        .preserve_focus_on_press(true)
        .on_press(|w: &mut WindowShell| w.session_mut().toggle_tasks())
        .child(mark)
        .child(says)
        .child(glyph(&CHEVRON_DOWN, TASK_STOP_ICON + size::BORDER).color(p.muted))
}

/// The open panel over the chip.
pub(super) fn panel(s: &State, cx: &Cx<WindowShell>, t: &Theme) -> Option<El> {
    let open = s.chat.tasks.as_ref()?;
    cx.layout(TASKS_SLOT)?;
    let p = t.p;
    let surface = surface_at(TASKS_PANEL, TASKS_SLOT, Align::End, s, cx, t).role("dialog").label("Background tasks").padding(size::BORDER);
    let surface = surface.on_any_press(close_outside(cx.layout(TASKS_SLOT), |w: &mut WindowShell| w.session_mut().close_tasks()));
    let surface = match room(s, cx, TASKS_SLOT) {
        Some(room) => surface.max_h(t.model_menu_h(room)),
        None => surface,
    };
    let head = text(title(open.panel.live())).key("tasks-title").w_full().px(t.space.md).py(t.space.sm).font(t.font.detail).color(p.muted);
    let head = head.border_sides(BOTTOM_RULE, p.border);
    let rows = open.panel.rows(s.shared().now_ms()).into_iter().map(|r| task_row(r, t));
    let list = padded_scrolling(col().key("tasks-rows").w_full().py(t.space.xs).children(rows), t).w_full().shrink().min_h(size::ZERO);
    let keys = foot("tasks-foot", crate::chat::tasks::foot(open.panel.any_stoppable()).to_owned(), t).border_sides(TOP_RULE, p.border);
    Some(surface.child(head).child(list).child(keys))
}

fn task_row(r: Row, t: &Theme) -> El {
    let p = t.p;
    let hover = r.id.clone();
    let title = text(r.title.clone()).key("task-title").shrink().min_w(size::ZERO).truncate().font(t.font.t.meta_strong).color(p.text);
    let head = row().key("task-head").w_full().gap(t.space.sm).center_y().child(title).children(r.badge.map(|b| badge(b, t)));
    let detail = r.detail.clone().map(|d| {
        let font = if r.command { t.font.t.mono_chip } else { t.font.detail };
        text(d.clone()).key("task-detail").w_full().truncate().help_when_truncated(d).font(font).color(p.muted)
    });
    let words = col().key("task-words").grow(size::FILL).min_w(size::ZERO).gap(t.space.xxs).child(head).children(detail);
    let clock = r.elapsed.clone().map(|e| text(e).key("task-elapsed").font(t.font.t.tabular).color(p.muted));
    let line = row()
        .key(reveal::task_row(&r.id))
        .role("listitem")
        .label(r.title.clone())
        .checked(r.active)
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.sm)
        .items_start()
        .on_hover(move |s: &mut WindowShell| s.session_mut().hover_task(&hover))
        .child(row().key("task-kind").pt(t.space.xxs).child(kind_glyph(r.kind, t)))
        .child(words)
        .children(clock)
        .children(stop(&r, t));
    let line = if r.active { line.fill(p.highlight) } else { line.hover_fill(p.hover) };
    if r.ended { line.opacity(TASK_ENDED_OPACITY) } else { line }
}

fn badge(b: Badge, t: &Theme) -> El {
    let ink = if b == Badge::Waiting { t.p.working } else { t.p.muted };
    // On the title's leading: a badge appearing as a task ends never grows its row.
    let says = text(b.says()).font(t.font.detail.lh(t.font.t.meta_strong.line_height)).color(ink);
    row().key("task-badge").px(t.space.xs).radius(radii::CONTROL).fill(t.p.hover).child(says)
}

/// Stop where the CLI stops this task alone: muted at rest, the danger tone under the pointer; `Stopping…` once asked.
fn stop(r: &Row, t: &Theme) -> Option<El> {
    let p = t.p;
    match r.stop {
        Stop::None => None,
        Stop::Stopping => Some(text("Stopping…").key("task-stopping").font(t.font.detail).color(p.muted)),
        Stop::Ready => {
            let id = r.id.clone();
            let shell = row().key("task-stop").label("Stop").help("Stop this task");
            let mark = glyph(&SQUARE_FILLED, TASK_STOP_ICON).color(p.muted).group_color(p.danger);
            let stop = button(shell)
                .size(TASK_STOP, TASK_STOP)
                .center()
                .radius(radii::CONTROL)
                .border(size::BORDER, p.clear)
                .hover_border(p.danger)
                .hover_group()
                .preserve_focus_on_press(true)
                .on_press(move |s: &mut WindowShell| s.session_mut().stop_task(&id))
                .child(mark);
            Some(stop)
        }
    }
}
