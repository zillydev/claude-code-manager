//! The Workers popover under the header, matching the project selector's visual language: a compact summary bar
//! over a hairline, uppercase section heads when live, full-bleed rows on vertical guide lines with overlaid fold
//! chevrons and a check on the viewed worker, and the key legend under a hairline.

use crate::WindowShell;
use ccm_domain::{SessionId, SessionRow, SessionState};
use rune::{El, Tx, col, el, row, text};

use super::super::details::{hung, hung_w};
use super::super::parts::{button, dot, glyph, hairline, hard_scrolling, menu_surface, mono_provider, name_text};
use super::super::sessions::{check, key_hints, section_head};
use super::active;
use crate::list::filter::last_turn_ms;
use crate::list::registry::BETWEEN;
use crate::list::time::ago;
use crate::list::workers::{Entry, Key};
use crate::state::workers::{WORKERS_POPOVER, entry_key, on_workers_key, workers};
use crate::state::{State, row_model_name};
use crate::tokens::glyphs::chat::CHEVRON_DOWN;
use crate::tokens::glyphs::{ARROW_LEFT, CHEVRON_RIGHT, WORKERS};
use crate::tokens::{Theme, Tone, ems, radii, size};

/// The default legend under the rows.
const LEGEND: [(&str, &str); 4] = [("↑↓", "move"), ("←→", "fold"), ("↵", "open"), ("⌘J", "close")];
/// Cap nested visual indentation so deep chains still leave the worker name readable in the narrowest pane.
const MAX_INDENT_DEPTH: usize = 4;

pub(in crate::views) fn popover(s: &State, t: &Theme) -> Option<El> {
    let owner = s.workers_owner()?;
    let entries = s.worker_entries();
    let cursor = s.worker_cursor(&entries);
    let live = s.workers.tally(&owner).is_some_and(|t| active(t) > 0);
    let mut rows = Vec::with_capacity(entries.len() + 3);
    let mut prev_section: Option<&'static str> = None;
    for (at, entry) in entries.iter().enumerate() {
        let section = live.then(|| section_of(s, entry)).flatten();
        if let Some(name) = section
            && prev_section != Some(name)
        {
            rows.push(section_head(rows.len(), name, t));
            prev_section = Some(name);
        }
        rows.push(line(s, entry, cursor == Some(at), t));
    }
    let list = hard_scrolling(col().key("worker-lines").w_full().shrink().min_h(size::ZERO).children(rows), t);
    let surface = col().key(WORKERS_POPOVER).role("dialog").label("Workers").w(hung_w(s)).shrink().min_h(size::ZERO);
    let surface = menu_surface(surface, t)
        .on_key_preview(|w: &mut WindowShell, ev, tx| on_workers_key(w.session_mut(), ev, tx))
        .child(head(s, &owner, t))
        .child(hairline(t))
        .child(list.max_h(t.em(ems::PICKER_LIST)))
        .child(hairline(t))
        .child(foot(t));
    Some(hung("workers-hang", surface))
}

fn section_of(s: &State, entry: &Entry) -> Option<&'static str> {
    if entry.depth > 0 {
        return None;
    }
    match &entry.key {
        Key::Finished(None) => Some("Finished"),
        Key::Worker(id) if s.workers.state(id) == SessionState::AwaitingInput => Some("Waiting"),
        Key::Worker(_) => Some("Running"),
        Key::Finished(Some(_)) => None,
    }
}

/// `Workers · 86`, live counts, and a button back to the main session while viewing a worker.
fn head(s: &State, owner: &SessionId, t: &Theme) -> El {
    let tally = s.workers.tally(owner).cloned().unwrap_or_default();
    let title = text(format!("Workers · {}", tally.total)).key("workers-title").font(t.font.control_strong).color(t.p.text);
    let running = active(&tally) - tally.waiting;
    let mut summary = row().key("workers-doing").shrink().min_w(size::ZERO).gap(t.space.xs).center_y();
    let says = |key: &str, says: String, ink| text(says).key(key).font(t.font.caption).color(ink);
    if running > 0 {
        summary = summary.child(says("workers-running", format!("{running} running"), t.p.at_work(false)));
    }
    if tally.waiting > 0 {
        let prefix = if running > 0 { "· " } else { "" };
        summary = summary.child(says("workers-waiting", format!("{prefix}{} waiting", tally.waiting), t.p.warning));
    }
    let left = row()
        .grow(size::FILL)
        .gap(t.space.xs + t.space.xxs)
        .center_y()
        .child(glyph(&WORKERS, size::META_ICON).color(t.p.accent))
        .child(title)
        .child(summary);
    // The surface already pads its top by `xs`, matching the project picker's top bar.
    row()
        .key("workers-head")
        .w_full()
        .px(t.space.sm)
        .pt(t.space.sm - t.space.xs)
        .pb(t.space.sm)
        .gap(t.space.sm)
        .flex_wrap()
        .justify_end()
        .center_y()
        .child(left)
        .children(back_to_main(s, t))
}

