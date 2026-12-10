//! The open session's Details popover under the header's Details button (`TranscriptHeader.tsx`'s `StatsPanel`): each
//! fact on a line under its dim label, only when it is known (its id with `copy` always; its folder cut in its middle, branch,
//! models with their efforts, context size, lifetime tokens, and its length and event count from the transcript's
//! stats), then the session's note in a band of its own. A press outside or Escape closes it.

use ccm_domain::details::{compact_tokens, effort_summary, format_duration, lifetime, short_model};
use rune::text::measure;
use rune::{Align, El, Side, Span, Tx, col, rich, row, text};

use super::parts::{menu_surface, small_button};
use crate::list::paths::abbreviate;
use crate::state::{Copied, State, keys};
use crate::tokens::typography::MEDIUM;
use crate::tokens::{Theme, radii, size};

/// The Details button's key, which its popover anchors under.
pub const DETAILS: &str = "header-details";
/// The session header the popover hangs under, `right-3` in from its edge.
pub const HEADER: &str = "session-header";

pub(super) fn details(s: &State, t: &Theme) -> Option<El> {
    let r = s.active()?;
    let p = t.p;
    let says = if s.copied(Copied::SessionId) { "copied ✓" } else { "copy" };
    let copy = small_button("details-copy-id", says, &format!("Copy session id: {}", r.id), t)
        .on_press(|s: &mut State, tx: &mut Tx| s.copy_session_id(tx));
    let id =
        text(r.id.to_string()).key("details-session").shrink().truncate().min_w(t.min_text_w()).font(t.font.mono_control).color(p.text);
    let mut lines = vec![("session", row().gap(t.space.sm).center_y().child(id).child(copy))];
    if let Some(cwd) = &r.cwd {
        lines.push((
            "cwd",
            text(abbreviate(cwd, s.shared().home())).key("details-cwd").truncate_middle().w_full().font(t.font.mono_control).color(p.text),
        ));
    }
    if let Some(branch) = &r.git_branch {
        lines.push(("branch", text(branch.clone()).key("details-branch").wrap().w_full().font(t.font.mono_control).color(p.accent)));
    }
    let stats = s.transcript().filter(|tr| tr.session == r.id).map(|tr| &tr.stats);
    if let Some(stats) = stats {
        if !stats.models.is_empty() {
            let models = stats.models.iter().enumerate().map(|(i, m)| {
                let name = short_model(&m.model);
                let says = format!("{name} ×{}{}", m.lines, effort_summary(m).map(|e| format!(" ({e})")).unwrap_or_default());
                let spans = vec![Span::new(0, name.len()).mono().color(p.assistant)];
                rich(says, spans).key(format!("model-{i}")).font(t.font.control).color(p.muted)
            });
            lines.push(("model", row().key("details-models").w_full().flex_wrap().gap(t.space.md).children(models)));
        }
        if stats.context_tokens > 0 {
            let says = format!("{} tokens", compact_tokens(stats.context_tokens));
            lines.push(("context", pair("details-context", says, "current window size", t)));
        }
        let life = lifetime(stats, r.provider);
        lines.push(("lifetime", pair("details-lifetime", life.processed, &life.parts, t)));
        let length = stats.duration_secs.map_or_else(|| "—".to_owned(), format_duration);
        lines.push(("duration", pair("details-duration", length, &format!("{} events", stats.messages), t)));
    }
    // The labels' column is as wide as the widest label shown (`auto` in the Tauri grid).
    let label_w = lines.iter().map(|(label, _)| measure(label, &[], t.font.control, None).0).fold(size::ZERO, |w, l| w.max(l));
    let lines = lines.into_iter().map(|(label, value)| fact(label, value, label_w, t));
    let panel = col().key("details-facts").w_full().px(t.space.lg).py(t.space.md).gap(t.space.xs).children(lines);
    let surface = col().key("details").role("dialog").label("Session details").w(s
        .transcript_view()
        .scroll
        .viewport()
        .map_or(size::DETAILS_W, |v| size::DETAILS_W.min(v[2] - size::DETAILS_INSET)));
    let surface = menu_surface(surface, t).py(size::ZERO).radius(radii::CARD).on_key_preview(keys::on_preview).child(panel);
    let note = s.data().meta.sessions.get(r.id.as_str()).and_then(|m| m.note.as_deref()).filter(|n| !n.trim().is_empty());
    let surface = match note {
        Some(note) => {
            let says = format!("Note: {note}");
            let spans = vec![Span::new(0, "Note:".len()).weight(MEDIUM).color(p.text)];
            let band = rich(says, spans).key("details-note").wrap().w_full().font(t.font.control).color(p.muted);
            surface.child(col().w_full().h(size::BORDER).fill(p.border)).child(col().w_full().px(t.space.lg).py(t.space.sm).child(band))
        }
        None => surface,
    };
    // `right-3` in from the header's edge, past the mark lane: Rune holds the hanger `ANCHOR_INSET` inside the window,
    // which the header's edge is, and its padding takes the rest.
    let hang = col().key("details-hang").anchored_fit(HEADER, Side::Bottom, Align::End, size::MENU_GAP);
    Some(hang.pr(size::DETAILS_RIGHT - size::ANCHOR_INSET).child(surface))
}

/// A figure in the text colour, then what it is, dim.
fn pair(key: &str, says: String, what: &str, t: &Theme) -> El {
    let figure = text(says).key(key).font(t.font.control).color(t.p.text);
    row().w_full().flex_wrap().gap(t.space.md).child(figure).child(text(what.to_owned()).font(t.font.control).color(t.p.muted))
}

/// One line of the popover: its dim label, right-aligned in a column `label_w` wide, on the first baseline of its value
/// (the Tauri grid's `items-baseline`), so a mono value, a wrapped one or the id centred on its `copy` all line up.
fn fact(label: &str, value: El, label_w: f32, t: &Theme) -> El {
    let says = text(label.to_owned()).key("label").font(t.font.control).color(t.p.muted);
    let column = row().key("label-column").w(label_w).justify_end().child(says);
    let value = col().grow(size::FILL).min_w(size::ZERO).child(value);
    row().key(format!("fact-{label}")).w_full().gap(t.space.md).items_baseline().child(column).child(value)
}
