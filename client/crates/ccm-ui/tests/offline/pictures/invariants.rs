//! Bounding-box invariants every picture case meets, read off the laid-out tree (`Runtime::elements`), so they run on
//! every case whether or not PNGs are written:
//!
//! - overlap: no two elements that draw content (a text's ink, a control, an icon, or a leaf that paints such as a
//!   status dot, clipped as drawn) cross unless one holds the other, they sit in different surfaces of the overlay
//!   stack under `app-root`, one floats over a pane on purpose (`FLOATS`: the transcript's jump buttons and find's
//!   ruler over the scroll bar; a hovered session row's ⋯ and a todo row's button), one is on a painted header stuck over what
//!   scrolls under it, or both are inline runs of one text and one wraps (Rune reports a wrapped link as its lines' union);
//! - collapse: every text where it would draw is at least one glyph wide and has height, and a truncated one keeps
//!   room for a glyph and its ellipsis, so a name squeezed to nothing (whose box draws nothing) still counts; a name
//!   as short as `SHORT_TEXT_CHARS` is never cut (`core` read as `c…`);
//! - overflow: inside each session row, transcript row and the main header, every descendant's ink stays within the
//!   row's width inside its padding, cut only by a clip inside the row (inside a transcript row's sideways-clipping
//!   body column, which would otherwise hide every overflow), bar Markdown nested past `DEEP_NESTING` blocks;
//! - cut text: no text in a transcript row runs past the row's edge into a clip inside it (a table's cells, its frame)
//!   unless a sideways scroll holds it, so what runs past the column can be scrolled to rather than lost;
//! - sideways bar: every sideways scroll in a transcript row whose content runs past it shows a bar at rest (`live`:
//!   drawn, not faded out), so a table cut at the column's edge reads as one that scrolls, not as a whole table;
//! - cards: every tool card lies whole inside its row, and every diff box has a definite height its diff view fills;
//! - chip ×: every tag chip's remove button lies whole inside its chip and the visible viewport;
//! - cut control: no control or tag chip in view is cut across its width by a clip (a pane edge, a strip that fades
//!   out), as scrolling cuts only rows; a chip that does not fit is counted in its row's "+N" instead;
//! - scroll bar: every vertical scroll viewport not inside a text field, a growing field's included, sits in its scroll
//!   area beside a scroll bar, as `parts::scrolling` builds it, so a pane or a box whose content runs past it shows that
//!   it scrolls;
//! - bar clear: no content inside a scroll area (text, a control, an icon, a painting leaf, as drawn) crosses the strip
//!   its scroll bar draws in while the content overflows, shown or hidden at rest, so the thumb never covers a word
//!   or a button;
//! - tips: no option row carries a tooltip, and no tooltip only repeats the text its element shows whole;
//! - internal ids: no text says a window's key (`main#1`), which is for tests and logs;
//! - window: everything drawn lies inside the window (rows scrolled away draw nothing).

mod bars;
mod cards;
mod sideways;
mod tips;

use std::collections::HashMap;

use ccm_ui::tokens::SHORT_TEXT_CHARS;
use rune::ElementInfo;

/// How far a rect may stray before it counts, for sub-point rounding.
const TOL: f32 = 0.5;
/// The narrowest one glyph of the smallest style draws (an `i`); a text laid out narrower has collapsed.
pub const GLYPH_MIN_W: f32 = 3.0;
/// The narrowest a cut text shows a glyph and its ellipsis in the smallest style; narrower, it says nothing.
pub const TRUNCATED_MIN_W: f32 = 14.0;

/// The parts of a laid-out element the invariants read.
#[derive(Clone, Debug, Default)]
pub struct Node {
    pub key: Option<String>,
    pub path: String,
    pub text: Option<String>,
    pub focusable: bool,
    pub role: &'static str,
    /// Fills its box with a visible colour.
    pub paints: bool,
    /// A sticky header held at its viewport's top while its section scrolls under it.
    pub stuck: bool,
    /// A text field, whose text scrolls inside its box rather than inking past it.
    pub field: bool,
    /// x, y, w, h in window points.
    pub rect: [f32; 4],
    /// The part of `rect` its ancestors' clips leave.
    pub visible: [f32; 4],
    /// The laid-out text's size and the padding around it, for ink past the box.
    pub text_size: Option<[f32; 2]>,
    /// One line of its text, for a text or an inline run inside one.
    pub line_height: Option<f32>,
    pub inset: [f32; 4],
    /// Truncates, fades or line-clamps on purpose.
    pub truncate: bool,
    /// Truncation cut or faded it on the last frame.
    pub text_cut: bool,
    pub clips: bool,
    /// Scrolls sideways, and vertically.
    pub scrolls_x: bool,
    pub scrolls_y: bool,
    /// Not exiting, not faded out, not a virtual list's estimated extent.
    pub live: bool,
    /// Laid out where it draws whenever it shows: `live`, or faded out at rest (an overlay scroll bar).
    pub placed: bool,
    /// Its tooltip as it shows on the last frame (a truncated-only one while its text is cut).
    pub help: Option<String>,
}

