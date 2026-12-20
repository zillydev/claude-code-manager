//! The transcript's measures: its spacing on Phase 3A's scale (one Tailwind unit ≈ 4 pt, scaled by the density), and
//! the measures off that scale, in points: the user bubble's share of the column, the
//! fixed boxes a body scrolls inside, the mark lane, the find ruler, the jump buttons and the images.

use std::time::Duration;

use super::{Space, Theme};

/// The user bubble's and `!` box's widest, as a share of the reading column (`max-w-[75%]`).
pub const BUBBLE_MAX: f32 = 0.75;

/// The mark lane beside the scroll, in fixed points: its strip, a tick's square, a bookmarked fork's dot and a
/// tick's icon (ticks merge closer than the domain's `MIN_GAP_PX`).
pub const LANE_W: f32 = 12.0;
pub const LANE_TICK: f32 = 10.0;
pub const LANE_DOT: f32 = 4.0;
pub const LANE_ICON: f32 = 10.0;
/// Where the lane sits: its right edge this far in from the scroll's (just left of the bar), a tick this far in from
/// its left, a bookmarked fork's dot this far past the tick's top right corner, a mode-hidden tick's outline dashes
/// (dash, gap), and the most a merged tick counts before it says `9+`.
pub const LANE_RIGHT: f32 = 12.0;
pub const LANE_TICK_LEFT: f32 = 1.0;
pub const LANE_DOT_OUT: f32 = -1.75;
pub const LANE_DASH: (f32, f32) = (2.0, 2.0);
pub const LANE_COUNT_MAX: usize = 9;
/// The find ruler over the scroll's right edge: its strip, another match's tick and the current one's (w, h), and how
/// far in from the edge another match's tick sits.
pub const RULER_W: f32 = 10.0;
pub const RULER_INSET: f32 = 1.0;
pub const RULER_TICK: (f32, f32) = (6.0, 3.0);
pub const RULER_TICK_CURRENT: (f32, f32) = (9.0, 4.0);
/// The least room between one ruler tick's bottom and the next's top (a tick closer than that is dropped), and the
/// ring in the canvas colour round each, which fills that room.
pub const RULER_GAP: f32 = 1.0;
pub const RULER_RING: f32 = 1.0;

/// The ↑/↓ jump buttons (`h-8 w-8`), their glyph, and where they float: above the scroll's bottom, in from its right
/// edge (`5u`), and how far outside the centred column's right edge they sit when the gutter has room (28 + 16).
pub const JUMP_BUTTON: f32 = 28.0;
pub const JUMP_ICON: f32 = 16.0;
pub const JUMP_BOTTOM: f32 = 14.0;
pub const JUMP_RIGHT: f32 = 17.5;
pub const JUMP_OUTSIDE: f32 = 44.0;
/// The shadow under a jump button (`shadow-md`'s first layer).
pub const JUMP_SHADOW: (f32, f32) = (4.0, 6.0);

/// A thumbnail's tallest (`max-h-64`), an inline path's (`max-h-32`), the smallest either draws (`min-h-8 min-w-8`), and
/// a missing image's placeholder.
pub const THUMB_MAX_H: f32 = 224.0;
pub const INLINE_THUMB_MAX_H: f32 = 112.0;
pub const IMAGE_MIN: f32 = 28.0;
pub const IMAGE_LOADING: (f32, f32) = (112.0, 56.0);
/// The lightbox image's share of the window each way, its shadow (`shadow-2xl`), chrome metrics and zoom bounds.
pub const LIGHTBOX_MAX: f32 = 0.9;
pub const LIGHTBOX_SHADOW: (f32, f32) = (25.0, 50.0);
pub const LIGHTBOX_INSET: f32 = 16.0;
pub const LIGHTBOX_BOTTOM_CLEAR: f32 = 68.0;
pub const LIGHTBOX_FIT_MIN_H_FRAC: f32 = 0.70;
pub const LIGHTBOX_CLOSE: f32 = 32.0;
pub const LIGHTBOX_CLOSE_ICON: f32 = 14.0;
pub const LIGHTBOX_PILL_H: f32 = 36.0;
pub const LIGHTBOX_PILL_BTN: f32 = 28.0;
pub const LIGHTBOX_PILL_ICON: f32 = 13.0;
pub const LIGHTBOX_PILL_PCT_W: f32 = 46.0;
pub const LIGHTBOX_PILL_DIV_H: f32 = 16.0;
pub const LIGHTBOX_MIN_ZOOM: f32 = 0.25;
pub const LIGHTBOX_MAX_ZOOM: f32 = 8.0;
pub const LIGHTBOX_NEAREST_ZOOM: f32 = 4.0;
pub const LIGHTBOX_PAN_STEP: f32 = 64.0;
pub const LIGHTBOX_PAN_FAST: f32 = 160.0;
pub const LIGHTBOX_WHEEL_STEP: f32 = 1.08;
pub const LIGHTBOX_WHEEL_MAX_TICKS: f32 = 1.0;
pub const LIGHTBOX_WHEEL_DIVISOR: f32 = 500.0;
pub const LIGHTBOX_WHEEL_MAX_DY: f32 = 80.0;
pub const LIGHTBOX_ZOOM_STOPS: [f32; 13] = [0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];
/// Copy as image: the padding round a captured turn, and the scale bounds (`min(2, 16384 / height)`, refused below 0.5).
pub const CAPTURE_PAD: f32 = 16.0;
pub const CAPTURE_SCALE: f32 = 2.0;
pub const CAPTURE_MAX_PX: f32 = 16384.0;
pub const CAPTURE_MIN_SCALE: f32 = 0.5;
/// The copy's runtime: the device scale it is measured at, its frame step, and the most frames its entrances take to
/// settle before it is drawn.
pub const CAPTURE_MEASURE_SCALE: f32 = 1.0;
pub const CAPTURE_FRAME: f64 = 1.0 / 60.0;
pub const CAPTURE_SETTLE_FRAMES: usize = 120;

