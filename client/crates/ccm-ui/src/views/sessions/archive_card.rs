//! The card an archive refused for open todos opens under its row: both groups with what each todo needs, then Keep
//! workspace or Archive anyway; once nothing is open, a line for each one dealt with and Archive now. Only its rail and
//! its mark take a colour: amber while todos hold the archive back, green once none does.

use crate::WindowShell;
use rune::{El, col, el, row, text};

use super::super::board::{card_row, end, head, more, settled_row};
use super::super::parts::{glyph, hairline};
use super::super::todos::controls::{lit, neutral, primary, quiet};
use super::super::todos::row::done_mark;
use super::picker_edit::{advice, refusal};
use crate::state::State;
use crate::state::board::{Act, Board, On, RowState};
use crate::state::session_todos::row_key;
use crate::tokens::glyphs::chat::TRIANGLE_ALERT;
use crate::tokens::{ARCHIVE_ROWS, Theme, Tone, size};

/// `second` is whether the keys are on the second button.
pub(super) fn blocked(s: &State, project: &str, second: bool, t: &Theme) -> El {
    let Some(board) = s.board().filter(|b| b.workspace == project) else { return refusal("open todos", std::iter::empty(), [], t) };
    let failed = board.says.as_ref().filter(|(_, failed)| *failed);
    let failed = failed.map(|(says, _)| advice("blocked-says", says, t).font(t.font.detail).color(t.p.danger));
    let id = project.to_owned();
    if s.card_cleared() {
        let rows = board.rows.iter().filter_map(|r| {
            let lit = board.cursor.as_deref() == Some(r.id.as_str());
            Some(col().key(row_key(&r.id)).mx(-t.space.sm).child(settled_row(r, On::Card, lit, t)?))
        });
        let now = primary("project-archive-now", "Archive now", None, "Archive now", None, t)
            .on_press(move |w: &mut WindowShell| w.session_mut().archive_project(&id, false));
        let keep = quiet("project-keep", "Keep workspace", "Keep workspace", Tone::Muted, t)
            .on_press(|w: &mut WindowShell| w.session_mut().leave_inline());
        let body = [col().w_full().children(rows)].into_iter().chain(failed).chain([choices(now, lit(keep, second, t), t)]);
        return card(done_mark(t), "Ready to archive", body, Tone::Assistant, t);
    }
    let [own, claimed] = s.card_holds();
    let count = if own + claimed == 1 { "1 open todo".to_owned() } else { format!("{} open todos", own + claimed) };
    let groups = [true, false].into_iter().filter_map(|own| group(s, board, own, t));
    let keep =
        neutral("project-keep", "Keep workspace", "Keep workspace", t).on_press(|w: &mut WindowShell| w.session_mut().leave_inline());
    let force = quiet("project-force", "Archive anyway", "Archive anyway", Tone::Danger, t)
        .on_press(move |w: &mut WindowShell| w.session_mut().archive_project(&id, true));
    let foot = [choices(keep, lit(force, second, t), t), advice("blocked-force", &forced(own, claimed), t).font(t.font.detail)];
    let mark = glyph(&TRIANGLE_ALERT, size::CHECKBOX).color(t.p.warning);
    card(mark, &format!("Not archived yet: {count}"), groups.chain(failed).chain(foot), Tone::Warning, t)
}

fn choices(first: El, second: El, t: &Theme) -> El {
    row().w_full().flex_wrap().gap(t.space.sm).child(first).child(second)
}

/// What Archive anyway does to the todos still open.
fn forced(own: usize, claimed: usize) -> String {
    let many = |n: usize, what: &str| if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") };
    let kept = (own > 0).then(|| format!("keeps {} inside", many(own, "todo")));
    let released = (claimed > 0).then(|| format!("releases {}", many(claimed, "claim")));
    format!("Archive anyway {}.", kept.into_iter().chain(released).collect::<Vec<_>>().join(" and "))
}

/// The card on the picker's own surface, ruled off from the rows round it, its rail down the left in `tone`.
fn card(mark: El, title: &str, body: impl Iterator<Item = El>, tone: Tone, t: &Theme) -> El {
    let title = text(title.to_owned()).key("blocked-title").shrink().truncate().font(t.font.item_strong).color(t.p.text);
    let inside = col()
        .key("project-blocked")
        .role("alert")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .px(t.space.lg)
        .py(t.space.md)
        .gap(t.space.md)
        .child(row().w_full().gap(t.space.md - t.space.xxs).center_y().child(mark).child(title))
        .children(body);
    let rail = el().w(size::ROW_RAIL).self_stretch().fill(t.p.tone(tone));
    col().w_full().child(hairline(t)).child(row().w_full().child(rail).child(inside)).child(hairline(t))
}

fn group(s: &State, board: &Board, own: bool, t: &Theme) -> Option<El> {
    let rows: Vec<_> = board.group(own).collect();
    let open = rows.iter().filter(|r| r.state == RowState::Open).count();
    let home = s.todo_home_name(&board.workspace);
    let (says, label, act, all) = match (own, open > 1) {
        (true, false) => ("Move", "Move it out of this workspace (M)", Act::Move, format!("Move to {home}")),
        (true, true) => ("Move", "Move it out of this workspace (M)", Act::Move, format!("Move all to {home}")),
        (false, false) => ("Release", "Release the claim (C)", Act::Release, "Release".to_owned()),
        (false, true) => ("Release", "Release the claim (C)", Act::Release, "Release all".to_owned()),
    };
    let shown = if board.whole[usize::from(!own)] { rows.len() } else { rows.len().min(ARCHIVE_ROWS) };
    let listed = rows[..shown].iter().map(|r| {
        let lit = board.cursor.as_deref() == Some(r.id.as_str());
        card_row(s, r, lit, end(&r.id, says, label, act, t), t)
    });
    let hidden = (shown < rows.len()).then(|| more(own, rows.len() - shown, t));
    let head = head(own, (open > 0).then_some(all.as_str()), t);
    (!rows.is_empty()).then(|| col().w_full().gap(t.space.xxs).child(head).children(listed).children(hidden))
}