impl Node {
    pub fn from_info(e: ElementInfo) -> Node {
        Node {
            live: !e.exiting && e.opacity > 0.0 && !e.virtual_extent,
            placed: !e.exiting && !e.virtual_extent,
            key: e.key,
            path: e.path,
            text: e.text.filter(|t| !t.trim().is_empty()),
            focusable: e.focusable,
            role: e.role,
            paints: e.fill.a > 0.0,
            stuck: e.stuck_xy[1] > 0.0,
            field: e.role == "textbox",
            rect: e.rect,
            visible: e.visible,
            text_size: e.text_size,
            line_height: e.text_style.map(|s| s.line_height),
            inset: e.inset,
            truncate: e.truncate,
            text_cut: e.text_cut,
            clips: e.clips,
            scrolls_x: e.scroll_axes[0],
            scrolls_y: e.scroll_axes[1],
            help: e.help,
        }
    }

    fn name(&self) -> &str {
        self.key.as_deref().unwrap_or(&self.path)
    }

    /// An inline run (`INLINE`) wrapped across lines: Rune reports it as the union of its line fragments.
    fn wraps(&self) -> bool {
        inline_in(&self.path).is_some() && self.line_height.is_some_and(|line| self.rect[3] > line * 1.5)
    }

    /// Where it draws: its box, widened by text that does not fit it and is not cut on purpose.
    fn ink(&self) -> [f32; 4] {
        let [x, y, w, h] = self.rect;
        match (self.text_size, self.truncate || self.field) {
            (Some([tw, th]), false) => {
                let [l, t, r, b] = self.inset;
                [x, y, w.max(l + tw + r), h.max(t + th + b)]
            }
            _ => self.rect,
        }
    }
}

fn right(r: [f32; 4]) -> f32 {
    r[0] + r[2]
}

fn bottom(r: [f32; 4]) -> f32 {
    r[1] + r[3]
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    [x0, y0, (right(a).min(right(b)) - x0).max(0.0), (bottom(a).min(bottom(b)) - y0).max(0.0)]
}

fn empty(r: [f32; 4]) -> bool {
    r[2] <= 0.0 || r[3] <= 0.0
}

fn within(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - TOL && inner[1] >= outer[1] - TOL && right(inner) <= right(outer) + TOL && bottom(inner) <= bottom(outer) + TOL
}

/// The tree's parent links, by path (Rune's own `parent` indexes nodes it does not list).
struct Tree<'a> {
    nodes: &'a [Node],
    parent: Vec<Option<usize>>,
    leaf: Vec<bool>,
}

impl<'a> Tree<'a> {
    fn new(nodes: &'a [Node]) -> Tree<'a> {
        let by_path: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (n.path.as_str(), i)).collect();
        let parent: Vec<Option<usize>> = nodes
            .iter()
            .map(|n| inline_in(&n.path).or_else(|| n.path.rsplit_once('/')).and_then(|(up, _)| by_path.get(up).copied()))
            .collect();
        let mut leaf = vec![true; nodes.len()];
        parent.iter().flatten().for_each(|&p| leaf[p] = false);
        Tree { nodes, parent, leaf }
    }

    /// Draws something a crossing would hide: text, a control, an icon, or a leaf that paints (a status dot).
    fn content(&self, i: usize) -> bool {
        let n = &self.nodes[i];
        n.live && (n.text.is_some() || n.focusable || n.role == "icon" || (n.paints && self.leaf[i]))
    }

    fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parent[i], |&p| self.parent[p])
    }

    /// Ink as drawn: cut to every clipping ancestor below `stop` (all of them when `stop` is None).
    fn drawn(&self, i: usize, stop: Option<usize>) -> [f32; 4] {
        self.cut(i, self.nodes[i].ink(), stop)
    }

    /// `rect` cut to every clipping ancestor of `i` below `stop`.
    fn cut(&self, i: usize, rect: [f32; 4], stop: Option<usize>) -> [f32; 4] {
        let mut ink = rect;
        for clip in self.ancestors(i).take_while(|&a| Some(a) != stop).map(|a| &self.nodes[a]).filter(|n| n.clips) {
            let [x, y, w, h] = clip.rect;
            // Rune's `clips` does not say which axis; a body cuts only sideways, so what spills below it still draws.
            ink = intersect(ink, if is_body(clip) { [x, ink[1], w, ink[3]] } else { [x, y, w, h] });
        }
        ink
    }

    fn below(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let prefix = format!("{}/", self.nodes[i].path);
        (0..self.nodes.len()).filter(move |&j| self.nodes[j].path.starts_with(&prefix))
    }
}

/// Every broken invariant on `nodes` in a window `size` big whose app has windows keyed `ids`, one line each naming the
/// elements.
pub fn violations(nodes: &[Node], size: (f32, f32), ids: &[String]) -> Vec<String> {
    let tree = Tree::new(nodes);
    let mut out = Vec::new();
    overlap(&tree, &mut out);
    collapse(&tree, &mut out);
    overflow(&tree, &mut out);
    sideways::cut_text(&tree, &mut out);
    sideways::sideways_bar(&tree, &mut out);
    cards::cards_in_rows(&tree, &mut out);
    cards::diff_boxes(&tree, &mut out);
    cards::fades(&tree, &mut out);
    chip_close(&tree, size, &mut out);
    cut_control(&tree, &mut out);
    bars::scroll_bar(&tree, &mut out);
    bars::bar_clear(&tree, &mut out);
    tips::quiet_options(&tree, &mut out);
    tips::echoes(&tree, &mut out);
    internal_ids(&tree, ids, &mut out);
    window(&tree, size, &mut out);
    out
}

/// The root whose children are the shell and the surfaces stacked over it on purpose.
const STACK: &str = "app-root";
/// Elements that float over a pane's content on purpose.
const FLOATS: [&str; 3] = ["transcript-jump", "find-ruler", "row-act"];
/// A session row's ⋯ (`more:<id>`), which a hover reveals over the row's right edge without taking width from it.
const ROW_MORE: &str = "more:";

/// Whether `n` is or sits inside a floating element.
fn floats(n: &Node) -> bool {
    n.path.split('/').any(|part| FLOATS.contains(&part) || part.starts_with(ROW_MORE))
}

/// rune-kit's Markdown highlight over an inline span it cannot paint inside (a code chip), drawn as an element of its
/// own beside the span: the `#mark-` Rune reports inside a text, in another form.
const HIGHLIGHT: &str = "md-mark-";

fn highlight(n: &Node) -> bool {
    n.key.as_deref().is_some_and(|k| k.starts_with(HIGHLIGHT))
}

fn overlap(tree: &Tree, out: &mut Vec<String>) {
    let content: Vec<(&Node, [f32; 4])> = (0..tree.nodes.len())
        .filter(|&i| tree.content(i))
        .map(|i| (&tree.nodes[i], tree.drawn(i, None)))
        .filter(|(_, drawn)| !empty(*drawn))
        .collect();
    for (at, (a, ra)) in content.iter().enumerate() {
        for (b, rb) in &content[at + 1..] {
            let cross = intersect(*ra, *rb);
            if cross[2] <= TOL || cross[3] <= TOL || may_cross(a, b) || covered(tree, a, b) || covered(tree, b, a) {
                continue;
            }
            let common = common_path(&a.path, &b.path);
            if common != STACK {
                out.push(format!("overlap: under {common}, {} {ra:?} crosses {} {rb:?}", a.name(), b.name()));
            }
        }
    }
}

/// Whether `a` and `b` may cross on purpose: one holds the other, only one floats, one is a highlight, the pace tick
/// marks a usage bar's fill, ↓'s count sits on its rim, or both are inline runs of one text and one wraps.
fn may_cross(a: &Node, b: &Node) -> bool {
    holds(a, b)
        || holds(b, a)
        || floats(a) != floats(b)
        || highlight(a)
        || highlight(b)
        || pace_tick_on_fill(a, b)
        || count_on_its_rim(a, b)
        || wrapped_in_one_text(a, b)
}

