//! The turns between prompts and replies: a `system:` line, an API error, `⎿ Stopped by you`, a compaction divider
//! and its summary, a background task's end, a message from a peer, and the fork rows under a message.

use crate::WindowShell;
use ccm_domain::appearance::{SCROLL_PX, line_count};
use ccm_domain::backend::transcript::PeerKind;
use rune::{El, Icon, Span, col, el, rich, row, text};

use super::body::{Sized, chevron, chip, cut, label, rule, says, selectable, sized, slot, terminal, tool_box};
use super::ctx::RowCtx;
use super::marks::{paint, paint_part};
use super::prose::plain;
use super::user::outcome;
use crate::state::transcript::{FoldKey, ForkChip, OriginSays, Part, Row, TurnRow};
use crate::tokens::glyphs::{FORK, FORKED_FROM};
use crate::tokens::ink::{ChipTone, Ground};
use crate::tokens::transcript::{CHIP_MAX_W, LEFT_RULE, TOP_BOTTOM_RULE};
use crate::tokens::{Tone, opacity, radii, size};
use crate::transcript::find::{Field, SegId};
use crate::transcript::{peer_opens, task_report};
use crate::views::parts::{button, glyph};

/// `12:00 PM system: text` in the system tone, softened: one run of text, the time small on its baseline.
pub fn system(tr: &TurnRow, text_: &str, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let all = format!("{} system: {}", tr.time, text_.trim());
    let time = Span::new(0, tr.time.len()).size(f.meta.size);
    let said = all.len() - text_.trim().len();
    let line = rich(all, vec![time]).key("text").font(f.bubble).color(p.warning).wrap_anywhere();
    let line = selectable(paint(line, tr.found(SegId::new(None, Field::System)), said, cx), cx);
    row().key("system").w_full().opacity(opacity::SYSTEM).child(line.grow(size::FILL).min_w(size::ZERO))
}

/// `time ⚠ text` in the error colour, flush left, the small time on the text's first baseline.
pub fn api_error(tr: &TurnRow, text_: &str, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    row()
        .key("api-error")
        .w_full()
        .gap(cx.c.head_gap)
        .items_baseline()
        .child(label(&tr.time, "time", f.meta).color(p.muted))
        .child(label("⚠", "warning-mark", f.bubble).color(p.danger))
        .child(says(text_.trim(), f.bubble, cx).key("text").color(p.danger).grow(size::FILL).min_w(size::ZERO))
}

pub fn interrupted(cx: &RowCtx) -> El {
    outcome(label("Stopped by you", "text", cx.t.font.t.bubble).color(cx.t.p.muted), cx)
}

/// `── Conversation compacted · N messages above ──`, and the summary Claude kept under it when the mode shows it.
pub fn compaction(row_: &Row, tr: &TurnRow, before: u32, summary: Option<&str>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font, cx.t.p);
    let says_ = format!("Conversation compacted · {before} messages above");
    let divider = row()
        .key("divider")
        .w_full()
        .gap(cx.t.space.md)
        .center_y()
        .child(rule().fill(p.border))
        .child(label(says_, "text", f.caption).color(p.muted))
        .child(rule().fill(p.border));
    let shown = summary.map(str::trim).filter(|s| !s.is_empty() && tr.is_open(None, Part::Body));
    let Some(summary) = shown else { return col().w_full().child(divider) };
    let mode = cx.mode.compaction_summary;
    let found = tr.found(SegId::new(None, Field::Summary));
    let body = |limit| paint(says(cut(summary, limit), f.t.meta.italic(), cx).key("summary-text").color(p.muted).w_full(), found, 0, cx);
    let s = Sized {
        key: "summary-body",
        lines: line_count(summary),
        height: mode.height,
        scroll_px: SCROLL_PX.compaction_summary,
        lifted: tr.is_lifted(None, Part::Body),
        lift: FoldKey::new(&row_.id, None, Part::Body),
        ground: Ground::Bg,
        line_h: f.t.meta.line_height,
        below: size::ZERO,
        rule: size::ZERO,
    };
    let boxed = col()
        .key("summary")
        .w_full()
        .py(cx.t.space.sm)
        .gap(cx.c.head)
        .border_sides(TOP_BOTTOM_RULE, p.border)
        .child(label("── compaction summary ──", "summary-label", f.t.meta.italic()).color(p.muted))
        .child(sized(s, body, cx));
    col().w_full().gap(cx.c.divider).child(divider).child(boxed)
}

