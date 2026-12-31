//! The chat pane's design values: the dock and its share of the pane, the composer box, its one button, the activity
//! row, the queue tray, the request cards, the menus over the box, the start screen, and the durations its clocks keep.
//! Rems are ems of the body size (`Theme::em`); spacing comes from the density's `Space`.

use std::time::Duration;

use rune::tok::TextStyle;

use super::Theme;

/// The composer box's corners (`rounded-xl`).
pub const COMPOSER_RADIUS: f32 = 12.0;
/// Upward shadow cast by the dock shelf over the transcript edge while scrolled away from the bottom.
pub const DOCK_SHELF_SHADOW: (f32, f32) = (-2.0, 10.0);
/// The box's lines: one at rest, growing to `COMPOSER_MAX_EMS` (or `COMPOSER_MAX_SHARE` of the pane) before it scrolls,
/// and never squeezed under `COMPOSER_FLOOR_LINES` by a tall card.
pub const COMPOSER_MIN_LINES: usize = 1;
/// Lines the box grows to before it scrolls (`COMPOSER_MAX_EMS` at the body's line height).
pub const COMPOSER_MAX_LINES: usize = 10;
pub const COMPOSER_MAX_EMS: f32 = 15.5;
pub const COMPOSER_MAX_SHARE: f32 = 0.4;
pub const COMPOSER_FLOOR_LINES: usize = 3;
/// The argument hint's gap after the caret.
pub const GHOST_GAP: f32 = 2.0;

/// The transcript keeps at least `max(8 em, 25 %)` of the pane under the header; a waiting card takes at most half.
pub const DOCK_TRANSCRIPT_MIN_EMS: f32 = 8.0;
pub const DOCK_TRANSCRIPT_MIN_SHARE: f32 = 0.25;
pub const REQUEST_MAX_SHARE: f32 = 0.5;
/// Under this pane width the chip shows only its model, and the context figure and the row's tokens and cause hide.
pub const NARROW_EMS: f32 = 30.0;
/// Under this pane width Interrupt and Queue beside Steer show their glyphs alone, so the model chip keeps its room.
pub const LABELLED_ACTIONS_EMS: f32 = 46.0;

/// The action buttons: round Send and Stop (and a narrow pane's Interrupt and Queue), their glyphs, and a pill's ⏎.
pub const SEND: f32 = 28.0;
pub const SEND_ICON: f32 = 15.0;
pub const STOP_ICON: f32 = 10.0;
pub const KEY_ICON: f32 = 12.0;

/// The paperclip's glyph, and a pasted image's thumbnail in its chip over the box.
pub const PAPERCLIP_ICON: f32 = 13.0;
pub const ATTACHMENT_THUMB: f32 = 32.0;

/// The activity row keeps its height when empty, so the dock never jumps; its icon's box.
pub const ACTIVITY_H: f32 = 24.0;
pub const ACTIVITY_ICON: f32 = 14.0;
/// A queued row's dashed border (Chromium's 1-pt dash), its text's lines before it opens, and its buttons' glyphs.
pub const QUEUE_DASH: (f32, f32) = (3.0, 3.0);
pub const QUEUE_CLAMP_LINES: usize = 2;
pub const QUEUE_ICON: f32 = 13.0;

/// A card's option glyphs, and its header chip's padding (`py-px`).
pub const CARD_ICON: f32 = 12.0;
pub const CHIP_PY: f32 = 1.0;
/// A focused control's ring in the model menu (`ring-2`).
pub const RING_W: f32 = 2.0;

/// The background tasks' chip at the activity row's right end: its height, widest and glyphs; the panel's Stop
/// button and a row of it that ended, dimmed in place until the panel closes.
pub const TASK_CHIP_H: f32 = 20.0;
const TASK_CHIP_MAX_EMS: f32 = 18.0;
pub const TASK_ICON: f32 = 13.0;
pub const TASK_STOP: f32 = 22.0;
pub const TASK_STOP_ICON: f32 = 9.0;
pub const TASK_ENDED_OPACITY: f32 = 0.55;
/// How long a Stop waits for its task to leave the list before its button comes back.
pub const STOP_TASK_WAIT: Duration = Duration::from_secs(10);

