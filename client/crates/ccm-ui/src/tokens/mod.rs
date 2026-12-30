//! Every design value the views use: GitHub Dark and Light palettes, type and density from Settings, spacing, radii,
//! sizes, the shell's geometry and the glyphs. Views read a `Theme` derived from the Config, never literals, so one
//! edit here restyles the app.

pub mod bars;
pub mod chat;
pub mod glyphs;
pub mod ink;
pub mod layout;
pub mod markdown;
pub mod motion;
pub mod palette;
pub mod runs;
pub mod transcript;
pub mod typography;

#[cfg(test)]
mod tests;

use ccm_domain::backend::settings::Config;
use rune::{Chrome, ColorScheme};

pub use palette::{Palette, Tone, palette};
pub use transcript::Chat;
pub use typography::{Density, Fonts, Space, TranscriptFonts};

/// The window's opening and smallest sizes, in points.
pub const WINDOW: (f32, f32) = points(ccm_domain::window::SESSION_CAPS.default_size);
pub const MIN_WINDOW: (f32, f32) = points(ccm_domain::window::SESSION_CAPS.min_size);

pub(crate) const fn points((width, height): (u32, u32)) -> (f32, f32) {
    (width as f32, height as f32)
}

/// A standard titled macOS window: the content starts below the titlebar, so the traffic lights never cover the
/// sidebar's tab strip. Rune's default draws the content under a transparent titlebar.
pub const CHROME: Chrome = Chrome { full_size_content: false, ..Chrome::DEFAULT };

pub mod radii {
    /// Tailwind's `rounded`: buttons, fields and menus.
    pub const CONTROL: f32 = 4.0;
    /// Tailwind's `rounded-md`: a find result's card and Load more.
    pub const MEDIUM: f32 = 6.0;
    /// Tailwind's `rounded-lg`: dialogs, popovers and notices.
    pub const CARD: f32 = 8.0;
    pub const CHECKBOX: f32 = 3.0;
    /// A changed word's tint in a diff line (`rounded-[2px]`).
    pub const EMPH: f32 = 2.0;
    /// Rounds any chip or dot into a capsule.
    pub const PILL: f32 = 999.0;
}

