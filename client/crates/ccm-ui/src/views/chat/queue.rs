//! The queue tray over the activity row: a dashed card per prompt waiting behind the running turn, oldest first,
//! `Queued` (or `Sending…`) over its text, clamped to two lines until a press opens it, and its ghost buttons: Send now
//! (Interrupt & send) on the oldest queued row while no card waits, Edit, Withdraw. A steer the CLI holds until its next step
//! reads `Steering…` with no buttons on every CLI: it is never given back on request. Each row is a focus stop
//! Shift+Tab reaches, whose keys are the queue layer's (`chat::keys::row_key`).

use crate::WindowShell;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{El, Icon, KeyEvent, Tx, col, row, text};

use crate::state::State;
use crate::state::chat::{Queued, queue_row};
use crate::tokens::chat::{QUEUE_CLAMP_LINES, QUEUE_DASH, QUEUE_ICON};
use crate::tokens::glyphs::CLOSE;
use crate::tokens::glyphs::chat::{CORNER_DOWN_LEFT, PENCIL};
use crate::tokens::{Theme, opacity, radii, size};
use crate::views::parts::{glyph, hard_scrolling};

pub(super) fn tray(s: &State, raised: bool, t: &Theme) -> Option<El> {
    let rows = s.chat_queued();
    if rows.is_empty() {
        return None;
    }
    // Send now acts on the oldest prompt it can run next, which a steer ahead of it never is.
    let first = s.chat().and_then(|c| c.withdrawable().into_iter().next()).filter(|_| s.can_interrupt_for_queue());
    let rows = rows.into_iter().map(|q| {
        let send_now = first.as_ref() == Some(&q.prompt);
        queued(s, q, send_now, raised, t)
    });
    // The tray gives way first when the pane is short, scrolling under its own bar.
    let rows = col().key("queue-tray").w_full().gap(t.space.xs).children(rows);
    Some(hard_scrolling(rows, t).w_full().shrink().min_h(size::ZERO))
}

fn queued(s: &State, q: Queued, send_now: bool, raised: bool, t: &Theme) -> El {
    let p = t.p;
    let open = s.chat.queue_open.contains(&q.prompt);
    let label = match (q.sending, q.steering) {
        (true, _) => "Sending…",
        (false, true) => "Steering…",
        (false, false) => "Queued",
    };
    let says = text(q.text.clone()).key("queued-text").w_full().wrap_anywhere().font(t.font.t.bubble).color(p.text);
    let says = if open { says } else { says.max_lines(QUEUE_CLAMP_LINES) };
    let toggled = q.prompt.clone();
    let body = col()
        .key("queued-body")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .on_press(move |s: &mut WindowShell| s.session_mut().toggle_queued(&toggled))
        .child(text(label).key("queued-label").font(t.font.t.meta).color(p.muted))
        .child(says);
    let mut actions = row().key("queued-actions").gap(t.space.xxs).pt(t.space.xxs).center_y();
    // A row asked back waits for the host, dimmed, its buttons off.
    let live = |b: El, press: Box<dyn Fn(&mut WindowShell)>| {
        if q.taking { b.disabled(true) } else { b.on_press(move |s: &mut WindowShell| press(s)) }
    };
    if send_now {
        actions = actions.child(live(
            ghost("queued-send-now", "Interrupt and send now (⌃Enter)", &CORNER_DOWN_LEFT, t),
            Box::new(|w: &mut WindowShell| w.session_mut().queue_send_now()),
        ));
    }
    let (edit, withdraw, keyed) = (q.prompt.clone(), q.prompt.clone(), q.prompt.clone());
    actions = actions
        .child(live(
            ghost("queued-edit", "Edit in the box (Enter)", &PENCIL, t),
            Box::new(move |s| s.session_mut().queue_edit(edit.clone())),
        ))
        .child(live(
            ghost("queued-withdraw", "Withdraw (Backspace)", &CLOSE, t),
            Box::new(move |s| s.session_mut().queue_withdraw(withdraw.clone())),
        ));
    let preview: String = q.text.chars().take(QUEUE_LABEL_CHARS).collect();
    let row_ = row()
        .key(queue_row(&q.prompt))
        .label(format!("{} message: {preview}", if q.steering { "Steering" } else { "Queued" }))
        .w_full()
        .items_start()
        .gap(t.space.sm)
        .px(t.space.md)
        .py(t.queue_pad_y())
        .radius(radii::CARD)
        .fill(if raised { p.inset } else { p.surface })
        .border(size::BORDER, p.border)
        .border_dash(QUEUE_DASH.0, QUEUE_DASH.1)
        .focusable(true)
        .no_focus_ring()
        .focus_border(p.muted)
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().focus_moved(KeyFocus::Dock, focused))
        .on_key(move |s: &mut WindowShell, ev: &KeyEvent, tx: &mut Tx| s.session_mut().queue_row_press(&keyed, ev, tx))
        .child(body)
        .children((!q.sending && !q.steering).then_some(actions));
    if q.taking { row_.opacity(opacity::DISABLED_SOFT) } else { row_ }
}

/// How much of a queued prompt its row's label names.
const QUEUE_LABEL_CHARS: usize = 80;

/// A row's ghost button (`h-6 px-2`, its glyph dim until the pointer lights it), never a focus stop of its own.
fn ghost(key: &str, tooltip: &str, icon: &'static Icon, t: &Theme) -> El {
    row()
        .key(key)
        .role("button")
        .label(tooltip)
        .help(tooltip)
        .h(size::TOOL)
        .px(t.space.sm)
        .center()
        .radius(radii::CONTROL)
        .hover_fill(t.p.hover)
        .hover_group()
        .preserve_focus_on_press(true)
        .child(glyph(icon, QUEUE_ICON).color(t.p.muted).group_color(t.p.text))
}