/// A background task's end: `▸ [status] summary`, opening to its result.
pub fn task(row_: &Row, tr: &TurnRow, text_: &str, status: Option<&str>, summary: Option<&str>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let open = tr.is_open(None, Part::Body);
    let result = text_.trim();
    let status = status.filter(|s| !s.is_empty()).unwrap_or("task");
    let key = FoldKey::new(&row_.id, None, Part::Body);
    let toggle = key.clone();
    let head =
        button(row().key("task-head").label("Task notification").w_full().px(cx.c.row_x).py(cx.c.row_y).center_y().radius(radii::CONTROL))
            .hover_fill(p.hover)
            .on_press(move |s: &mut WindowShell| s.session_mut().set_fold(toggle.clone(), !open))
            .child(chevron(open, Tone::Muted, cx))
            .child(chip("status", status.replace('_', " "), p.status_pair(ChipTone::of(status)), cx).mr(cx.t.space.sm))
            .child(paint(
                terminal(summary.unwrap_or_default(), f.bubble, Tone::Muted, cx)
                    .key("summary")
                    .truncate()
                    .grow(size::FILL)
                    .min_w(size::ZERO),
                tr.found(SegId::new(None, Field::TaskSummary)),
                0,
                cx,
            ));
    if !open || result.is_empty() {
        return col().w_full().child(head);
    }
    let report = task_report(summary);
    let body = |limit| -> El {
        let s = &*cut(result, limit);
        let found = tr.found(SegId::new(None, Field::TaskResult));
        if report {
            plain("report", s, &cx.md.prose_box, cx.c.report_inset(), found, cx)
        } else {
            let says = terminal(s, f.mono_body, Tone::Muted, cx).key("result").wrap_anywhere();
            selectable(paint(says, found, 0, cx), cx).w_full()
        }
    };
    let part = cx.mode.task_notifications;
    let s = Sized {
        key: "task-body",
        lines: line_count(result),
        height: part.height,
        scroll_px: SCROLL_PX.task_notifications,
        lifted: tr.is_lifted(None, Part::Body),
        lift: key,
        ground: Ground::ToolBody,
        line_h: if report { f.prose_box.line_height } else { f.mono_body.line_height },
        below: size::ZERO,
        rule: size::ZERO,
    };
    let boxed = tool_box("box", sized(s, body, cx), cx).border_sides(LEFT_RULE, p.border);
    col().w_full().child(head).child(col().w_full().pl(cx.c.indent).child(boxed))
}

/// A message from a teammate, subagent or session: `▸ ← sender  kind  preview  time`, opening to the whole message.
pub fn peer(row_: &Row, tr: &TurnRow, msg: Peer<'_>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let body = msg.text.trim();
    let long = peer_opens(body);
    let open = long && tr.is_open(None, Part::Body);
    let pair = p.peer_pair(msg.kind == PeerKind::Session, msg.color);
    let kind = match (msg.kind, msg.tag) {
        (PeerKind::Teammate, Some(tag)) => format!("teammate · {tag}"),
        (PeerKind::Teammate, None) => "teammate".to_owned(),
        (PeerKind::Subagent, _) => "subagent".to_owned(),
        (PeerKind::Session, _) => "session".to_owned(),
    };
    let preview = body.lines().next().unwrap_or_default();
    let body_found = tr.found(SegId::new(None, Field::PeerBody));
    let mut head = row()
        .key("peer-head")
        .w_full()
        .gap(cx.c.head_gap)
        .px(cx.c.row_x)
        .py(cx.c.row_y)
        .center_y()
        .radius(radii::CONTROL)
        .child(if long { chevron(open, Tone::Muted, cx) } else { slot(cx) })
        .child(paint(
            chip("sender", format!("← {}", msg.from), pair, cx).max_w(CHIP_MAX_W),
            tr.found(SegId::new(None, Field::PeerFrom)),
            0,
            cx,
        ))
        .child(label(kind, "kind", f.meta).color(p.muted));
    if !open {
        let says_ = says(preview, f.bubble, cx).key("preview").color(p.text).truncate().grow(size::FILL).min_w(size::ZERO);
        // A long message's preview is its body's first source line, whose bytes are the search's own unless a table's
        // cell breaks moved them; a short one's is its whole text.
        head = head.child(match long {
            true if preview.contains('|') => says_,
            true => paint_part(says_, body_found, 0..preview.len(), cx),
            false => paint(says_, body_found, 0, cx),
        });
    } else {
        head = head.child(el().grow(size::FILL));
    }
    head = head.child(label(&tr.time, "time", f.tabular).color(p.muted).pl(cx.t.space.sm));
    if long {
        let toggle = FoldKey::new(&row_.id, None, Part::Body);
        head = button(head.label(if open { "Hide the message" } else { "Show the whole message" }))
            .hover_fill(p.hover)
            .on_press(move |s: &mut WindowShell| s.session_mut().set_fold(toggle.clone(), !open));
    }
    if !open {
        return col().w_full().child(head);
    }
    let rule_ = pair.edge;
    let text_ = col()
        .key("peer-body")
        .w_full()
        .ml(cx.c.indent + cx.c.row_x)
        .mr(cx.c.row_x)
        .px(cx.c.bubble_x)
        .py(cx.c.row_y)
        .border_sides(LEFT_RULE, rule_)
        .child(plain("text", body, &cx.md.prose, cx.c.peer_inset(), body_found, cx));
    col().w_full().child(head).child(text_)
}