pub mod size {
    /// Pins and insets that sit flush, and a flex child's minimum so a pane can shrink below its content.
    pub const ZERO: f32 = 0.0;
    /// `grow` weight for the pane that takes the remaining room.
    pub const FILL: f32 = 1.0;
    pub const BORDER: f32 = 1.0;
    /// A sidebar tab's glyph, and the settings and hide-sidebar buttons' beside the name box.
    pub const TAB_ICON: f32 = 15.0;
    /// The Open tab's count badge: its height and narrowest width, and where it sits over its glyph's top right corner
    /// (`left-1/2 ml-1.5`, `top-0.5`): from the glyph's left edge, and how far above the glyph's top.
    pub const BADGE: f32 = 12.0;
    pub const BADGE_LEFT: f32 = 13.5;
    pub const BADGE_RISE: f32 = 4.0;
    /// The time and provider filters' glyphs.
    pub const FILTER_ICON: f32 = 14.0;
    /// A tool button's square (the sidebar toggle, a dialog's close) and its glyph.
    pub const TOOL: f32 = 24.0;
    pub const TOOL_ICON: f32 = 14.0;
    /// A provider's mark beside a session row's or the header's project.
    pub const PROVIDER_SMALL: f32 = 12.0;
    pub const META_ICON: f32 = 12.0;
    /// A session row's status dot (`h-1.5`) and the open row's accent edge (`border-l-[3px]`).
    pub const ROW_DOT: f32 = 6.0;
    /// An offline machine's last-known Running or Waiting dot, drawn as a ring this thick.
    pub const RING: f32 = 1.25;
    pub const ROW_RAIL: f32 = 3.0;
    /// The widest the header's project draws before it truncates (`max-w-[16rem]`), and the heading at its narrowest
    /// before the controls wrap under it (`min(100%, 16rem)`).
    pub const HEADER_PROJECT_MAX_W: f32 = 224.0;
    pub const HEADING_MIN_W: f32 = 224.0;
    /// The header's Details and Workers popovers (`chat-popover`'s 40 rem).
    pub const DETAILS_W: f32 = 560.0;
    /// How much narrower than the pane the popover stays at most (`100% - 24px`).
    pub const DETAILS_INSET: f32 = 24.0;
    /// The Details popover's inset from the header's right edge (`right-3`), past the mark lane under it.
    pub const DETAILS_RIGHT: f32 = 10.5;
    /// How far inside the window Rune keeps an anchored overlay (`rune::anchor_rect`).
    pub const ANCHOR_INSET: f32 = 8.0;
    /// The gutter left of an Open tab card's title, where its running dot sits.
    pub const OPEN_GUTTER: f32 = 12.0;
    /// The empty state's glyph.
    pub const EMPTY_ICON: f32 = 40.0;
    /// A checkbox's square and its check.
    pub const CHECKBOX: f32 = 14.0;
    pub const CHECKBOX_ICON: f32 = 10.0;
    pub const SHADOW_Y: f32 = 8.0;
    pub const SHADOW_BLUR: f32 = 24.0;
    /// A tag's swatch in the tag menu.
    pub const SWATCH: f32 = 8.0;
    /// A drawn menu's widest, and its gap under the trigger.
    pub const MENU_MAX_W: f32 = 360.0;
    pub const MENU_GAP: f32 = 4.0;
    /// The project selector's widest label before it truncates.
    pub const PICKER_MAX_W: f32 = 140.0;
    /// The dashes round what a start screen has not made yet, and the gaps between them.
    pub const DASH: (f32, f32) = (3.0, 2.0);
    /// The widest a project name draws beside a session's name, which it gives way to.
    pub const PROJECT_MAX_W: f32 = 96.0;
    /// A row's ⋯ button and its glyph.
    pub const MORE: f32 = 20.0;
    pub const MORE_ICON: f32 = 14.0;
    /// A removable chip's × and its glyph.
    pub const CHIP_CLOSE: f32 = 14.0;
    pub const CHIP_CLOSE_ICON: f32 = 10.0;
    /// The tag editor's suggestions' tallest before they scroll.
    pub const SUGGESTIONS_MAX_H: f32 = 132.0;
    /// A MiniCalendar day's square.
    pub const CAL_CELL: f32 = 28.0;
    /// The find legend's operator column.
    pub const LEGEND_KEY_W: f32 = 72.0;
    /// How far a find match's fill reaches past its text.
    pub const MATCH_PAD: f32 = 1.0;
    /// A find hit's estimated height for the virtual list.
    pub const HIT_ESTIMATE: f32 = 72.0;
    /// The find field's clear ✕ and its glyph.
    pub const FIELD_TOOL: f32 = 18.0;
    pub const FIELD_TOOL_ICON: f32 = 12.0;
    /// The MiniCalendar's time field.
    pub const CAL_TIME_W: f32 = 72.0;
    /// How far a scrolling pane fades its edge while content is hidden past it.
    pub const SCROLL_FADE: f32 = 24.0;
    /// A todo's picture: its height, and the narrowest and widest its own proportions make it.
    pub const TODO_THUMB_H: f32 = 96.0;
    pub const TODO_THUMB_W: (f32, f32) = (64.0, 208.0);
    /// A todo's ring's edge, the dot in it while it is claimed, and the check in it once it is done.
    pub const TODO_RING: f32 = 1.5;
    pub const TODO_RING_DOT: f32 = 6.0;
    pub const TODO_RING_CHECK: f32 = 9.0;
    /// The room a conflict's words keep before its buttons wrap under them.
    pub const TODO_CONFLICT_W: f32 = 232.0;
}

/// Widths in ems of the body size (`Theme::em`), named by their Tailwind classes.
pub mod ems {
    /// A dialog (`max-w-sm`) and Settings (`max-w-md`).
    pub const DIALOG: f32 = 24.0;
    pub const SETTINGS: f32 = 28.0;
    /// A drawn menu's narrowest (`min-w-44`), and the header's mode menu (`w-64`).
    pub const MENU_MIN: f32 = 11.0;
    pub const MODE_MENU: f32 = 16.0;
    /// A filter menu's list before it scrolls (`max-h-64`).
    pub const MENU_LIST: f32 = 16.0;
    /// The project selector's list over a registry, before it scrolls.
    pub const PICKER_LIST: f32 = 32.0;
    /// The widest a Settings picker draws (`max-w-48`), the agy binary field (`w-52`) and a custom font's (`w-44`).
    pub const PICKER_MAX: f32 = 12.0;
    pub const BINARY_FIELD: f32 = 13.0;
    pub const FONT_FIELD: f32 = 11.0;
    /// A Settings stepper's buttons (`w-6 h-6`), the font size's value (`w-10`) and the sidebar width's (`w-14`).
    pub const STEP: f32 = 1.5;
    pub const STEP_VALUE: f32 = 2.5;
    pub const STEP_VALUE_WIDE: f32 = 3.5;
    /// A todo's text column, and the labels beside its facts.
    pub const TODO_READING: f32 = 44.0;
    pub const TODO_LABEL: f32 = 6.5;
    /// The sheet a new todo is typed in.
    pub const TODO_SHEET: f32 = 36.0;
}