/// The slash and model menus over the box: their widest (`max-w-[32rem]`), a command name's widest, their tallest and
/// a row, the fewest rows they ever shrink to, and the room they keep under the transcript's top.
pub const DOCK_MENU_EMS: f32 = 32.0;
pub const COMMAND_NAME_MAX_EMS: f32 = 12.0;
pub const DOCK_MENU_MAX_H: f32 = 256.0;
pub const DOCK_MENU_ROW_H: f32 = 28.0;
pub const DOCK_MENU_MIN_ROWS: usize = 4;
pub const DOCK_MENU_TOP_GAP: f32 = 8.0;

/// The model panel's part names (Effort, Ultracode) take this column, so their controls line up.
const MODEL_PART_EMS: f32 = 6.0;
/// Room for the part column and key hints depends on both panel width and the number of buttons.
const MODEL_PARTS_MIN_EMS: f32 = 30.0;
const MODEL_PARTS_MAX_LEVELS: usize = 6;
/// Under this width the panel has no room beside its tabs or its models' names: no Tab hint, no ids, closer rows.
const MODEL_NARROW_EMS: f32 = 28.0;
/// The panel under a search line: its tallest, the height under which its foot folds into one line, a vendor's header, a
/// narrow panel's row, and the caret with its gap to the text.
const MODEL_SEARCH_MAX_EMS: f32 = 32.0;
const MODEL_FOLD_EMS: f32 = 16.0;
const MODEL_VENDOR_EMS: f32 = 1.7;
const MODEL_ROW_NARROW_EMS: f32 = 1.6;
pub const SEARCH_CARET_W: f32 = 1.5;
pub const SEARCH_CARET_GAP: f32 = 1.0;
const SEARCH_CARET_EM: f32 = 1.2;

/// A key hint after a button's label.
pub const KEY_HINT_OPACITY: f32 = 0.6;
/// An effort level's glyph while another level (or none) is chosen: dim beside the chosen one's accent, so a solid
/// glyph (`● high`) never reads as set.
pub const LEVEL_IDLE_OPACITY: f32 = 0.7;

/// A mono character's advance, in ems of its size.
const MONO_ADVANCE_EM: f32 = 0.6;

/// How many of the folder's sessions the start screen lists.
pub const RECENT_SESSIONS: usize = 5;
/// The start screen's heading (`text-lg`): its size and line height in ems of the body size.
const TITLE_EM: f32 = 1.125;
const TITLE_LEADING_EM: f32 = 1.75;

/// The activity row's and a limit notice's clocks tick by whole seconds.
pub const CLOCK_TICK: Duration = Duration::from_secs(1);
/// The pause after typing before the box's text is stored as its session's draft.
pub const DRAFT_SAVE: Duration = Duration::from_millis(400);
/// How long the inline `✓ Stashed · ⌘S to recall` hint remains visible after stashing.
pub const STASH_HINT: Duration = Duration::from_millis(2500);

/// Stashed prompt chip & popover metrics: inline thumbnail, delete square, delete glyph and active focus rail.
pub const STASH_THUMB: f32 = 16.0;
pub const STASH_DELETE: f32 = 22.0;
pub const STASH_DELETE_ICON: f32 = 12.0;
pub const STASH_RAIL: f32 = 3.0;

impl Theme {
    /// The task chip's widest: its title gives way before the row's phrase does.
    pub fn task_chip_max_w(&self) -> f32 {
        self.em(TASK_CHIP_MAX_EMS)
    }

    /// The dock's widest: the reading column plus its padding either side, so its content lines up with the turns.
    pub fn dock_max_w(&self) -> Option<f32> {
        self.reading_w.map(|w| w + 2.0 * self.dock_pad_x())
    }

    /// The dock's padding (`px-4 pt-1 pb-2`) and the gap between its slots (`gap-1`).
    pub fn dock_pad_x(&self) -> f32 {
        self.space.lg
    }

    pub fn dock_pad_top(&self) -> f32 {
        self.space.xs
    }

    pub fn dock_pad_bottom(&self) -> f32 {
        self.space.sm
    }

