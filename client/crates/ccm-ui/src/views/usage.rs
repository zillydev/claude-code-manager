//! The sidebar footer's Usage button and the popover it opens above the footer while hovered: each installed provider's
//! plan and limits as `% used` bars (amber from the meter's warning, red from its critical), when each resets, where a
//! weekly limit's window stands now, and for a fetch that failed, why, with Retry (under the last known limits, if any).

use crate::WindowShell;
use ccm_domain::Provider;
use ccm_domain::usage::{ProviderUsage, Severity, UsageBucket, UsageSnapshot, UsageStatus, reset_label, weekly_pace};
use rune::{Align, El, Side, Tx, col, el, row, text};

use super::parts::{button, glyph, hairline, padded_scrolling, popover, provider_glyph, small_button};
use crate::list::time::ago;
use crate::state::State;
use crate::state::usage::Part;
use crate::tokens::glyphs::{GAUGE, REFRESH};
use crate::tokens::motion::REFRESH_SPIN;
use crate::tokens::{Theme, Tone, radii, size};

/// The footer row the popover hangs above, flush with the sidebar's edge and free to overhang a narrow one.
pub(super) const FOOTER: &str = "list-footer";
const CARD_W: f32 = 344.0;
const BAR_H: f32 = 4.0;
const TICK_W: f32 = 2.0;
const TICK_H: f32 = 10.0;

/// `Usage` with its gauge, and a dot in the worst severity once any limit reaches the warning.
pub(super) fn usage_button(s: &State, t: &Theme) -> El {
    let open = s.usage_open();
    let ink = if open { t.p.accent } else { t.p.muted };
    let dot = match s.data().usage.severity(s.shared().now_ms()) {
        Severity::Normal => None,
        Severity::Warning => Some((t.p.warning, "A limit is nearly used")),
        Severity::Critical => Some((t.p.danger, "A limit is almost used up")),
    };
    let label = dot.map_or_else(|| "Usage and limits".to_owned(), |(_, says)| format!("Usage and limits: {says}"));
    let pill = row()
        .key("usage-button")
        .label(label)
        .px(t.space.xs)
        .py(t.space.xxs)
        .gap(t.space.xs)
        .center_y()
        .radius(radii::CONTROL)
        .border(size::BORDER, if open { t.p.accent } else { t.p.clear })
        .hover_group()
        .hover_border(t.p.accent)
        .on_hover_change(|s: &mut WindowShell, inside: bool, tx: &mut Tx| s.session_mut().usage_hovered(Part::Button, inside, tx))
        .child(glyph(&GAUGE, size::TOOL_ICON).color(ink).group_color(t.p.accent))
        .child(text("Usage").font(t.font.control).color(ink).group_color(t.p.accent));
    let pill = match dot {
        Some((color, _)) => pill.child(el().key("usage-dot").size(size::ROW_DOT, size::ROW_DOT).radius(radii::PILL).fill(color)),
        None => pill,
    };
    button(pill)
}

/// The popover while it is open.
pub(super) fn usage_popover(s: &State, t: &Theme) -> Option<El> {
    if !s.usage_open() {
        return None;
    }
    let board = &s.data().usage;
    let now = s.shared().now_ms();
    let zone = |at_ms: i64| s.shared().backend().utc_offset_min(at_ms);
    let mut body = col().key("usage-providers").w_full().px(t.space.lg).pb(t.space.md);
    let takes = s.data().takes_usage();
    let mut shown = board.shown().filter(|_| takes).peekable();
    if !takes {
        // An idle daemon of another build is replaced when the app next attaches; a busy one keeps running.
        let says = "This Mac's ccm daemon predates usage limits. The updated one takes over once no session is running.";
        body = body.pt(t.space.md).child(text(says).key("usage-update-pending").wrap().font(t.font.control).color(t.p.muted));
    } else if shown.peek().is_none() {
        let says =
            if board.refreshing() || board.stale(now).len() == Provider::ALL.len() { "Loading…" } else { "No provider CLI is installed" };
        body = body.pt(t.space.md).child(text(says).key("usage-empty").font(t.font.control).color(t.p.muted));
    }
    for (at, (provider, usage)) in shown.enumerate() {
        if at > 0 {
            body = body.child(hairline(t));
        }
        body = body.child(section(provider, usage, now, &zone, t));
    }
    let updated = board.updated_at().map(|at| match ago(now, at).as_str() {
        "now" => "Updated just now".to_owned(),
        span => format!("Updated {span} ago"),
    });
    let refreshing = takes && board.refreshing();
    // Distinct keys drop the rotation loop track at once when a fetch ends instead of cooling it for 180 ms.
    let refresh_icon = if refreshing {
        glyph(&REFRESH, size::TOOL_ICON).key("usage-refresh-spinning").color(t.p.accent).looping(REFRESH_SPIN)
    } else {
        glyph(&REFRESH, size::TOOL_ICON).key("usage-refresh-icon").color(t.p.muted)
    };
    let refresh = button(
        row()
            .key("usage-refresh")
            .label(if refreshing { "Refreshing usage" } else { "Refresh usage" })
            .size(size::TOOL, size::TOOL)
            .center()
            .radius(radii::CONTROL)
            .hover_fill(t.p.hover),
    )
    .on_press(|s: &mut WindowShell| s.session_mut().refresh_usage(None))
    .child(refresh_icon);
    let header = row()
        .key("usage-header")
        .w_full()
        .pl(t.space.lg)
        .pr(t.space.sm)
        .py(t.space.sm)
        .gap(t.space.sm)
        .center_y()
        .child(text("Usage & limits").font(t.font.dialog_title).color(t.p.text))
        .child(text("% used").key("usage-unit").font(t.font.caption).color(t.p.muted))
        .child(el().grow(size::FILL))
        .children(updated.map(|says| text(says).key("usage-updated").shrink().truncate().font(t.font.caption).color(t.p.muted)))
        .child(refresh);
    let card = col()
        .key("usage-popover")
        .role("dialog")
        .label("Usage and limits")
        .w(CARD_W)
        .anchored_fit(FOOTER, Side::Top, Align::Start, size::MENU_GAP)
        .on_hover_change(|s: &mut WindowShell, inside: bool, tx: &mut Tx| s.session_mut().usage_hovered(Part::Card, inside, tx))
        .child(header)
        .child(hairline(t))
        // A window too short for every limit scrolls them under the header rather than cutting rows off.
        .child(padded_scrolling(body.shrink().min_h(size::ZERO), t));
    Some(popover(card, t).padding(size::ZERO))
}