/// A left rule on a tool or peer body (`border-l-2`), a quote's (`border-l-4` at 0.875 em) and the jump flash's ring.
pub const RULE_W: f32 = 2.0;
pub const QUOTE_RULE: f32 = 3.5;
pub const FLASH_RING: f32 = 2.0;
/// How far a row's sideways clip reaches past its content: the default keyboard focus ring's width (AppKit's 3 points).
pub const FOCUS_RING_ROOM: f32 = 3.0;
/// Border sides (`[top, right, bottom, left]`): a body's left rule, a rule over a box, rules over and under one, and
/// one under it.
pub const LEFT_RULE: [f32; 4] = [0.0, 0.0, 0.0, RULE_W];
/// A Markdown quote's left rule, drawn as its frame's border.
pub const QUOTE_SIDES: [f32; 4] = [0.0, 0.0, 0.0, QUOTE_RULE];
pub const TOP_RULE: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
pub const TOP_BOTTOM_RULE: [f32; 4] = [1.0, 0.0, 1.0, 0.0];
pub const BOTTOM_RULE: [f32; 4] = [0.0, 0.0, 1.0, 0.0];
/// A chip's widest before it truncates (`max-w-[16rem]`), and a peer sender's in a narrow pane (under `PEER_NARROW`).
pub const CHIP_MAX_W: f32 = 224.0;
pub const CHIP_NARROW_MAX_W: f32 = 112.0;
pub const PEER_NARROW: f32 = 448.0;
/// The most characters a peer message's one-line preview takes before it reads as long and opens on a press.
pub const PEER_INLINE_CHARS: usize = 120;
/// The lineage overlay's widest (`max-w-2xl`), its tallest as a share of the window (`max-h-[80vh]`), and a node's
/// indent per depth.
pub const LINEAGE_MAX_W: f32 = 588.0;
pub const LINEAGE_ROOM: f32 = 0.8;
pub const LINEAGE_INDENT: f32 = 18.0;
/// The find bar's counter's narrowest, and its match-number field's width in rems: `max(1.5, digits × 0.65 + 0.6)`.
pub const FIND_COUNTER_MIN: f32 = 49.0;
const INDEX_MIN_EMS: f32 = 1.5;
const INDEX_DIGIT_EMS: f32 = 0.65;
const INDEX_PAD_EMS: f32 = 0.6;
/// A turn's ⋯ menu's narrowest (`min-w-32`).
pub const DROPDOWN_MIN_W: f32 = 112.0;
/// Glyph sizes: a turn's ⋯, a find toggle, an answer's mark, a path's copy button, a missing image's mark.
pub const ELLIPSIS_ICON: f32 = 13.0;
pub const FIND_ICON: f32 = 14.0;
pub const ASK_ICON: f32 = 14.0;
pub const COPY_PATH_ICON: f32 = 11.0;
pub const IMAGE_OFF_ICON: f32 = 12.0;
pub const ARCHIVE_BADGE_ICON: f32 = 11.0;

/// A clamped body's fade over its cut, in its lines (`1.5lh`).
pub const CLAMP_FADE_LINES: f32 = 1.5;