/// Whether `under` scrolls under the stuck header `on` is on, whose fill hides it.
fn covered(tree: &Tree, on: &Node, under: &Node) -> bool {
    let holds = |path: &str, n: &Node| n.path.strip_prefix(path).is_some_and(|rest| rest.starts_with('/'));
    let headers = tree.nodes.iter().filter(|n| n.stuck && n.paints);
    headers.filter(|h| holds(&h.path, on)).any(|h| {
        let section = h.path.rsplit_once('/').map_or("", |(section, _)| section);
        holds(section, under) && !holds(&h.path, under)
    })
}

/// The weekly pace tick sits pinned across its usage bar's fill when usage outpaces the week.
fn pace_tick_on_fill(a: &Node, b: &Node) -> bool {
    matches!(
        (a.key.as_deref(), b.key.as_deref()),
        (Some("usage-fill"), Some("usage-pace-tick")) | (Some("usage-pace-tick"), Some("usage-fill"))
    )
}

/// ↓'s unread count over the button's top right rim, where the arrow's box ends in empty room round the arrow.
fn count_on_its_rim(a: &Node, b: &Node) -> bool {
    let on = |n: &Node, key: &str| n.path.split('/').any(|part| part == key);
    let count = |n: &Node| on(n, "jump-unread-badge");
    on(a, "jump-latest") && on(b, "jump-latest") && count(a) != count(b)
}

/// A wrapped run's union spans its text's width on every line it touches, so it crosses every other run of that text
/// on them, though the text's one layout never draws two runs over each other.
fn wrapped_in_one_text(a: &Node, b: &Node) -> bool {
    let text = inline_in(&a.path).map(|(text, _)| text);
    text.is_some() && text == inline_in(&b.path).map(|(text, _)| text) && (a.wraps() || b.wraps())
}

/// What Rune reports a text's inline link and paint-only highlight (a find match) as: `<text path>#link-k`,
/// `<text path>#mark-k`, both inside their text.
const INLINE: [&str; 2] = ["#link-", "#mark-"];

/// `path` split at its inline link's or highlight's mark, when it names one.
fn inline_in(path: &str) -> Option<(&str, &str)> {
    INLINE.iter().find_map(|i| path.rsplit_once(i))
}

fn holds(outer: &Node, inner: &Node) -> bool {
    inner.path.strip_prefix(&outer.path).is_some_and(|rest| rest.starts_with('/') || INLINE.iter().any(|i| rest.starts_with(i)))
}

/// The path of the nearest element holding both.
fn common_path<'a>(a: &'a str, b: &str) -> &'a str {
    let mut end = 0;
    for ((at, x), y) in a
        .split('/')
        .scan(0, |pos, part| {
            let start = *pos;
            *pos += part.len() + 1;
            Some((start + part.len(), part))
        })
        .zip(b.split('/'))
    {
        if x != y {
            break;
        }
        end = at;
    }
    &a[..end]
}

/// A text is in view when a glyph-sized probe at its place survives its ancestors' clips, whatever its own size, so
/// a text squeezed to zero width (which draws nothing) is judged where it sits.
fn collapse(tree: &Tree, out: &mut Vec<String>) {
    for (i, n) in tree.nodes.iter().enumerate().filter(|(_, n)| n.live && n.text.is_some()) {
        let [x, y, w, h] = n.rect;
        if empty(tree.cut(i, [x, y, w.max(GLYPH_MIN_W), h.max(1.0)], None)) {
            continue;
        }
        let short = n.text.as_deref().is_some_and(|t| t.chars().count() <= SHORT_TEXT_CHARS);
        let squeezed = w < GLYPH_MIN_W || h <= 0.0 || (n.text_cut && (w < TRUNCATED_MIN_W || short));
        if squeezed {
            out.push(format!("collapse: {} {:?} is {:?}", n.name(), n.text.as_deref().unwrap_or_default(), n.rect));
        }
    }
}

/// Keys of the rows whose content must stay inside them: session rows, the header, and the transcript's turn, fork
/// chip and origin rows.
const ROWS: [&str; 4] = ["session:", "turn:", "forks:", "origin:"];
/// The column each transcript row's body sits in, which clips sideways a focus ring's width past the row; its clip is
/// the last resort, not a licence, so the check looks through it.
const BODY: &str = "body:";

fn is_body(n: &Node) -> bool {
    n.key.as_deref().is_some_and(|k| k.starts_with(BODY))
}

