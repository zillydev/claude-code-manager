//! The open session's Details popover under the header's Details button: each fact on a line under its dim label, only
//! when it is known (its CLI, a remote's machine and connection, its id with `copy` always, its file and folder cut in their middle, branch, the CLI's
//! version, the session it was forked from, models with their efforts, context size, lifetime tokens, and its length
//! and event count from the transcript's stats), then the session's note in a band of its own. A press outside or
//! Escape closes it.

use crate::WindowShell;
use ccm_domain::details::{compact_tokens, effort_summary, format_duration, lifetime};
use rune::text::measure;
use rune::{Align, El, Side, Span, Tx, col, rich, row, text};

use super::parts::{menu_surface, mono_provider, small_button};
use ccm_domain::MachineId;

use crate::chat::model::model_title;
use crate::list::paths::abbreviate;
use crate::list::time::ago;
use crate::state::State;
use crate::state::catalog::Link;
use crate::tokens::typography::MEDIUM;
use crate::tokens::{Theme, Tone, radii, size};

/// The Details button's key, which its popover anchors under.
pub const DETAILS: &str = "header-details";
/// The session header the popover hangs under, `right-3` in from its edge.
pub const HEADER: &str = "session-header";

pub(super) fn details(s: &State, t: &Theme) -> Option<El> {
    let r = s.active()?;
    let p = t.p;
    let says = if s.session_id_copied() { "copied ✓" } else { "copy" };
    let copy = small_button("details-copy-id", says, &format!("Copy session id: {}", r.id), t)
        .on_press(|s: &mut WindowShell, tx: &mut Tx| s.session_mut().copy_session_id(tx));
    let id =
        text(r.id.to_string()).key("details-session").shrink().truncate().min_w(t.min_text_w()).font(t.font.mono_control).color(p.text);
    let cli = text(r.provider.who()).key("details-provider").font(t.font.control).color(p.text);
    let mut lines = vec![("cli", row().gap(t.space.xs).center_y().child(mono_provider(r.provider, Tone::Muted, t)).child(cli))];
    lines.extend(machine(s, &r.machine, t).map(|m| ("machine", m)));
    lines.push(("session", row().gap(t.space.sm).center_y().child(id).child(copy)));
    let home = s.data().home_of(&r.machine);
    if !r.file_path.is_empty() {
        let file = abbreviate(&r.file_path, home);
        lines.push(("file", text(file).key("details-file").truncate_middle().w_full().font(t.font.mono_control).color(p.text)));
    }
    if let Some(cwd) = &r.cwd {
        lines.push((
            "cwd",
            text(abbreviate(cwd, home)).key("details-cwd").truncate_middle().w_full().font(t.font.mono_control).color(p.text),
        ));
    }
    if let Some(branch) = &r.git_branch {
        lines.push(("branch", text(branch.clone()).key("details-branch").wrap().w_full().font(t.font.mono_control).color(p.accent)));
    }
    if let Some(parent) = &r.lineage.forked_from {
        let says = s.data().row(parent).map_or_else(|| parent.to_string(), |_| s.data().name_of(parent));
        lines.push(("forked from", text(says).key("details-forked-from").truncate().w_full().font(t.font.control).color(p.text)));
    }
    let stats = s.transcript().filter(|tr| tr.session == r.id).map(|tr| &tr.stats);
    if let Some(version) = stats.and_then(|st| st.cli_version.as_deref()) {
        lines.push(("version", text(version.to_owned()).key("details-version").font(t.font.mono_control).color(p.text)));
    }
    if let Some(stats) = stats {
        if !stats.models.is_empty() {
            let listed = s.shown_models();
            let models = stats.models.iter().enumerate().map(|(i, m)| {
                let name = model_title(listed, &m.model);
                let says = format!("{name} ×{}{}", m.lines, effort_summary(m).map(|e| format!(" ({e})")).unwrap_or_default());
                let spans = vec![Span::new(0, name.len()).weight(MEDIUM).color(p.assistant)];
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
    // The labels' column is as wide as the widest label shown.
    let label_w = lines.iter().map(|(label, _)| measure(label, &[], t.font.control, None).0).fold(size::ZERO, |w, l| w.max(l));
    let lines = lines.into_iter().map(|(label, value)| fact(label, value, label_w, t));
    let panel = col().key("details-facts").w_full().px(t.space.lg).py(t.space.md).gap(t.space.xs).children(lines);
    let surface = col().key("details").role("dialog").label("Session details").w(hung_w(s));
    let surface = menu_surface(surface, t).py(size::ZERO).radius(radii::CARD).on_key_preview(WindowShell::preview).child(panel);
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
    Some(hung("details-hang", surface))
}

/// The width of a popover hung under the header: `DETAILS_W`, or what a narrower pane leaves.
pub(super) fn hung_w(s: &State) -> f32 {
    s.transcript_view().scroll.viewport().map_or(size::DETAILS_W, |v| size::DETAILS_W.min(v[2] - size::DETAILS_INSET))
}

/// `surface` hung under the header, `right-3` in from its edge, past the mark lane: Rune holds the hanger `ANCHOR_INSET`
/// inside the window, which the header's edge is, and its padding takes the rest.
pub(super) fn hung(key: &str, surface: El) -> El {
    hung_under(HEADER, key, surface)
}

/// `hung` under the header `header`.
pub(super) fn hung_under(header: &str, key: &str, surface: El) -> El {
    let hang = col().key(key).anchored_fit(header, Side::Bottom, Align::End, size::MENU_GAP);
    hang.pr(size::DETAILS_RIGHT - size::ANCHOR_INSET).child(surface)
}

/// A remote session's machine and how its connection stands: connected with its round trip in the accent, else
/// reconnecting or when it last synced, over why it is not; none for This Mac.
fn machine(s: &State, id: &MachineId, t: &Theme) -> Option<El> {
    if *id == MachineId::Local {
        return None;
    }
    let data = s.data();
    let m = data.machine(id);
    let label = data.label_of(id);
    let now = s.shared().now_ms();
    let link = s.link_of(id);
    let (says, ink) = match (m, link) {
        (Some(m), Link::Up) => match (m.rtt_ms(), &m.capabilities) {
            (Some(rtt), _) => (format!("{label} · connected ({rtt} ms)"), t.p.accent),
            // A link that just dropped still reads as connected (`QUIET_MS`).
            (None, Some(_)) => (format!("{label} · connected"), t.p.accent),
            (None, None) => (format!("{label} · connecting…"), t.p.muted),
        },
        (Some(_), Link::Reconnecting) => (format!("{label} · reconnecting…"), t.p.muted),
        (None, _) | (_, Link::Offline) => {
            let seen =
                m.and_then(|m| m.last_seen_ms).map_or_else(|| "never synced".to_owned(), |at| format!("last synced {} ago", ago(now, at)));
            (format!("{label} · {seen}"), t.p.muted)
        }
    };
    let stands = text(says).key("details-machine").truncate().w_full().font(t.font.control).color(ink);
    let why = m.and_then(|m| m.why.clone()).filter(|_| link != Link::Up);
    let why = why.map(|why| text(why).key("details-machine-why").wrap().w_full().font(t.font.control).color(t.p.warning));
    Some(col().w_full().child(stands).children(why))
}

/// A figure in the text colour, then what it is, dim.
fn pair(key: &str, says: String, what: &str, t: &Theme) -> El {
    let figure = text(says).key(key).font(t.font.control).color(t.p.text);
    row().w_full().flex_wrap().gap(t.space.md).child(figure).child(text(what.to_owned()).font(t.font.control).color(t.p.muted))
}

/// One line of the popover: its dim label, right-aligned in a column `label_w` wide, on the first baseline of its value,
/// so a mono value, a wrapped one or the id centred on its `copy` all line up.
pub(super) fn fact(label: &str, value: El, label_w: f32, t: &Theme) -> El {
    let says = text(label.to_owned()).key("label").font(t.font.control).color(t.p.muted);
    let column = row().key("label-column").w(label_w).justify_end().child(says);
    let value = col().grow(size::FILL).min_w(size::ZERO).child(value);
    row().key(format!("fact-{label}")).w_full().gap(t.space.md).items_baseline().child(column).child(value)
}
