//! A permission card (`PermissionCard.tsx`): `Allow <Tool>?` with the tool in its colour, who asked and why, the file
//! it touches and its input as the transcript draws it, then its options: Claude's Allow and Deny (Deny saying the box
//! can say what to do instead, as only Claude's deny carries words), or Codex's and Agy's own, an always-allow carrying
//! Agy's security warning in the warning tone.

use ccm_domain::backend::request::{Permission, PermissionKind, PermissionOption, RequestCard};
use ccm_domain::machines::request::CardState;
use rune::{El, Span, col, rich, row, text};
use serde_json::Value;

use super::{number, option_row, row_ctx};
use crate::chat::card::{DENY_HINT, SUBAGENT, permission_title, row_hint, two_way};
use crate::state::State;
use crate::state::chat::reveal::card_option;
use crate::tokens::transcript::{LEFT_RULE, scroll_box};
use crate::tokens::typography::MEDIUM;
use crate::tokens::{Theme, radii, size};
use crate::transcript::cards::{DiffFile, Input, LineKind, Names, card as tool_card};
use crate::views::parts::hard_scrolling;
use crate::views::transcript::cards::whole_input;
use ccm_domain::appearance::SCROLL_PX;

/// The card's head and its rows.
pub(super) fn parts(s: &State, card: &RequestCard, state: &CardState, perm: &Permission, t: &Theme) -> (El, Vec<El>) {
    let p = t.p;
    let title = permission_title(perm);
    let tool = crate::transcript::cards::pretty_name(&perm.tool);
    let at = title.find(&tool).unwrap_or_default();
    let spans = vec![Span::new(0, title.len()).weight(MEDIUM), Span::new(at, at + tool.len()).color(p.tool)];
    let heading = rich(title.clone(), spans).key("card-title").shrink().wrap_anywhere().font(t.font.t.bubble).color(p.text);
    let asked = card.agent.as_ref().map(|_| text(SUBAGENT).key("card-agent").font(t.font.t.meta).color(p.muted));
    let top = row().key("card-top").w_full().flex_wrap().items_end().gap(t.space.sm).child(heading).children(asked);
    let line =
        |key: &str, says: &str| text(says.to_owned()).key(key).w_full().pt(t.space.xxs).wrap_anywhere().font(t.font.t.meta).color(p.muted);
    let input: Value = serde_json::from_str(&perm.input_json).unwrap_or(Value::Null);
    let path = shown_path(&perm.tool, &input, s.active().and_then(|r| r.cwd.as_deref()));
    let about = Some(perm.summary.as_str()).filter(|d| !d.is_empty() && *d != perm.tool && !perm.input_json.contains(*d));
    let about = about.filter(|d| path.as_deref().is_none_or(|p| !p.ends_with(d)));
    let head = col()
        .key("card-head")
        .w_full()
        .child(top)
        .children(perm.reason.as_deref().map(|r| line("card-reason", r)))
        .children(about.map(|d| line("card-about", d)));
    let options = perm.options.iter().enumerate().map(|(i, o)| option(card, state, perm, i, o, t));
    (head, vec![body(s, perm, path, t), super::options(options, t)])
}

/// What the call would do: the path it touches, then its input as the transcript's card draws it.
fn body(s: &State, perm: &Permission, path: Option<String>, t: &Theme) -> El {
    let shown = tool_card(&perm.tool, &perm.input_json, &perm.summary, None, &Names::default());
    let drawn = match &shown.input {
        Input::Diff(d) => diff(d, t),
        _ => whole_input(&shown, s, &row_ctx(s, t)),
    };
    let path = path.map(|p| text(p).key("card-path").w_full().pb(t.space.xs).wrap_anywhere().font(t.font.t.meta).color(t.p.muted));
    col().key("card-body").w_full().pt(t.space.sm).children(path).child(drawn)
}

/// An edit's lines in its ruled box, added and removed in the diff's hues: the card is not the transcript's, so it
/// keeps no `DiffView` state of its own.
fn diff(d: &DiffFile, t: &Theme) -> El {
    let p = t.p;
    let mut all = String::new();
    let mut spans = Vec::new();
    for line in &d.hunks.lines {
        let (mark, ink) = match line.kind {
            LineKind::Added => ("+ ", p.assistant),
            LineKind::Removed => ("- ", p.danger),
            LineKind::Context => ("  ", p.text),
        };
        let start = all.len();
        all.push_str(mark);
        all.push_str(&line.text);
        spans.push(Span::new(start, all.len()).color(ink));
        all.push('\n');
    }
    let lines = rich(all.trim_end().to_owned(), spans).key("card-diff").w_full().wrap_anywhere().font(t.font.t.mono_body).color(p.text);
    let ruled = col().key("input-box").w_full().px(t.space.md).py(t.space.sm).radius(radii::CONTROL).fill(p.tool_body);
    let ruled = ruled.border_sides(LEFT_RULE, p.tool).child(lines);
    // A long edit scrolls in its own box, as the transcript's diffs do, never growing the card past it.
    let viewport = col().key("card-diff-box").w_full().max_h(scroll_box(SCROLL_PX.diffs)).child(ruled);
    hard_scrolling(viewport, t).w_full().mb(t.space.xs)
}

fn option(card: &RequestCard, state: &CardState, perm: &Permission, i: usize, o: &PermissionOption, t: &Theme) -> El {
    let p = t.p;
    let label = match (two_way(perm) && card.source.supports_deny_reason(), o.kind) {
        (true, PermissionKind::RejectOnce | PermissionKind::RejectAlways) => format!("{}{DENY_HINT}", o.label),
        _ => o.label.clone(),
    };
    let label = rich(label, vec![Span::new(0, o.label.len()).color(p.text)]);
    let label = label.key("label").w_full().wrap_anywhere().font(t.font.t.bubble).color(p.muted);
    let warning = o.warning.as_ref().filter(|_| o.kind == PermissionKind::AllowAlways).map(|w| {
        let title = w.title.clone().unwrap_or_default();
        let all = [w.title.as_deref(), w.message.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let says = rich(all, vec![Span::new(0, title.len()).weight(MEDIUM)]);
        says.key("card-warning").w_full().pt(t.space.xxs).wrap_anywhere().font(t.font.t.meta).color(p.warning)
    });
    let words = col().key("words").shrink().min_w(size::ZERO).child(label).children(warning);
    option_row(card_option(i), state.highlight == i, row_hint(card, state, i), Some(i), t).child(number(Some(i + 1), t)).child(words)
}

/// A file tool's path, relative to the session's folder when under it (`shownPath`); Codex's patch names its file `path`.
fn shown_path(tool: &str, input: &Value, cwd: Option<&str>) -> Option<String> {
    let keys: &[&str] = if tool == "apply_patch" { &["path"] } else { &["file_path", "notebook_path"] };
    let raw = keys.iter().filter_map(|k| input.get(*k)?.as_str()).find(|p| !p.is_empty())?;
    let base = cwd.map(|c| c.trim_end_matches('/'));
    let inside = base.and_then(|b| raw.strip_prefix(b)?.strip_prefix('/'));
    Some(inside.unwrap_or(raw).to_owned())
}