/// Blocks (`b{n}`, rune-kit's Markdown keys) nested deeper than this, lists and quotes inside each other, may run past
/// the row: each level's marker or rule keeps its width, so Markdown nested deeper than the column is wide overflows
/// and the row's column clips it.
pub const DEEP_NESTING: usize = 16;

fn deeply_nested(path: &str) -> bool {
    let block = |part: &&str| part.strip_prefix('b').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    path.split('/').filter(block).count() > DEEP_NESTING
}

fn is_row(n: &Node) -> bool {
    n.key.as_deref().is_some_and(|k| ROWS.iter().any(|p| k.starts_with(p)) || k == "session-header")
}

/// A live transcript row: a turn, fork chip or origin row (`ROWS` past the session rows).
fn is_transcript_row(n: &Node) -> bool {
    n.live && n.key.as_deref().is_some_and(|k| ROWS[1..].iter().any(|p| k.starts_with(p)))
}

fn overflow(tree: &Tree, out: &mut Vec<String>) {
    for (r, row) in tree.nodes.iter().enumerate().filter(|(_, n)| n.live && is_row(n)) {
        // Inside its padding: content pushed into it has already spilled past the row's own layout.
        let (left, end) = (row.rect[0] + row.inset[0], right(row.rect) - row.inset[2]);
        let body = tree.below(r).find(|&d| is_body(&tree.nodes[d]));
        // The body itself draws nothing: its box reaching past the row is the focus ring's room inside its clip.
        let checked = |&d: &usize| tree.nodes[d].live && Some(d) != body && !deeply_nested(&tree.nodes[d].path);
        for d in tree.below(r).filter(checked) {
            let drawn = tree.drawn(d, Some(body.unwrap_or(r)));
            if !empty(drawn) && (drawn[0] < left - TOL || right(drawn) > end + TOL) {
                out.push(format!("overflow: {} {drawn:?} past {} [{left}, {end}]", tree.nodes[d].name(), row.name()));
            }
        }
    }
}

fn chip_close(tree: &Tree, (w, h): (f32, f32), out: &mut Vec<String>) {
    let chips = tree.nodes.iter().enumerate().filter(|(_, n)| n.live && n.key.as_deref().is_some_and(|k| k.starts_with("chip:")));
    for (c, chip) in chips {
        let remove = tree.below(c).find(|&d| tree.nodes[d].live && tree.nodes[d].key.as_deref() == Some("remove"));
        let Some(x) = remove.map(|d| &tree.nodes[d]) else {
            out.push(format!("chip ×: {} has no remove button", chip.name()));
            continue;
        };
        let whole = within(x.rect, x.visible) && within(x.rect, [0.0, 0.0, w, h]);
        if !within(x.rect, chip.rect) || !whole {
            out.push(format!("chip ×: {}'s remove {:?} (visible {:?}) not whole in {:?}", chip.name(), x.rect, x.visible, chip.rect));
        }
    }
}

fn is_tag_chip(n: &Node) -> bool {
    n.key.as_deref().is_some_and(|k| k.starts_with("tag:"))
}

fn cut_control(tree: &Tree, out: &mut Vec<String>) {
    let shown = |n: &&Node| n.live && (n.focusable || is_tag_chip(n)) && n.visible[3] > 0.0 && n.visible[2] > 0.0;
    for n in tree.nodes.iter().filter(shown) {
        if n.visible[2] + TOL < n.rect[2] {
            out.push(format!("cut control: {} {:?} shows only {:?}", n.name(), n.rect, n.visible));
        }
    }
}

fn internal_ids(tree: &Tree, ids: &[String], out: &mut Vec<String>) {
    for n in tree.nodes.iter().filter(|n| n.live) {
        if let Some(said) = n.text.as_deref().filter(|said| ids.iter().any(|id| said.contains(id.as_str()))) {
            out.push(format!("internal ids: {} says {said:?}", n.name()));
        }
    }
}

fn window(tree: &Tree, (w, h): (f32, f32), out: &mut Vec<String>) {
    for (i, n) in tree.nodes.iter().enumerate().filter(|(_, n)| n.live) {
        let drawn = tree.drawn(i, None);
        if !empty(drawn) && !within(drawn, [0.0, 0.0, w, h]) {
            out.push(format!("window: {} {drawn:?} outside {w}x{h}", n.name()));
        }
    }
}
