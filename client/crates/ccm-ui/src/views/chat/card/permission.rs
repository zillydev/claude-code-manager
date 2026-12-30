//! A permission card: `Allow <Tool>?` with the tool in its colour, who asked and why, the file it touches and its input
//! as the transcript draws it (or each file it would change, where the CLI says how), then its options: Allow and Deny
//! (Deny saying the box can say what to do instead where the CLI takes words with it), or the CLI's own, an always-allow
//! carrying Agy's security warning in the warning tone.

use ccm_domain::backend::request::{Permission, PermissionKind, PermissionOption, RequestCard};
use ccm_domain::machines::request::CardState;
use rune::{El, Span, col, rich, row, text};
use serde_json::Value;

use super::{number, option_row, row_ctx, words};
use crate::chat::card::{DENY_HINT, SUBAGENT, permission_title, row_hint, two_way};

use crate::state::chat::reveal::card_option;
use crate::tokens::transcript::{LEFT_RULE, scroll_box};
use crate::tokens::typography::MEDIUM;
use crate::tokens::{Theme, radii};
use crate::transcript::cards::{Card, DiffFile, Input, LineKind, Names, asked, card as tool_card};
use crate::views::parts::hard_scrolling;
use crate::views::transcript::cards::whole_input;
use ccm_domain::appearance::SCROLL_PX;

/// The card's head and its rows.
pub(super) fn parts(root: &crate::WindowShell, card: &RequestCard, state: &CardState, perm: &Permission, t: &Theme) -> (El, Vec<El>) {
    let s = root.session();
    let p = t.p;
    let title = permission_title(perm);
    let tool = crate::transcript::cards::pretty_name(&perm.tool);
    let at = title.find(&tool).unwrap_or_default();
    let spans = vec![Span::new(0, title.len()).weight(MEDIUM), Span::new(at, at + tool.len()).color(p.tool)];
    let heading = rich(title.clone(), spans).key("card-title").shrink().wrap_anywhere().font(t.font.t.bubble).color(p.text);
    let by = card.agent.as_ref().map(|_| text(SUBAGENT).key("card-agent").font(t.font.t.meta).color(p.muted));
    let top = row().key("card-top").w_full().flex_wrap().items_end().gap(t.space.sm).child(heading).children(by);
    let line =
        |key: &str, says: &str| text(says.to_owned()).key(key).w_full().pt(t.space.xxs).wrap_anywhere().font(t.font.t.meta).color(p.muted);
    let input: Value = serde_json::from_str(&perm.input_json).unwrap_or(Value::Null);
    let cwd = s.active().and_then(|r| r.cwd.as_deref());
    let drawn = tool_card(&perm.tool, &perm.input_json, &perm.summary, None, None, &Names::default());
    let path = shown_path(&input, &drawn.input, cwd);
    let about = Some(perm.summary.as_str()).filter(|d| !d.is_empty() && *d != perm.tool && !perm.input_json.contains(*d));
    let about = about.filter(|d| path.as_deref().is_none_or(|p| !p.ends_with(d)));
    let head = col()
        .key("card-head")
        .w_full()
        .child(top)
        .children(perm.reason.as_deref().map(|r| line("card-reason", r)))
        .children(about.map(|d| line("card-about", d)));
    let options = perm.options.iter().enumerate().map(|(i, o)| option(card, state, perm, i, o, t));
    let files = asked(&input);
    let body = if files.is_empty() { body(root, &drawn, path, t) } else { changes(&files, cwd, t) };
    (head, vec![body, super::options(options, t)])
}

/// What the call would do: the path it touches, then its input as the transcript's card draws it.
fn body(root: &crate::WindowShell, call: &Card, path: Option<String>, t: &Theme) -> El {
    let drawn = match &call.input {
        Input::Diff(d) => diff(d, t),
        _ => whole_input(call, root, &row_ctx(root.session(), t)),
    };
    col().key("card-body").w_full().pt(t.space.sm).children(path.map(|p| path_line(p, t))).child(drawn)
}

/// What the call would do to each of `files`, under its path.
fn changes(files: &[DiffFile], cwd: Option<&str>, t: &Theme) -> El {
    let file = |(i, f): (usize, &DiffFile)| {
        let path = f.path.as_deref().map(|p| path_line(relative(p, cwd), t));
        col().key(format!("card-file-{i}")).w_full().children(path).child(diff(f, t))
    };
    col().key("card-body").w_full().pt(t.space.sm).children(files.iter().enumerate().map(file))
}

fn path_line(path: String, t: &Theme) -> El {
    text(path).key("card-path").w_full().pb(t.space.xs).wrap_anywhere().font(t.font.t.meta).color(t.p.muted)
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
    option_row(card_option(i), state.highlight == i, row_hint(card, state, i), Some(i), t)
        .child(number(Some(i + 1), t))
        .child(words(label, warning))
}

/// The file a call names. A bare `path` is one only over a diff, which leaves it out: any other tool's is in its input.
fn shown_path(input: &Value, drawn: &Input, cwd: Option<&str>) -> Option<String> {
    let bare = matches!(drawn, Input::Diff(_)).then_some("path");
    let keys = ["file_path", "notebook_path"].into_iter().chain(bare);
    let raw = keys.filter_map(|k| input.get(k)?.as_str()).find(|p| !p.is_empty())?;
    Some(relative(raw, cwd))
}

/// `path` as seen from the session's folder when under it.
fn relative(path: &str, cwd: Option<&str>) -> String {
    let base = cwd.map(|c| c.trim_end_matches('/'));
    base.and_then(|b| path.strip_prefix(b)?.strip_prefix('/')).unwrap_or(path).to_owned()
}