fn back_to_main(s: &State, t: &Theme) -> Option<El> {
    let owner = s.workers_main()?;
    let owner_name = s.data().name_of(&owner);
    let help = format!("Back to {owner_name}");
    let shape = row()
        .key("workers-main")
        .label(format!("Back to main session: {owner_name}"))
        .help(help)
        .px(t.space.sm)
        .py(t.space.xxs)
        .gap(t.space.xs)
        .center_y()
        .radius(radii::CONTROL)
        .fill(t.p.bg)
        .border(size::BORDER, t.p.accent);
    Some(
        button(shape)
            .preserve_focus_on_press(true)
            .hover_fill(t.p.selection)
            .on_press(|s: &mut WindowShell| s.session_mut().open_workers_main())
            .child(glyph(&ARROW_LEFT, size::META_ICON).color(t.p.accent))
            .child(text("Main session").key("value").font(t.font.caption).color(t.p.accent)),
    )
}

/// One full-bleed row matching the project picker: a `lead` column with vertical guide line for nested rows, overlaid
/// chevron button on foldable rows, label + check on the viewed worker, and compact right-aligned tail.
fn line(s: &State, entry: &Entry, lit: bool, t: &Theme) -> El {
    match &entry.key {
        Key::Worker(id) => match s.data().row(id) {
            Some(r) => worker_row(s, entry, r, lit, t),
            None => el(),
        },
        Key::Finished(under) => finished_row(s, entry, under.as_ref(), lit, t),
    }
}

fn lead_column(child: bool, t: &Theme) -> El {
    let slot = col().key("lead").w(size::META_ICON).self_stretch().items_center();
    if child { slot.child(el().w(size::BORDER).grow(size::FILL).fill(t.p.border)) } else { slot }
}

fn row_button(key: &str, label: &str, t: &Theme) -> El {
    let shape = row().key(key.to_owned()).label(label.to_owned()).size(size::MORE, size::MORE).center().radius(radii::CONTROL);
    button(shape.border(size::BORDER, t.p.clear)).preserve_focus_on_press(true).hover_fill(t.p.bg).hover_border(t.p.border)
}