/// A peer message's parts.
pub struct Peer<'a> {
    pub kind: PeerKind,
    pub from: &'a str,
    pub color: Option<&'a str>,
    pub tag: Option<&'a str>,
    pub text: &'a str,
}

/// `── ⑂ N FORKED FROM HERE [chip…] ──`.
pub fn forks(chips: &[ForkChip], cx: &RowCtx) -> El {
    let marks = chips.iter().map(|c| marker_chip(&c.session, &c.label, cx));
    marker(&FORK, format!("{} forked from here", chips.len()), marks.collect(), cx)
}

/// `── ⮌ FORKED FROM HERE · ABOVE IS COPIED FROM [parent] ──` (`ABOVE IS FROM` where the turns are read from the
/// parent's file), or heading a fork whose parent's file is gone `── ⮌ FORKED FROM [parent] · EARLIER TURNS ARE NOT ON
/// DISK ──`: a chip opening a `listed` parent, else its label as text.
pub fn origin(parent: &ccm_domain::SessionId, says_: &str, listed: bool, says: OriginSays, cx: &RowCtx) -> El {
    let chip_ =
        if listed { marker_chip(parent, says_, cx) } else { label(says_.to_owned(), "parent", cx.t.font.mono_control).color(cx.t.p.muted) };
    let (lead, rest) = match says {
        OriginSays::Copied => ("forked from here · above is copied from", None),
        OriginSays::FromParent => ("forked from here · above is from", None),
        OriginSays::NotOnDisk => ("forked from", Some("· earlier turns are not on disk")),
    };
    let rest = rest.map(|r| label(r.to_uppercase(), "rest", cx.t.font.t.caption_caps).color(cx.t.p.muted));
    marker(&FORKED_FROM, lead.to_owned(), std::iter::once(chip_).chain(rest).collect(), cx)
}

/// The marker's glyph is drawn, as the fonts lack ⑂ and ⮌.
fn marker(mark: &'static Icon, says_: String, chips: Vec<El>, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let centre = row()
        .key("marker")
        .gap(cx.c.head_gap)
        .center_y()
        .flex_wrap()
        .shrink()
        .child(glyph(mark, size::META_ICON).key("mark").color(p.muted))
        .child(label(says_.to_uppercase(), "text", cx.t.font.t.caption_caps).color(p.muted))
        .children(chips);
    row().key("fork-marker").w_full().gap(cx.t.space.md).center_y().child(rule().fill(p.border)).child(centre).child(rule().fill(p.border))
}

fn marker_chip(session: &ccm_domain::SessionId, says_: &str, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let id = session.clone();
    button(row().key(format!("open:{session}")).label(format!("Open {says_}")).px(cx.c.chip_x).py(cx.t.space.xxs).radius(radii::CONTROL))
        .border(size::BORDER, p.border)
        .hover_border(p.accent)
        .max_w(CHIP_MAX_W)
        .shrink()
        .on_press(move |s: &mut WindowShell| s.session_mut().select(&id))
        .child(text(says_.to_owned()).font(cx.t.font.caption).color(p.muted).truncate())
}
