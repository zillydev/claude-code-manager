//! The Open tab (⌘4), as the Tauri app's OpenSessionsPane draws it: "N open" with Close idle over a hairline, then a
//! bordered card for every CLI the app runs, this window's first. A card says its session's name with its ✕, then its
//! CLI's mark, project and whose window it runs in; a green dot pulses beside the name while it runs a turn. A press
//! opens the session here, or for another window's CLI shows it there and brings that window forward. "This window"
//! and "Other windows" head the cards only while both kinds are listed.

use ccm_domain::SessionState;
use ccm_domain::backend::chat::HostPhase;
use rune::{El, Span, col, el, rich, row, text};

use super::parts::{button, dot, glyph, hairline, mono_provider, name_text, scrolling};
use crate::state::hosts::idle_hosts;
use crate::state::{OpenHost, State};
use crate::tokens::glyphs::{CLOSE, Status};
use crate::tokens::{Theme, Tone, opacity, radii, size};

pub(super) fn pane(s: &State, t: &Theme) -> El {
    let hosts = s.open_hosts();
    let body = if hosts.is_empty() {
        col()
            .w_full()
            .padding(t.space.lg)
            .child(text("No CLI runs in any window.").key("hosts-empty").wrap().font(t.font.control).color(t.p.muted))
    } else {
        let mixed = hosts.iter().any(|h| h.here) && hosts.iter().any(|h| !h.here);
        let mut list = col().key("hosts").w_full().padding(t.space.sm).gap(t.space.xs);
        for (at, h) in hosts.iter().enumerate() {
            if mixed && (at == 0 || hosts[at - 1].here != h.here) {
                list = list.child(group(h.here, at > 0, t));
            }
            list = list.child(card(s, h, t));
        }
        list
    };
    let scroller = col().key("open-list").w_full().grow(size::FILL).min_h(size::ZERO).child(body);
    col().child(head(s, hosts.len(), t)).child(hairline(t)).child(scrolling(scroller, t))
}

/// "N open" and Close idle, which only an idle CLI enables. Its label also counts the app's windows, which the tab
/// otherwise names only as this one or another.
fn head(s: &State, open: usize, t: &Theme) -> El {
    let windows = match s.open_window_keys().len() {
        0 => "no window".to_owned(),
        1 => "1 window".to_owned(),
        n => format!("{n} windows"),
    };
    let idle = !idle_hosts(&s.data().activity).is_empty();
    let close = row()
        .key("close-idle")
        .label("Close every idle CLI")
        .px(t.space.sm)
        .py(t.space.xxs)
        .radius(radii::CONTROL)
        .border(size::BORDER, t.p.border)
        .child(text("Close idle").font(t.font.control).color(t.p.muted));
    let close = if idle {
        button(close).hover_border(t.p.accent).on_press(State::close_idle)
    } else {
        close.role("button").disabled(true).opacity(opacity::DISABLED)
    };
    row()
        .key("open-head")
        .label(format!("{open} open, {windows}"))
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.sm)
        .center_y()
        .child(text(format!("{open} open")).key("open-total").font(t.font.control).color(t.p.muted))
        .child(el().grow(size::FILL))
        .child(close)
}

/// The caption over this window's cards or the others'.
fn group(here: bool, later: bool, t: &Theme) -> El {
    let (key, says) = if here { ("group-here", "THIS WINDOW") } else { ("group-others", "OTHER WINDOWS") };
    let line = row().w_full().px(t.space.xxs).child(text(says).key(key).font(t.font.caption).color(t.p.muted));
    if later { line.pt(t.space.sm) } else { line }
}

/// A CLI's card: the running dot's gutter, its session's name and ✕, then its mark, project and window.
fn card(s: &State, h: &OpenHost, t: &Theme) -> El {
    let host = h.host;
    let listed = s.data().row(&host.session);
    let name = s.data().name_of(&host.session);
    let settling = matches!(host.phase, HostPhase::Starting | HostPhase::Closing);
    let gutter = row().w(size::OPEN_GUTTER).h_full().center();
    let gutter = if host.state == SessionState::Running { gutter.child(dot(Status::Running, size::ROW_DOT, t)) } else { gutter };
    let to_close = host.session.clone();
    let close = button(
        row()
            .key("close")
            .label(format!("Close {name}"))
            .size(size::FIELD_TOOL, size::FIELD_TOOL)
            .center()
            .radius(radii::CONTROL)
            .hover_fill(t.p.hover),
    )
    .on_press(move |s: &mut State| s.close_host(&to_close))
    .child(glyph(&CLOSE, size::FIELD_TOOL_ICON).color(t.p.muted));
    let title = row()
        .w_full()
        .center_y()
        .child(gutter)
        .child(name_text(name.clone(), "name", t.font.control).color(if settling { t.p.muted } else { t.p.text }))
        .child(el().grow(size::FILL))
        .child(close);
    let mut facts = row().w_full().pl(size::OPEN_GUTTER).gap(t.space.xs).center_y();
    // The separator rides in the window's text: on its own, a caption "·" draws narrower than one glyph.
    let mut whose = String::new();
    if let Some(r) = listed {
        let project = name_text(r.project.clone(), "project", t.font.caption).color(t.p.muted);
        facts = facts.child(mono_provider(r.provider, Tone::Muted, t)).child(project);
        whose.push_str("· ");
    }
    let from = whose.len();
    whose.push_str(match (&h.owner, h.here) {
        (_, true) => "this window",
        (Some(_), false) => "other window",
        (None, false) => "no window",
    });
    // Another window's name reads as a link to it, as the Tauri app underlines it.
    let spans = if h.owner.is_some() && !h.here { vec![Span::new(from, whose.len()).underline(t.p.muted)] } else { Vec::new() };
    let facts = facts.child(rich(whose, spans).key("window").font(t.font.caption).color(t.p.muted));
    let (to_show, owner) = (host.session.clone(), h.owner.clone());
    let says = if h.here || h.owner.is_none() { format!("Open {name} here") } else { format!("Show {name} in its window") };
    let card = col()
        .key(format!("host:{}", host.session))
        .label(says)
        .w_full()
        .pl(t.space.xs)
        .pr(t.space.sm)
        .py(t.space.xs + t.space.xxs)
        .gap(t.space.xxs)
        .radius(radii::CONTROL)
        .fill(t.p.bg)
        .border(size::BORDER, t.p.border)
        .hover_border(t.p.accent)
        .focus_border(t.p.accent);
    button(card).on_press(move |s: &mut State| s.switch_to(&to_show, owner.as_ref())).child(title).child(facts)
}