fn worker_row(s: &State, entry: &Entry, r: &SessionRow, lit: bool, t: &Theme) -> El {
    let depth = entry.depth.min(MAX_INDENT_DEPTH);
    let inset = t.space.sm * depth as f32;
    let lead = lead_column(depth > 0, t);
    let taken = entry.clone();
    let waiting = s.workers.state(&r.id) == SessionState::AwaitingInput;
    let idle = s.workers.state(&r.id) == SessionState::Idle;
    let viewed = s.active_id() == Some(&r.id);
    let name = s.data().name_of(&r.id);
    let muted = t.p.muted_on(lit);
    let ink = if idle && !viewed && !lit { muted } else { t.p.text };
    let fold = entry.open.map(|open| {
        let (key, label) = (entry.key.clone(), if open { "Fold its workers" } else { "Show its workers" });
        let chevron = glyph(if open { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(muted);
        row_button("fold", label, t).on_press(move |s: &mut WindowShell| s.session_mut().fold_workers(&key, !open)).child(chevron)
    });
    let mut content =
        row().grow(size::FILL).min_w(size::ZERO).pl(inset).py(t.space.xs + t.space.xxs).gap(t.space.xs + t.space.xxs).center_y();
    let overlay_fold = if depth > 0 {
        if let Some(f) = fold {
            content = content.child(f);
        }
        None
    } else {
        fold
    };
    let content = content
        .child(mono_provider(
            r.provider,
            if waiting {
                Tone::Warning
            } else if idle && !viewed {
                Tone::Muted
            } else {
                Tone::Accent
            },
            t,
        ))
        .child(name_text(name.clone(), "name", t.font.detail).color(ink))
        .children(viewed.then(|| check(true, t).key("viewing")))
        .child(el().key("spacer").grow(size::FILL))
        .child(tail(s, r, waiting, lit, t));
    let mut row_el = button(row().key(entry_key(&entry.key)).label(name).w_full().px(t.space.md).gap(t.space.sm))
        .role("menuitemcheckbox")
        .checked(viewed)
        .preserve_focus_on_press(true)
        .hover_fill(t.p.hover)
        .on_press(move |s: &mut WindowShell, _tx: &mut Tx| s.session_mut().take_worker(&taken))
        .child(lead)
        .child(content);
    if let Some(fold) = overlay_fold {
        let left = t.space.md - (size::MORE - size::META_ICON) / 2.0;
        row_el = row_el.child(col().pin(Some(left), Some(size::ZERO), None, Some(size::ZERO)).center().child(fold));
    }
    match (lit, waiting) {
        (true, _) => row_el.fill(t.p.highlight),
        (false, true) => row_el.fill(t.p.waiting_row()),
        (false, false) => row_el,
    }
}

fn finished_row(s: &State, entry: &Entry, under: Option<&SessionId>, lit: bool, t: &Theme) -> El {
    let depth = entry.depth.min(MAX_INDENT_DEPTH);
    let inset = t.space.sm * depth as f32;
    let lead = lead_column(depth > 0, t);
    let taken = entry.clone();
    let muted = t.p.muted_on(lit);
    let (n, below) = entry.finished.unwrap_or_default();
    let says = match (under, below) {
        (Some(id), _) => format!("{n} finished in {}", s.worker_name(id)),
        (None, 0) => format!("{n} finished"),
        (None, below) => format!("{n} finished{BETWEEN}{} below", workers(below)),
    };
    let chevron = glyph(if entry.open == Some(true) { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(muted);
    let mut content =
        row().grow(size::FILL).min_w(size::ZERO).pl(inset).py(t.space.xs + t.space.xxs).gap(t.space.xs + t.space.xxs).center_y();
    let overlay_chevron = if depth > 0 {
        content = content.child(chevron);
        None
    } else {
        Some(chevron)
    };
    let content = content.child(name_text(says.clone(), "says", t.font.detail).color(muted));
    let mut row_el = button(row().key(entry_key(&entry.key)).label(says).w_full().px(t.space.md).gap(t.space.sm))
        .role("menuitem")
        .preserve_focus_on_press(true)
        .hover_fill(t.p.hover)
        .on_press(move |s: &mut WindowShell, _tx: &mut Tx| s.session_mut().take_worker(&taken))
        .child(lead)
        .child(content);
    if let Some(chevron) = overlay_chevron {
        let left = t.space.md - (size::MORE - size::META_ICON) / 2.0;
        let slot = row().size(size::MORE, size::MORE).center().child(chevron);
        row_el = row_el.child(col().pin(Some(left), Some(size::ZERO), None, Some(size::ZERO)).center().child(slot));
    }
    if lit { row_el.fill(t.p.highlight) } else { row_el }
}

/// Right-aligned compact tail: live status dot, model and elapsed time separated by `·`. It never shrinks, so a long
/// worker name truncates before the model does.
fn tail(s: &State, r: &SessionRow, waiting: bool, lit: bool, t: &Theme) -> El {
    let muted = t.p.muted_on(lit);
    let since = s.workers.waiting_since(&r.id).unwrap_or_else(|| last_turn_ms(r));
    let when = ago(s.shared().now_ms(), since);
    let state = s.workers.state(&r.id);
    let live_dot = (state != SessionState::Idle).then(|| dot(s.own_status(r), size::ROW_DOT, t));
    let model = row_model_name(s.data(), r).map(|name| text(format!("{name}{BETWEEN}")).key("model").font(t.font.caption).color(muted));
    let time_text = if waiting { format!("waiting{BETWEEN}{when}") } else { when };
    let time = text(time_text).key(if waiting { "waiting" } else { "since" }).font(t.font.caption).color(if waiting {
        t.p.warning
    } else {
        muted
    });
    let detail = row().center_y().children(model).child(time);
    row().key("tail").gap(t.space.xs + t.space.xxs).center_y().children(live_dot).child(detail)
}

fn foot(t: &Theme) -> El {
    row().key("workers-foot").w_full().px(t.space.md).pt(t.space.xs + t.space.xxs).pb(t.space.xxs).child(key_hints(
        "workers-keys",
        &LEGEND,
        t,
    ))
}