/// The transcript viewport's bottom fade while scrolled up: strip height, hidden extent where it reaches full
/// strength, and progressive edge blur sigma (quadratic falloff toward the edge).
pub const BOTTOM_FADE_H: f32 = 40.0;
pub const BOTTOM_FADE_FULL_AT: f32 = 6.0;
pub const BOTTOM_FADE_BLUR: f32 = 3.0;

/// rune-kit's `DiffView` rows: a file's header and a folded run of unchanged lines (its `HEADER_H` and `GAP_H`).
pub const DIFF_HEADER_H: f32 = 44.0;
pub const DIFF_GAP_H: f32 = 32.0;

/// How tall a clamp's fade is over text `line_h` tall.
pub fn fade_h(line_h: f32) -> f32 {
    line_h * CLAMP_FADE_LINES
}

/// A diff view's whole height: its file headers, its lines `line_h` tall and its folded runs.
pub fn diff_h(files: usize, lines: usize, gaps: usize, line_h: f32) -> f32 {
    files as f32 * DIFF_HEADER_H + lines as f32 * line_h + gaps as f32 * DIFF_GAP_H
}

/// An image's pixel size as the points it draws at (a data image's CSS size is its pixels), and its width over height.
pub fn natural(px: [u32; 2]) -> (f32, f32) {
    (px[0] as f32, px[1] as f32)
}

/// An image's size in points at its own size, scaled down whole to be no taller than `max_h`.
pub fn capped(px: [u32; 2], max_h: f32) -> (f32, f32) {
    let (w, h) = natural(px);
    let scale = if h > max_h { max_h / h } else { 1.0 };
    (w * scale, h * scale)
}

pub fn ratio(px: [u32; 2]) -> f32 {
    let (w, h) = natural(px);
    if h > 0.0 { w / h } else { 1.0 }
}

/// Halfway down a box `h` tall: where find centres its active match.
pub fn middle(h: f32) -> f32 {
    h / 2.0
}

/// A lineage node's indent at `depth`.
pub fn lineage_indent(depth: u32) -> f32 {
    depth as f32 * LINEAGE_INDENT
}

/// The fixed box a body scrolls inside under `Height::Scroll`, from the domain's logical pixels.
pub fn scroll_box(px: u32) -> f32 {
    px as f32
}

/// Conservative lower-bound row heights before measurement, shared by Rune's `virtual_row_estimates` and the height
/// cache so the scroll thumb, mark lane and find ruler agree before every row has been measured.
pub mod estimate {
    pub const ROW: f32 = 96.0;
    pub const USER: f32 = 52.0;
    pub const ASSISTANT_HEAD: f32 = 32.0;
    pub const ASSISTANT: f32 = 48.0;
    pub const LINE: f32 = 16.0;
    pub const DIVIDER: f32 = 36.0;
    pub const BOX: f32 = 72.0;
    /// Conservative character width per visual line for unmeasured wrapped-line lower bounds.
    pub const WRAP_CHARS: usize = 160;
    /// The most lines a row's estimate counts.
    pub const MAX_LINES: usize = 40;

    /// `n` lines of text at the estimate's line height.
    pub fn lines(n: usize) -> f32 {
        n.min(MAX_LINES) as f32 * LINE
    }
}

/// How far a row's measured height must move before the height cache takes it (sub-point layout jitter).
pub const MEASURE_SLOP: f32 = 0.5;

/// Delays that are themselves the requirement: a jumped-to message's flash, the "copied" and "image copied" notes,
/// and the find bar's typing pause.
pub mod delay {
    use super::Duration;
    pub const FLASH: Duration = Duration::from_millis(1600);
    pub const COPIED: Duration = Duration::from_millis(1200);
    pub const IMAGE_COPIED: Duration = Duration::from_millis(1500);
    /// The pause in typing after which the find bar searches.
    pub const FIND_TYPING: Duration = Duration::from_millis(250);
}

/// The reader is at the top once the scroll is within this of it (`scrollTop < 4`).
pub const AT_TOP: f32 = 4.0;
/// Content taller than its viewport by more than this scrolls.
pub const SCROLLS_PAST: f32 = 0.5;
/// A jumped-to turn taller than this share of the viewport lands with its top `JUMP_TOP` under the viewport's top;
/// a shorter one is centred.
pub const JUMP_CENTRE_MAX: f32 = 0.8;
pub const JUMP_TOP: f32 = 16.0;