    pub fn dock_gap(&self) -> f32 {
        self.space.xs
    }

    /// The dock's tallest in a pane `pane_h` high, leaving the transcript its share.
    pub fn dock_max_h(&self, pane_h: f32) -> f32 {
        (pane_h - self.em(DOCK_TRANSCRIPT_MIN_EMS).max(DOCK_TRANSCRIPT_MIN_SHARE * pane_h)).max(0.0)
    }

    /// The composer box with `lines` lines of text and no images (its border draws inside it): a short pane squeezes
    /// it to no fewer than `COMPOSER_FLOOR_LINES`, or the lines it holds when fewer.
    pub fn composer_box_min_h(&self, lines: usize) -> f32 {
        let field = self.space.sm + lines as f32 * self.font.t.prose.line_px();
        let chip = self.font.t.meta.line_px() + 2.0 * self.space.xxs;
        let toolbar = self.space.xs + SEND.max(super::size::TOOL).max(chip) + self.space.sm;
        field + toolbar
    }

    /// The lines a short pane squeezes the box to: `COMPOSER_FLOOR_LINES` where they fit in a dock `dock_h` high beside
    /// the activity row and the floors of its `others` slots, else as many as fit, never none.
    pub fn composer_floor_lines(&self, dock_h: Option<f32>, others: &[f32]) -> usize {
        let Some(dock_h) = dock_h else { return COMPOSER_FLOOR_LINES };
        let gaps = self.dock_gap() * (others.len() + 1) as f32;
        let fixed = self.dock_pad_top() + self.dock_pad_bottom() + ACTIVITY_H + gaps + self.composer_box_min_h(0);
        let room = dock_h - fixed - others.iter().sum::<f32>();
        ((room / self.font.t.prose.line_px()).floor().max(0.0) as usize).clamp(COMPOSER_MIN_LINES, COMPOSER_FLOOR_LINES)
    }

    /// The most a card's floor may take of a dock `dock_h` high beside notices `notices_h` high: what the activity row
    /// and a one-line box leave, so a card whose head and first option alone are taller still leaves the box on screen.
    pub fn card_room(&self, dock_h: f32, notices_h: Option<f32>) -> f32 {
        let gaps = self.dock_gap() * if notices_h.is_some() { 3.0 } else { 2.0 };
        let fixed = self.dock_pad_top() + self.dock_pad_bottom() + ACTIVITY_H + gaps + self.composer_box_min_h(COMPOSER_MIN_LINES);
        (dock_h - fixed - notices_h.unwrap_or(0.0)).max(0.0)
    }

    /// A waiting card's tallest in a pane `pane_h` high.
    pub fn request_max_h(&self, pane_h: f32) -> f32 {
        REQUEST_MAX_SHARE * pane_h
    }

    /// The box's tallest text before it scrolls.
    pub fn composer_max_h(&self, pane_h: f32) -> f32 {
        self.em(COMPOSER_MAX_EMS).min(COMPOSER_MAX_SHARE * pane_h)
    }

    /// A pane narrower than this hides the chip's tail, the context figure and the row's tokens and cause.
    pub fn chat_narrow(&self, pane_w: f32) -> bool {
        pane_w < self.em(NARROW_EMS)
    }

    pub fn chat_compact_actions(&self, pane_w: f32) -> bool {
        pane_w < self.em(LABELLED_ACTIONS_EMS)
    }

    /// A pill button's sides (`px-2.5`) and a card's top and bottom (`py-2.5`).
    pub fn pill_pad(&self) -> f32 {
        self.space.sm + self.space.xxs
    }

    /// A queued row's top and bottom (`py-1.5`).
    pub fn queue_pad_y(&self) -> f32 {
        self.space.xs + self.space.xxs
    }

    /// The slash and model menus' widest.
    pub fn dock_menu_w(&self) -> f32 {
        self.em(DOCK_MENU_EMS)
    }

    /// The least of the box a menu leaves uncovered beside it: under it, a start screen's text would show as slivers.
    pub fn dock_menu_strip(&self) -> f32 {
        3.0 * self.space.lg
    }

