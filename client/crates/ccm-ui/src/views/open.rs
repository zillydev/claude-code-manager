//! The Open tab (⌘4): "N open" with Close idle over a hairline, then a bordered card for every CLI the app runs on a
//! machine that answers, this window's first. A card says its session's name with its ✕, then its CLI's mark, project
//! and whose window it runs in, and the live workers under it; a green dot shows while it runs a turn, an amber one while it waits. "This window" and
//! "Other windows" head the cards while both kinds are listed; with a remote configured the cards group under each
//! machine's name instead and say what each host is doing.

use crate::WindowShell;
use ccm_domain::SessionState;
use ccm_domain::backend::chat::HostPhase;
use rune::{El, Span, col, el, rich, row, text};

use super::parts::{button, dot, glyph, hairline, mono_provider, name_text, scrolling};
use crate::state::workers::workers;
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
        let by_machine = s.data().has_remotes();
        let mixed = hosts.iter().any(|h| h.here) && hosts.iter().any(|h| !h.here);
        let mut list = col().key("hosts").w_full().padding(t.space.sm).gap(t.space.xs);
        for (at, h) in hosts.iter().enumerate() {
            if by_machine && (at == 0 || hosts[at - 1].machine != h.machine) {
                list = list.child(machine_group(s, &h.machine, at > 0, t));
            } else if !by_machine && mixed && (at == 0 || hosts[at - 1].here != h.here) {
                list = list.child(group(h.here, at > 0, t));
            }
            list = list.child(card(s, h, by_machine, t));
        }
        let note = "Offline remotes are omitted from Open & badge count.";
        let offline = s.data().remotes().any(|m| m.id.as_ref().is_some_and(|id| s.offline(id)));
        list.children(offline.then(|| text(note).key("hosts-offline").wrap().w_full().pt(t.space.xs).font(t.font.caption).color(t.p.muted)))
    };
    let scroller = col().key("open-list").w_full().grow(size::FILL).min_h(size::ZERO).child(body);
    col().child(head(s, hosts.len(), t)).child(hairline(t)).child(scrolling(scroller, t))
}

/// "N open" and Close idle, which only an idle CLI enables. Its label also counts the app's windows, which the tab
/// otherwise names only as this one or another.
fn head(s: &State, open: usize, t: &Theme) -> El {
    let windows = match s.shared().session_window_keys().len() {
        0 => "no window".to_owned(),
        1 => "1 window".to_owned(),
        n => format!("{n} windows"),
    };
    let idle = !s.closable_hosts().is_empty();
    let close = row()
        .key("close-idle")
        .label("Close every idle CLI")
        .px(t.space.sm)
        .py(t.space.xxs)
        .radius(radii::CONTROL)
        .border(size::BORDER, t.p.border)
        .child(text("Close idle").font(t.font.control).color(t.p.muted));
    let close = if idle {
        button(close).hover_border(t.p.accent).on_press(|w: &mut WindowShell| w.session_mut().close_idle())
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

/// A machine's caption over its hosts' cards, while a remote is configured.
fn machine_group(s: &State, machine: &ccm_domain::MachineId, later: bool, t: &Theme) -> El {
    let says = s.data().label_of(machine).to_uppercase();
    let line = row().w_full().px(t.space.xxs).child(text(says).key("group-machine").font(t.font.caption).color(t.p.muted));
    if later { line.pt(t.space.sm) } else { line }
}

/// A CLI's card: the running or waiting dot's gutter, its session's name and ✕, then its mark, project and window
/// (grouped by machine: what it is doing, and another window only when it lives in one).
fn card(s: &State, h: &OpenHost, by_machine: bool, t: &Theme) -> El {
    let listed = s.data().row(&h.session);
    let name = s.worker_name(&h.session);
    let settling = h.host.is_none_or(|host| matches!(host.phase, HostPhase::Starting | HostPhase::Closing));
    let asks = listed.is_some_and(|r| s.asks(r));
    let state = h.host.map(|host| if asks { SessionState::AwaitingInput } else { host.state });
    let gutter = row().w(size::OPEN_GUTTER).h_full().center();
    let gutter = match state {
        Some(SessionState::Running) => gutter.child(dot(Status::Running, size::ROW_DOT, t)),
        Some(SessionState::Background) => gutter.child(dot(Status::Background, size::ROW_DOT, t)),
        Some(SessionState::AwaitingInput) => gutter.child(dot(Status::Waiting, size::ROW_DOT, t)),
        Some(SessionState::Idle) | None => gutter,
    };
    let close = h.host.map(|host| {
        let to_close = host.session.clone();
        button(
            row()
                .key("close")
                .label(format!("Close {name}"))
                .size(size::FIELD_TOOL, size::FIELD_TOOL)
                .center()
                .radius(radii::CONTROL)
                .hover_fill(t.p.hover),
        )
        .on_press(move |s: &mut WindowShell| s.session_mut().close_host(&to_close))
        .child(glyph(&CLOSE, size::FIELD_TOOL_ICON).color(t.p.muted))
    });
    let title = row()
        .w_full()
        .center_y()
        .child(gutter)
        .child(name_text(name.clone(), "name", t.font.control).color(if settling { t.p.muted } else { t.p.text }))
        .child(el().grow(size::FILL))
        .children(close);
    let mut facts = row().w_full().pl(size::OPEN_GUTTER).gap(t.space.xs).center_y();
    // The separator rides in the window's text: on its own, a caption "·" draws narrower than one glyph.
    let mut whose = String::new();
    if let Some(r) = listed {
        let project = name_text(s.project_name(r), "project", t.font.caption).color(t.p.muted);
        facts = facts.child(mono_provider(r.provider, Tone::Muted, t)).child(project);
        whose.push_str("· ");
    }
    if h.host.is_none() {
        whose.push_str("not running");
    } else if by_machine {
        whose.push_str(match state {
            Some(SessionState::Running) => "Running",
            Some(SessionState::Background) => "Background",
            Some(SessionState::AwaitingInput) => "Waiting for you",
            Some(SessionState::Idle) | None => "Idle",
        });
        if h.home.is_some() && !h.here {
            whose.push_str(" · ");
        }
    }
    let from = whose.len();
    whose.push_str(match (&h.home, h.here, by_machine) {
        (_, true, false) => "this window",
        (Some(_), false, _) => "other window",
        (None, false, false) if h.host.is_some() => "no window",
        _ => "",
    });
    // Another window's name is underlined as a link to that window.
    let spans = if h.home.is_some() && !h.here { vec![Span::new(from, whose.len()).underline(t.p.muted)] } else { Vec::new() };
    let facts = facts.child(rich(whose, spans).key("window").font(t.font.caption).color(t.p.muted));
    let under = (!h.workers.is_empty()).then(|| {
        let says = match h.workers_running() {
            0 => format!("+ {}", workers(h.workers.len())),
            n => format!("+ {} · {n} running", workers(h.workers.len())),
        };
        let line = name_text(says, "host-workers", t.font.caption).color(t.p.muted);
        row().w_full().pl(size::OPEN_GUTTER).child(line)
    });
    let (to_show, home) = (h.session.clone(), h.home.clone());
    let says = if h.here || h.home.is_none() { format!("Open {name} here") } else { format!("Show {name} in its window") };
    let card = col()
        .key(format!("host:{}", h.session))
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
    button(card)
        .on_press(move |s: &mut WindowShell| s.session_mut().open_card(&to_show, home.as_ref()))
        .child(title)
        .child(facts)
        .children(under)
}
