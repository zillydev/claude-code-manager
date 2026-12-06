//! rune-kit DiffView: an Edit tool card's old/new text, or a patch, drawn from a DiffState.
use rune::{El, KeyEvent, Tx, col};
use rune_kit::Kit;
use rune_kit::diff::{DiffMode, DiffState, DiffView, FileDiff, LineRange, parse};

#[derive(Default)]
pub struct Review {
    pub diff: DiffState,
    pub selected: Option<LineRange>,
    pub visible_file: usize,
}

impl Review {
    /// An Edit/MultiEdit tool call: the two texts, three lines of context.
    pub fn from_edit(path: &str, old: &str, new: &str) -> Review {
        Review { diff: DiffState::new(vec![FileDiff::from_texts(path, old, new)]), ..Review::default() }
    }
    /// A `git diff` / `bashEditDiff` patch.
    pub fn from_patch(patch: &str) -> Review {
        Review { diff: DiffState::new(parse(patch)), ..Review::default() }
    }
}

/// DiffView scrolls itself (a `virtual_rows` list in a `grow(1.0).min_h(0.0)` viewport), so it
/// needs a definite height: give it a fixed-height parent, never a transcript row's auto height.
pub fn card(s: &Review, dark: bool, key: &str, height: f32) -> El {
    let kit = Kit::neutral(dark);
    let view = DiffView::new(|s: &Review| &s.diff, |s: &mut Review| &mut s.diff)
        .key(key)
        .on_select(|s: &mut Review, sel: Option<LineRange>, _tx: &mut Tx| s.selected = sel)
        .on_visible_file(|s: &mut Review, f: usize| s.visible_file = f)
        .build(s, &kit);
    col().w_full().h(height).child(view)
}

#[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
pub fn split(s: &mut Review) {
    s.diff.set_mode(DiffMode::Split);
}

#[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
/// Cmd-C, j/k and ]/[ reach the diff only when the app routes keys to it.
pub fn route_key(s: &mut Review, ev: &KeyEvent, tx: &mut Tx) -> bool {
    s.diff.key(ev, tx)
}

/// Inline in a transcript row (auto height, no inner scroll): the same diff as a Markdown fence.
pub fn inline(file: &FileDiff, dark: bool) -> El {
    rune_kit::Markdown::new(format!("```diff\n{}```\n", file.patch())).render(&rune_kit::MarkdownStyle::neutral(dark))
}

mod tests {
    use rune::{Cx, El, Env, Runtime};
    use rune_kit::diff::{DiffView, FileDiff};

    use super::{Review, card, inline};

    fn texts<S>(rt: &Runtime<S>) -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    }

    fn diff_view(s: &Review, cx: &mut Cx<Review>) -> El {
        rune::col().w_full().h_full().child(card(s, cx.system_dark(), "edit-diff", 300.0))
    }

    fn diff_auto(s: &Review, cx: &mut Cx<Review>) -> El {
        let kit = rune_kit::Kit::neutral(cx.system_dark());
        let view = DiffView::new(|s: &Review| &s.diff, |s: &mut Review| &mut s.diff).key("edit-diff").build(s, &kit);
        rune::col().w_full().h_full().child(rune::col().key("auto").w_full().child(view))
    }

    #[test]
    fn diff_from_texts_counts_and_draws_both_sides() {
        let review = Review::from_edit("src/lib.rs", "fn a() {}\nfn b() {}\n", "fn a() {}\nfn c() {}\n");
        let f = &review.diff.files()[0];
        assert_eq!((f.additions(), f.deletions()), (1, 1));
        let mut rt = Runtime::new(review, diff_view, (700.0, 500.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt.frame(0.0);
        let all = texts(&rt).join("|");
        assert!(all.contains("fn b() {}") && all.contains("fn c() {}"), "{all}");
        let Some((rect, _)) = rt.presented("edit-diff") else { panic!("no diff") };
        assert!((rect[3] - 300.0).abs() < 0.5, "fixed parent height: {rect:?}");
    }

    #[test]
    fn diff_in_an_auto_height_parent_collapses() {
        let review = Review::from_edit("a.txt", "one\n", "two\n");
        let mut rt = Runtime::new(review, diff_auto, (700.0, 500.0), Env::new(true, 2.0));
        rt.frame(0.0);
        rt.frame(0.0);
        let Some((rect, _)) = rt.presented("edit-diff") else { panic!("no diff") };
        assert!(rect[3] < 1.0, "grow(1.0) is a zero basis, so an auto-height parent gives it no height: {rect:?}");
    }

    #[test]
    fn diff_parses_a_patch() {
        let patch = "diff --git a/x.txt b/x.txt\n--- a/x.txt\n+++ b/x.txt\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n";
        let review = Review::from_patch(patch);
        assert_eq!(review.diff.files().len(), 1);
        assert_eq!(review.diff.files()[0].path(), "x.txt");
        assert_eq!((review.diff.files()[0].additions(), review.diff.files()[0].deletions()), (1, 1));
    }

    struct Inline(FileDiff);

    fn inline_view(s: &Inline, cx: &mut Cx<Inline>) -> El {
        rune::col().w_full().h_full().child(rune::col().key("auto").w_full().child(inline(&s.0, cx.system_dark())))
    }

    #[test]
    fn a_diff_fence_sizes_to_its_content_in_an_auto_height_row() {
        let file = FileDiff::from_texts("src/lib.rs", "fn a() {}\nfn b() {}\n", "fn a() {}\nfn c() {}\n");
        assert!(file.patch().contains("+fn c() {}"), "{}", file.patch());
        let mut rt = Runtime::new(Inline(file), inline_view, (700.0, 500.0), Env::new(true, 2.0));
        rt.frame(0.0);
        let Some((rect, _)) = rt.presented("auto") else { panic!("no row") };
        assert!(rect[3] > 40.0, "{rect:?}");
        let all = texts(&rt).join("|");
        assert!(all.contains("fn c() {}"), "{all}");
    }
}