    pub fn command_name_max_w(&self) -> f32 {
        self.em(COMMAND_NAME_MAX_EMS)
    }

    /// The `/` menu's height with `room` between the pane's top and the menu's foot: at most `DOCK_MENU_MAX_H`, never
    /// under four rows.
    pub fn dock_menu_h(&self, room: f32) -> f32 {
        self.model_menu_h(room).min(DOCK_MENU_MAX_H).max(DOCK_MENU_ROW_H * DOCK_MENU_MIN_ROWS as f32)
    }

    /// The model menu's height with `room` as above: all of it but a gap under the pane's top, never under four rows.
    pub fn model_menu_h(&self, room: f32) -> f32 {
        (room - DOCK_MENU_TOP_GAP).max(DOCK_MENU_ROW_H * DOCK_MENU_MIN_ROWS as f32)
    }

    /// The dock's content across a pane `pane_w` wide: the box, a card and the menus over the box start from it.
    pub fn dock_content_w(&self, pane_w: f32) -> f32 {
        self.dock_max_w().map_or(pane_w, |w| w.min(pane_w)) - 2.0 * self.dock_pad_x()
    }

    /// The box's right edge in a pane laid out at `pane` (x, y, w, h): the dock is centred across it.
    pub fn dock_box_right(&self, [x, _, w, _]: [f32; 4]) -> f32 {
        x + (w + self.dock_content_w(w)) / 2.0
    }

    /// The model panel's More row starts under the models' names: past the row's padding, its tick and its number.
    pub fn model_more_pad(&self) -> f32 {
        3.0 * self.space.md + 2.0 * self.space.sm
    }

    pub fn model_part_w(&self) -> f32 {
        self.em(MODEL_PART_EMS)
    }

    /// Whether the effort buttons need the space of the part column and key hints.
    pub fn model_compact(&self, w: f32, levels: usize) -> bool {
        w < self.em(MODEL_PARTS_MIN_EMS) || levels > MODEL_PARTS_MAX_LEVELS
    }

    pub fn model_narrow(&self, w: f32) -> bool {
        w < self.em(MODEL_NARROW_EMS)
    }

    /// `model_menu_h` for a list under a search line, which is long enough to fill any window.
    pub fn model_search_h(&self, room: f32) -> f32 {
        self.model_menu_h(room).min(self.em(MODEL_SEARCH_MAX_EMS))
    }

    /// Whether a panel `h` high under a search line keeps its rows by putting the levels and the button on one line.
    pub fn model_folds(&self, h: f32) -> bool {
        h < self.em(MODEL_FOLD_EMS)
    }

    pub fn model_vendor_h(&self) -> f32 {
        self.em(MODEL_VENDOR_EMS)
    }

    /// A row of a list by vendor in a panel `w` wide.
    pub fn model_vendor_row_h(&self, w: f32) -> f32 {
        if self.model_narrow(w) { self.em(MODEL_ROW_NARROW_EMS) } else { DOCK_MENU_ROW_H }
    }

    pub fn search_caret_h(&self) -> f32 {
        SEARCH_CARET_EM * self.font.detail.size
    }

    /// A card option's glyph, centred on its label's first line (`items-baseline` with `translate-y-px`).
    pub fn card_icon_drop(&self) -> f32 {
        ((self.font.t.bubble.line_height - CARD_ICON) / 2.0).max(0.0)
    }

    /// The keys sheet's inset from the window's edges (`100% - 2rem`).
    pub fn keys_sheet_inset(&self) -> f32 {
        self.em(1.0)
    }

    /// The keys sheet's key column (`whitespace-nowrap`): as wide as its longest keys, `chars` mono characters.
    pub fn keys_column_w(&self, chars: usize) -> f32 {
        chars as f32 * self.font.t.mono_chip.size * MONO_ADVANCE_EM
    }

    /// The start screen's heading.
    pub fn chat_title(&self) -> TextStyle {
        let size = self.font.body.size;
        TextStyle { size: size * TITLE_EM, ..self.font.body }.lh(size * TITLE_LEADING_EM)
    }
}

#[cfg(test)]
mod tests;