/// The most lines a find hit's snippet wraps to.
pub const SNIPPET_LINES: usize = 3;

/// Opacities for what a row's hover reveals or hides, and for a disabled control.
pub mod opacity {
    pub const HIDDEN: f32 = 0.0;
    pub const SHOWN: f32 = 1.0;
    /// A control that cannot act now (`disabled:opacity-40`).
    pub const DISABLED: f32 = 0.4;
    /// A turn's action or menu item that cannot act now (`disabled:opacity-50`).
    pub const DISABLED_SOFT: f32 = 0.5;
    /// A `system:` line (`opacity-70`), ANSI dim text and an answer's description.
    pub const SYSTEM: f32 = 0.7;
    pub const ANSI_DIM: f32 = 0.65;
    pub const DESCRIPTION: f32 = 0.75;
    /// The mark lane while the find bar is open.
    pub const LANE_DIMMED: f32 = 0.45;
}

/// The note editor's height in lines, before it scrolls.
pub const NOTE_LINES: (usize, usize) = (5, 12);

/// A todo's title and text fields in lines, before they scroll.
pub const TODO_LINES: (usize, usize) = (8, 24);
/// The tags a todo's row names before it says "+N".
pub const TODO_ROW_TAGS: usize = 2;
/// The todos the archive card shows of each group before it says "+ N more".
pub const ARCHIVE_ROWS: usize = 3;

/// The most tag chips a row draws before it says "+N".
pub const ROW_TAGS: usize = 3;
/// The narrowest a long tag or project name in a row's facts truncates to, in ems of the small style: a few letters
/// and the ellipsis. Names of `SHORT_TEXT_CHARS` or fewer fit it whole, so they never shrink.
const MIN_TEXT_EMS: f32 = 3.5;
/// A row's widest context size (`999k tok`) in caption ems, and a fork count's two digits.
const ROW_TOKENS_EMS: f32 = 4.0;
const ROW_COUNT_EMS: f32 = 1.25;
/// A digit of a workers count, or a letter of `1 waiting`, in caption ems.
const ROW_CHAR_EMS: f32 = 0.6;
pub const SHORT_TEXT_CHARS: usize = 5;
/// How many sessions the delete confirm names before "and N more".
pub const CONFIRM_NAMED: usize = 8;

/// Settings' centred reading column, in ems of the body size.
const READING_EMS: f32 = 56.0;

/// Comfortable heights, which the compact density scales.
const SESSION_ROW: f32 = 84.0;
/// A line of title over one of facts.
const TODO_ROW: f32 = 52.0;
const TAB_STRIP: f32 = 36.0;
const HEADER: f32 = 44.0;

/// What a window's views draw with: the palette for its appearance, and type, spacing and row heights for its
/// typography settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub p: &'static Palette,
    pub font: Fonts,
    pub space: Space,
    /// A session row's height estimate for the virtual list.
    pub row_h: f32,
    /// A todo row's.
    pub todo_row_h: f32,
    pub tab_strip_h: f32,
    /// The session header's bar.
    pub header_h: f32,
    /// The centred reading column's width; `None` when Settings asks for the whole pane.
    pub reading_w: Option<f32>,
}

/// Settings' theme: `light`, `system` (the window's appearance) or GitHub Dark (`github-dark` and anything unknown).
pub fn is_dark(theme: &str, system_dark: bool) -> bool {
    match theme {
        "light" => false,
        "system" => system_dark,
        _ => true,
    }
}

/// The native chrome (titlebar, traffic lights) for Settings' theme, so it matches the palette the views draw in.
pub fn color_scheme(theme: &str) -> ColorScheme {
    match theme {
        "light" => ColorScheme::Light,
        "system" => ColorScheme::System,
        _ => ColorScheme::Dark,
    }
}

