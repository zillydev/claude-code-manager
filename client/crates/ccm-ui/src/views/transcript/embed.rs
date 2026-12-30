//! What a row builder asks of the state it draws in, so the builders stay pure of the window's `State`: the
//! `DiffView` of each diff a card holds (it reads and writes its `DiffState` through that state) and the hover actions
//! on a prompt's or a reply's head. The window's state draws both; Copy as image's draws its own diffs and no actions.

use crate::WindowShell;
use rune::El;
use rune_kit::diff::{DiffLabel, DiffState, DiffView, FoldRow};

use super::actions;
use super::ctx::RowCtx;

use crate::state::transcript::Row;
use crate::tokens::bars;
use crate::tokens::markdown::{diff_kit, syntax};
use crate::transcript::cards::unchanged_lines;

pub trait Embed {
    /// The diff kept under `key`, `head` its file header.
    fn diff(&self, key: &str, head: El, cx: &RowCtx) -> El;
    /// The actions row `row`'s head shows while hovered; none where nothing hovers.
    fn actions(&self, row: &Row, cx: &RowCtx) -> Option<El>;
}

impl Embed for WindowShell {
    fn diff(&self, key: &str, head: El, cx: &RowCtx) -> El {
        let (get, put) = (key.to_owned(), key.to_owned());
        let id = self.session().transcript_view().diff_id(key);
        diff_view(
            self,
            key,
            id,
            head,
            move |s: &WindowShell| s.session().transcript_view().diff(&get),
            move |s: &mut WindowShell| s.session_mut().transcript_diff_mut(&put),
            cx,
        )
    }

    fn actions(&self, row: &Row, cx: &RowCtx) -> Option<El> {
        actions::actions(self.session(), row, cx)
    }
}

/// A `DiffView` of the state `s` holds under `key` (`get` and `put` reach it), its rows memoised under `id`, which
/// is unique among the diffs `s` draws.
pub fn diff_view<S: 'static>(
    s: &S,
    key: &str,
    id: u64,
    head: El,
    get: impl Fn(&S) -> &DiffState + 'static,
    put: impl Fn(&mut S) -> &mut DiffState + 'static,
    cx: &RowCtx,
) -> El {
    let t = cx.t;
    DiffView::new(get, put)
        .key(key)
        // A label's text joins every memoised row's version, the one way in for the state's id: a mode-only change
        // never draws here (a card's patch holds no modes), so its label can carry it.
        .labels(move |l| match l {
            DiffLabel::ModeChanged => Some(format!("File mode changed ({id})")),
            DiffLabel::UnmodifiedLines(n) => Some(unchanged_lines(n.into())),
            _ => None,
        })
        .code_font(t.font.t.mono_body)
        // Folded lines as a count in the interface face at the code's size, with no hunk header.
        .fold_row(FoldRow::LineInfo)
        .syntax_theme(syntax(&t))
        .file_header(move |_: &S, f, _| if f == 0 { head.clone() } else { rune::el() })
        .scroll_bar_styled(bars::diff(&t))
        .build(s, &diff_kit(&t))
}