/// One provider: its mark, name and plan (or error state), then its limits or why there are none.
fn section(provider: Provider, usage: &ProviderUsage, now: i64, zone: &dyn Fn(i64) -> i32, t: &Theme) -> El {
    let key = provider.as_str();
    let (side, tone) = match usage.status() {
        UsageStatus::Ready(limits) | UsageStatus::Outdated(limits, _) => (limits.plan.clone().unwrap_or_default(), Tone::Muted),
        UsageStatus::Error(_) => ("Unavailable".to_owned(), Tone::Danger),
        UsageStatus::Loading | UsageStatus::Idle => (String::new(), Tone::Muted),
    };
    let head = row()
        .key("usage-head")
        .w_full()
        .gap(t.space.sm)
        .center_y()
        .child(provider_glyph(provider, size::TOOL_ICON, Tone::Text, t))
        .child(text(provider.who()).font(t.font.control_strong).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(text(side).key("usage-state").font(t.font.caption).color(t.p.tone(tone)));
    let section = col().key(format!("usage-{key}")).w_full().pt(t.space.md).pb(t.space.sm).gap(t.space.sm).child(head);
    let bars = |limits: &UsageSnapshot| {
        limits.buckets.iter().map(|b| bucket(b, limits.meter.severity(b.used_percent), now, zone, t)).collect::<Vec<_>>()
    };
    let failed = |says: String| {
        let retry = small_button("usage-retry", "Retry", &format!("Fetch {}'s usage again", provider.who()), t)
            .on_press(move |s: &mut WindowShell| s.session_mut().refresh_usage(Some(provider)));
        let says = text(says).key("usage-error").grow(size::FILL).min_w(size::ZERO).wrap().max_lines(2);
        row().w_full().gap(t.space.sm).center_y().child(says.font(t.font.control).color(t.p.muted)).child(retry)
    };
    match usage.status() {
        UsageStatus::Ready(limits) => section.children(bars(limits)),
        UsageStatus::Outdated(limits, why) => {
            let age = usage.fetched_at_ms.map(|at| match ago(now, at).as_str() {
                "now" => "From just now · ".to_owned(),
                span => format!("From {span} ago · "),
            });
            section.children(bars(limits)).child(failed(format!("{}{why}", age.unwrap_or_default())))
        }
        UsageStatus::Error(why) => section.child(failed(why.to_owned())),
        UsageStatus::Loading | UsageStatus::Idle => {
            section.child(text("Loading…").key("usage-loading").font(t.font.control).color(t.p.muted))
        }
    }
}

/// A limit's name and `% used`, its bar, and when it resets; a weekly one also marks where its window stands now.
fn bucket(b: &UsageBucket, severity: Severity, now: i64, zone: &dyn Fn(i64) -> i32, t: &Theme) -> El {
    let (fill, figure) = match severity {
        Severity::Normal => (t.p.accent, t.p.text),
        Severity::Warning => (t.p.warning, t.p.warning),
        Severity::Critical => (t.p.danger, t.p.danger),
    };
    let used = f32::from(b.used_percent);
    let pace = weekly_pace(b, now);
    let bar = row()
        .key("usage-bar")
        .label(format!("{}% used", b.used_percent))
        .w_full()
        .h(BAR_H)
        .radius(radii::PILL)
        .fill(t.p.border)
        .clip_rounded(radii::PILL)
        .child(el().key("usage-fill").h_full().grow(used).min_w(size::ZERO).radius(radii::PILL).fill(fill))
        .child(el().h_full().grow(100.0 - used).min_w(size::ZERO));
    let bar = match pace {
        None => bar,
        // Spacers around the tick keep it inside the bar at 0% and 100%: its left edge sits at `fraction` of the rest.
        Some(p) => row().w_full().h(TICK_H).center_y().child(bar).child(
            row()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .child(el().grow(p.fraction).min_w(size::ZERO))
                .child(el().key("usage-pace-tick").size(TICK_W, TICK_H).radius(radii::PILL).fill(t.p.text))
                .child(el().grow(1.0 - p.fraction).min_w(size::ZERO)),
        ),
    };
    let line = row()
        .w_full()
        .gap(t.space.sm)
        .center_y()
        .child(text(b.label.clone()).key("usage-label").shrink().truncate().font(t.font.control).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(text(format!("{}%", b.used_percent)).key("usage-percent").font(t.font.control_bold).color(figure));
    let resets = text(reset_label(b, now, zone)).key("usage-reset").font(t.font.caption).color(t.p.muted);
    let now_at = pace.map(|p| text(p.label()).key("usage-pace").font(t.font.caption).color(t.p.muted));
    col()
        .key(format!("usage-bucket-{}", b.id))
        .w_full()
        .gap(t.space.xs)
        .child(line)
        .child(bar)
        .child(row().w_full().gap(t.space.sm).children(now_at).child(el().grow(size::FILL)).child(resets))
}