impl Theme {
    /// `ems` of the body size, so a width scales with the font size.
    pub fn em(&self, ems: f32) -> f32 {
        ems * self.font.body.size
    }

    /// The narrowest a long tag or project name truncates to.
    pub fn min_text_w(&self) -> f32 {
        MIN_TEXT_EMS * self.font.small.size
    }

    /// One of a todo's facts, its label on the value's first line.
    pub fn todo_fact_h(&self) -> f32 {
        self.space.xl + self.space.xs
    }

    /// The left edge a Todos list's headings and rings share: a row's inset from the pane, then its padding.
    pub fn todo_edge(&self) -> f32 {
        self.space.sm + self.space.md
    }

    /// A tag chip's padding either side of its name (`px-1.5`).
    pub fn chip_pad(&self) -> f32 {
        self.space.xs + self.space.xxs
    }

    /// The narrowest a long tag's name truncates to in its chip's caption style.
    pub fn chip_text_w(&self) -> f32 {
        MIN_TEXT_EMS * self.font.caption.size
    }

    /// The narrowest a long tag's chip gets: its truncated name inside the pill's padding and border.
    pub fn chip_min_w(&self) -> f32 {
        self.chip_text_w() + 2.0 * (self.chip_pad() + size::BORDER)
    }

    /// A bordered control's height around `content` at `py-0.5`, as `small_button` and the turn actions' ⋯ pad it.
    pub fn small_control_h(&self, content: f32) -> f32 {
        content + 2.0 * (self.space.xxs + size::BORDER)
    }

    /// How many tag chips a session row draws on its own line in a sidebar `sidebar_w` wide: as many as fit at their
    /// narrowest between the status gutter and the row's right padding, beside the list's scroll bar, leaving one
    /// chip's room for "+N"; at least one and at most `ROW_TAGS`, so no chip is ever cut by the row.
    pub fn row_tags(&self, sidebar_w: f32) -> usize {
        let line = self.row_line(sidebar_w);
        let chip = self.chip_min_w() + self.space.xs;
        (((line - chip) / chip).floor().max(0.0) as usize).clamp(1, ROW_TAGS)
    }

    /// Whether a session row's facts line in a sidebar `sidebar_w` wide has room for the model: its floor beside the
    /// context size, the fork count when `forks`, the note mark when `note` and a workers count of `workers` characters
    /// (none at 0). Else the model yields.
    pub fn row_model(&self, sidebar_w: f32, forks: bool, note: bool, workers: usize) -> bool {
        self.min_text_w() + self.space.sm + self.row_marks(forks, note, workers) <= self.row_line(sidebar_w)
    }

    /// Whether the fork count fits beside the note mark and the workers count, once the model has yielded.
    pub fn row_forks(&self, sidebar_w: f32, note: bool, workers: usize) -> bool {
        workers == 0 || self.row_marks(true, note, workers) <= self.row_line(sidebar_w)
    }

    /// The facts line's right side: the context size and the marks before it.
    fn row_marks(&self, forks: bool, note: bool, workers: usize) -> f32 {
        let em = self.font.caption.size;
        let mark = size::META_ICON + self.space.sm;
        let fork = if forks { mark + self.space.xxs + ROW_COUNT_EMS * em } else { 0.0 };
        let worker = if workers > 0 { mark + self.space.xs + ROW_CHAR_EMS * em * workers as f32 } else { 0.0 };
        ROW_TOKENS_EMS * em + fork + worker + if note { mark } else { 0.0 }
    }

    /// A session row's lines between the status gutter and its right padding, beside the list's scroll bar.
    fn row_line(&self, sidebar_w: f32) -> f32 {
        sidebar_w - size::ROW_RAIL - self.space.lg - self.space.md - bars::CLASSIC_W
    }
}

pub fn theme(config: &Config, system_dark: bool) -> Theme {
    let t = &config.typography;
    let density = Density::from_setting(&t.density);
    let dense = |points| typography::dense(points, density);
    Theme {
        p: palette(is_dark(&config.theme, system_dark)),
        font: typography::fonts(t),
        space: typography::space(density),
        row_h: dense(SESSION_ROW),
        todo_row_h: dense(TODO_ROW),
        tab_strip_h: dense(TAB_STRIP),
        header_h: dense(HEADER),
        reading_w: (config.ui.reading_column != "wide").then(|| READING_EMS * typography::base_size(t)),
    }
}