/// The transcript's spacing on 3A's scale, every value scaled by the density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chat {
    /// The scroller's padding (`pl-4 pr-5 py-4`), and below the newest row its last margin too.
    pub pad_left: f32,
    pub pad_right: f32,
    pub pad_top: f32,
    pub pad_bottom: f32,
    /// Between two rows (`space-y-4`), round a compaction divider (`my-5`), a peer row stacked under a reply or peer
    /// (`-mt-3`) and `Stopped by you` tucked under a reply (`-mt-2`).
    pub row: f32,
    pub divider: f32,
    pub stacked: f32,
    pub tucked: f32,
    /// A reply's body indent (`pl-4`), and the `⎿` gutter (`w-5`).
    pub indent: f32,
    pub gutter: f32,
    /// The ▸/▾ slot every disclosure row lines its label up after (`w-4`).
    pub slot: f32,
    /// A head line's gap to the body (`mb-1`), between its parts (`gap-2`), after a prose block (`mb-2`) and round a
    /// tool card (`my-1`).
    pub head: f32,
    pub head_gap: f32,
    pub block: f32,
    pub tool: f32,
    /// A bubble's padding (`px-3 py-2`), a body box's (`px-3 py-2`), a disclosure row's (`px-2 py-1`) and a chip's
    /// (`px-1.5`).
    pub bubble_x: f32,
    pub bubble_y: f32,
    pub row_x: f32,
    pub row_y: f32,
    pub chip_x: f32,
    /// A `!` box's rule over its output (`mt-1.5 pt-1.5`).
    pub output_gap: f32,
}

impl Chat {
    pub fn new(s: Space) -> Chat {
        let (u, u1_5, u5) = (s.xs, s.xs + s.xxs, s.lg + s.xs);
        Chat {
            pad_left: s.lg,
            pad_right: u5,
            pad_top: s.lg,
            pad_bottom: 2.0 * s.lg,
            row: s.lg,
            divider: u5,
            stacked: u,
            tucked: s.sm,
            indent: s.lg,
            gutter: u5,
            slot: s.lg,
            head: u,
            head_gap: s.sm,
            block: s.sm,
            tool: u,
            bubble_x: s.md,
            bubble_y: s.sm,
            row_x: s.sm,
            row_y: u,
            chip_x: u1_5,
            output_gap: u1_5,
        }
    }

    /// How much narrower than the reading column a Markdown body lays out (a wide table sizes its columns in what is
    /// left): a reply's text under its indent, a command's output after the `⎿` gutter, a `∴` summary after its row's
    /// right padding (its left one bleeds into the indent) and a `mark_w` wide mark, a task report in its ruled box,
    /// and a peer message's body.
    pub fn reply_inset(&self) -> f32 {
        self.indent
    }

    pub fn outcome_inset(&self) -> f32 {
        self.indent + self.gutter
    }

    pub fn thinking_inset(&self, mark_w: f32) -> f32 {
        self.indent + self.row_x + self.slot + mark_w + self.chip_x
    }

    pub fn report_inset(&self) -> f32 {
        self.indent + 2.0 * self.bubble_x + RULE_W
    }

    pub fn peer_inset(&self) -> f32 {
        self.indent + 2.0 * (self.row_x + self.bubble_x) + RULE_W
    }

    /// A tool card's prose body: under the reply's indent and the card's, in its ruled box.
    pub fn card_inset(&self) -> f32 {
        2.0 * self.indent + 2.0 * self.bubble_x + RULE_W
    }
}

impl Theme {
    /// The find bar's match-number field, wide enough for `total`'s digits.
    pub fn index_w(&self, total: usize) -> f32 {
        let digits = total.max(1).ilog10() as f32 + 1.0;
        self.em(INDEX_MIN_EMS.max(digits * INDEX_DIGIT_EMS + INDEX_PAD_EMS))
    }

    /// The transcript's spacing at this theme's density.
    pub fn chat(&self) -> Chat {
        Chat::new(self.space)
    }

    /// The jump buttons' inset from the scroll's right edge in a pane `pane_w` wide: just outside a centred column
    /// when the gutter has room, else `JUMP_RIGHT` (plus the lane while it shows).
    pub fn jump_right(&self, pane_w: f32, lane: bool) -> f32 {
        let edge = JUMP_RIGHT + if lane { LANE_W } else { 0.0 };
        match self.reading_w {
            Some(w) => edge.max((pane_w - w) / 2.0 - JUMP_OUTSIDE),
            None => edge,
        }
    }

    /// The reading column's own padding either side, so a column the pane narrows keeps the jump buttons' room at its
    /// right past the scroll's padding (and the same at its left, staying centred); a column at its setting's width
    /// sets it in the gutter.
    pub fn jump_room(&self) -> f32 {
        (JUMP_RIGHT + JUMP_BUTTON + self.space.xs - self.chat().pad_right).max(0.0)
    }
}
