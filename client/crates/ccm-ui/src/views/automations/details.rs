//! How an automation is set up, hung under its header.

use crate::WindowShell;
use ccm_domain::MachineId;
use rune::text::measure;
use rune::{El, col, text};

use super::super::details::{fact, hung_under};
use super::super::parts::menu_surface;
use super::HEADER;
use crate::list::automations::span;
use crate::list::paths::abbreviate;
use crate::state::State;
use crate::tokens::{Theme, radii, size};

pub(in crate::views) fn details(s: &State, t: &Theme) -> Option<El> {
    let id = s.automation_page()?.automation();
    let a = s.data().automations.get(id)?;
    let w = s.data().projects.workspace(id);
    let p = t.p;
    let plain = |says: String| text(says).wrap().w_full().font(t.font.control).color(p.text);
    let mono = |says: String| {
        text(says).wrap_anywhere().w_full().selectable(true).selection_color(p.text_selection).font(t.font.mono_control).color(p.text)
    };
    let mut lines = vec![("automation", mono(id.to_owned()).key("details-automation"))];
    if let Some(w) = w {
        lines.push(("folder", mono(abbreviate(&w.path, s.data().home_of(&MachineId::Local)))));
    }
    if let Some(c) = &a.applied {
        lines.push(("command", mono(c.command.join(" ")).key("details-command")));
        let schedule = if c.schedule.is_empty() { "Manual runs only".to_owned() } else { c.schedule.join("\n") };
        lines.push(("schedule", plain(schedule)));
        if !c.schedule.is_empty() {
            let missed = match (c.skips_missed, c.max_lateness_ms) {
                (true, _) => "skipped".to_owned(),
                (false, Some(late)) => format!("the latest runs once, up to {} late", span(late)),
                (false, None) => "the latest runs once".to_owned(),
            };
            lines.push(("missed slots", plain(missed)));
        }
        let overlap = if c.cancels_previous { "cancels the run before it" } else { "skipped while a run is going" };
        lines.push(("overlap", plain(overlap.to_owned())));
        lines.push(("time limit", plain(format!("{} an attempt, not counting your answers", span(c.timeout_ms)))));
        let retries = if c.retries == 0 { "none".to_owned() } else { format!("{}, {} apart", c.retries, span(c.retry_delay_ms)) };
        lines.push(("retries", plain(retries)));
        lines.extend(c.stale_after_ms.map(|after| ("stale after", plain(format!("{} with no success", span(after))))));
    }
    let last = a.last_success_ms.map_or_else(|| "never".to_owned(), |at| s.with_clock(|clock| clock.moment(at)));
    lines.push(("last success", plain(last)));
    let label_w = lines.iter().map(|(label, _)| measure(label, &[], t.font.control, None).0).fold(size::ZERO, f32::max);
    let lines = lines.into_iter().map(|(label, value)| fact(label, value, label_w, t));
    let panel = col().w_full().px(t.space.lg).py(t.space.md).gap(t.space.xs).children(lines);
    let surface =
        col().key("automation-details-panel").role("dialog").label("Automation details").w(size::MENU_MAX_W + size::HEADING_MIN_W / 2.0);
    let surface = menu_surface(surface, t).py(size::ZERO).radius(radii::CARD).on_key_preview(WindowShell::preview).child(panel);
    Some(hung_under(HEADER, "automation-details-hang", surface))
}
