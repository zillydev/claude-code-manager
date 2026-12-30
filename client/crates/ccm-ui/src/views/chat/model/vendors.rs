//! The model panel's list by vendor, each under a header that stays at the top while its rows scroll, and the search line
//! over it. The lit row says its id, as does one that only its id explains.

use rune::{Cursor, Cx, El, Span, TextHighlight, Tx, col, el, row, text};

use super::{ModelRow, line};
use crate::WindowShell;
use crate::chat::model::search::{found_by_id, hits};
use crate::chat::model::vendors::{Group, Heights, groups};
use crate::chat::model::{Menu, SEARCH_HINT, clears_line, found_label, no_match_line};
use crate::tokens::chat::{CARD_ICON, DOCK_MENU_ROW_H, SEARCH_CARET_GAP, SEARCH_CARET_W};
use crate::tokens::glyphs::FIND;
use crate::tokens::transcript::BOTTOM_RULE;
use crate::tokens::{Theme, size};
use crate::views::parts::{glyph, padded_scrolling};

/// What is typed, `composing` in an input method after it, and how many models it leaves; the caret is drawn, as the box
/// keeps the focus.
pub(super) fn search_line(menu: &Menu, composing: &str, found: usize, all: usize, t: &Theme) -> El {
    let p = t.p;
    let caret = el().key("caret").w(SEARCH_CARET_W).h(t.search_caret_h()).fill(p.accent);
    let selected = menu.marked && composing.is_empty();
    let query = if selected { &menu.query } else { menu.kept() };
    let marked = selected.then(|| TextHighlight::new(0..query.len(), p.composer_selection).radius(size::ZERO));
    let written = format!("{query}{composing}");
    let empty = written.is_empty();
    let unsettled = Span::new(query.len(), written.len()).underline(p.text);
    let typed = text(written).spans(vec![unsettled]).text_highlights(marked).key("query").shrink().truncate();
    let typed = typed.font(t.font.detail).color(p.text);
    let hint = text(SEARCH_HINT).key("hint").shrink().truncate().font(t.font.detail).color(p.dim);
    let says = row().grow(size::FILL).min_w(size::ZERO).gap(SEARCH_CARET_GAP).center_y();
    let says = match (empty, selected) {
        (true, _) => says.child(caret).child(hint),
        (false, true) => says.child(typed),
        (false, false) => says.child(typed).child(caret),
    };
    let line = row()
        .key("model-search")
        .role("searchbox")
        .label(SEARCH_HINT)
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .px(t.space.md)
        .gap(t.space.sm)
        .center_y()
        .border_sides(BOTTOM_RULE, p.border)
        .child(glyph(&FIND, CARD_ICON).color(p.muted));
    let count = menu.narrows().then(|| text(found_label(found, all)).key("found").font(t.font.t.meta).color(p.muted));
    line.child(says).children(count)
}

/// The panel's rows as a list by vendor.
pub(super) struct List<'a> {
    pub rows: &'a [ModelRow],
    /// Those the search leaves.
    pub listed: &'a [usize],
    pub query: &'a str,
    pub lit: Option<usize>,
    pub ticked: Option<usize>,
    pub heights: Heights,
    /// Whether there is room for ids.
    pub ids: bool,
}

impl List<'_> {
    pub fn view(&self, cx: &Cx<WindowShell>, t: &Theme) -> El {
        // Each search is a list of its own, and so is the CLI's once it grew or shrank, so it opens on its lit row.
        let key = format!("model-rows:{}:{}", self.rows.len(), self.query);
        let groups = groups(self.rows, self.listed);
        let heights = self.heights;
        let tail = cx.layout(&key).map_or(size::ZERO, |[_, _, _, h]| heights.tail(&groups, h));
        let body = col()
            .key(key)
            .w_full()
            .on_layout_tx(move |s: &mut WindowShell, [_, _, _, h], tx: &mut Tx| s.session().model_list_laid(h, heights, tx));
        let body = if groups.is_empty() {
            body.child(self.none(t))
        } else {
            // An element, as padding under the last child is no part of what scrolls.
            body.children(groups.iter().map(|g| self.group(g, t))).child(el().key("tail").w_full().h(tail))
        };
        padded_scrolling(body, t).w_full().shrink().min_h(size::ZERO)
    }

    fn group(&self, group: &Group, t: &Theme) -> El {
        let rows = group.rows.iter().filter_map(|at| Some(self.row(*at, self.rows.get(*at)?, t)));
        let vendor = group.vendor.as_deref().map(|vendor| self.header(vendor, group.rows.len(), t));
        col().key(format!("vendor:{}", group.vendor.as_deref().unwrap_or_default())).w_full().children(vendor).children(rows)
    }

    fn header(&self, vendor: &str, count: usize, t: &Theme) -> El {
        let p = t.p;
        row()
            .key("vendor")
            .w_full()
            .h(self.heights.vendor)
            .px(t.space.md)
            .gap(t.space.sm)
            .center_y()
            .fill(p.raised)
            .sticky_top(size::ZERO)
            .cursor(Cursor::Default)
            .on_background_press(|w: &mut WindowShell| w.session_mut().keep_model_menu())
            .child(self.said(vendor, t).key("name").font(t.font.control_bold).color(p.muted))
            .child(text(count.to_string()).key("count").font(t.font.caption).color(p.dim))
    }

    fn row(&self, at: usize, r: &ModelRow, t: &Theme) -> El {
        let p = t.p;
        let lit = self.lit == Some(at);
        let about =
            r.description.clone().map(|says| text(says).key("about").shrink().truncate().font(t.font.detail).color(p.muted_on(lit)));
        // Ids of one model differ at their ends (`:free`), those of one vendor in the middle.
        let id = (self.ids && (lit || found_by_id(r, self.query))).then(|| {
            let id = self.said(&r.value, t).key("id").truncate_middle().help_when_truncated(r.value.clone());
            id.shrink_by(ID_GIVES_WAY).font(t.font.t.mono_chip).color(p.muted_on(lit))
        });
        line(at, self.ticked == Some(at), lit, self.heights.row, t)
            .child(self.said(&r.label, t).key("label").font(t.font.detail).color(p.text))
            .children(about)
            .child(el().grow(size::FILL))
            .children(id)
    }

    /// `says` with what the search found in it marked, cut where it does not fit.
    fn said(&self, says: &str, t: &Theme) -> El {
        let marks = hits(says, self.query).into_iter().map(|hit| TextHighlight::new(hit, t.p.match_bg).pad(size::MATCH_PAD));
        text(says.to_owned()).text_highlights(marks).shrink().truncate()
    }

    fn none(&self, t: &Theme) -> El {
        let line = |key: &str, says: String| text(says).key(key).wrap_anywhere().font(t.font.detail);
        col()
            .key("model-none")
            .w_full()
            .padding(t.space.md)
            .gap(t.space.xs)
            .child(line("says", no_match_line(self.query)).color(t.p.text))
            .child(line("clears", clears_line(self.rows.len())).color(t.p.muted))
    }
}

/// An id is cut before its model's name is: less than this, the name's own share is enough to cut it.
const ID_GIVES_WAY: f32 = 1e6;
