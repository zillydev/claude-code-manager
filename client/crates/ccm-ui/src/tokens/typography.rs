//! Type and density from Settings → typography: the font size (12–18) scales every text style, the compact density
//! shrinks spacing and rows, and the UI and Mono font preferences pick Rune font families.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use ccm_domain::backend::settings::{FONT_SIZE_RANGE, Typography};
use rune::tok::{Family, TextStyle};

/// Every text style the views draw, at the configured size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fonts {
    pub body: TextStyle,
    /// Secondary lines: a row's latest prompt, its project.
    pub small: TextStyle,
    /// The sidebar's controls and field text: Tailwind's `text-xs` under the Tauri app's root size.
    pub control: TextStyle,
    /// Column headers, counts and footers: the Tauri app's `text-[10px]` at its 14-point root, scaled with the size.
    pub caption: TextStyle,
    /// The Open tab's count badge: `text-[9px]`, semibold.
    pub badge: TextStyle,
    /// A session row's name: Tailwind's `text-sm`; semibold while unread.
    pub item: TextStyle,
    pub item_strong: TextStyle,
    /// A session row's project and a find card's role: `text-xs`, medium.
    pub control_strong: TextStyle,
    /// A find group's session title: `text-xs`, semibold.
    pub control_bold: TextStyle,
    /// A session row's latest prompt: `text-[11px]`.
    pub detail: TextStyle,
    /// The session header's project and name: the body size, medium.
    pub name: TextStyle,
    /// A dialog's title: `text-sm`, medium.
    pub dialog_title: TextStyle,
    /// A Settings section's title: `text-[10px]`, `tracking-wide` (its text is upper-cased where drawn).
    pub section: TextStyle,
    /// Helper text under a setting: `text-[10px]`, `leading-relaxed`.
    pub hint: TextStyle,
    pub mono_small: TextStyle,
    /// Code among `text-xs` text: the Details popover's id, folder and branch.
    pub mono_control: TextStyle,
    /// The transcript's own styles, at the Tauri app's sizes and line heights.
    pub t: TranscriptFonts,
}

/// The transcript's text styles: `text-sm` prose with `prose-sm`'s line height, its headings and code, the boxes tool
/// bodies use, and the small labels around them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TranscriptFonts {
    /// A reply's Markdown body (`prose prose-sm`: 12.25 on 21).
    pub prose: TextStyle,
    /// Markdown headings h1–h4; h5 and h6 draw as h4.
    pub heading: [TextStyle; 4],
    /// A fenced code block (mono `text-xs` on 17.5) and a table's cells (`text-xs` on 15.75).
    pub code_block: TextStyle,
    pub table: TextStyle,
    /// A tool's prose body (`PROSE_BOX`: 13/16 rem on `leading-relaxed`).
    pub prose_box: TextStyle,
    /// Tool bodies, `!` output and command output (mono `text-xs` on 14).
    pub mono_body: TextStyle,
    /// A user bubble, a `!` box, an ∴ line, a peer row and an API error (`text-sm` on 17.5).
    pub bubble: TextStyle,
    /// Times, models and labels over a turn (`text-xs` on 14).
    pub meta: TextStyle,
    pub meta_strong: TextStyle,
    /// A tool's name (`text-sm`, semibold).
    pub tool_name: TextStyle,
    /// A slash command, and a `!` command (mono `text-sm`, medium).
    pub mono_item_strong: TextStyle,
    /// A chip's text (`text-[11px]` on `leading-4`) and a mono path chip.
    pub chip: TextStyle,
    pub mono_chip: TextStyle,
    /// A narration's `· summary` (`text-[11px]`).
    pub narration: TextStyle,
    /// Upper-cased marker labels (`text-[10px] tracking-wider`) and an answer's header (`text-[11px]`).
    pub caption_caps: TextStyle,
    pub detail_caps: TextStyle,
    /// A merged lane tick's count (8 px, bold, `leading-none`).
    pub tick: TextStyle,
    /// The body size on its 1.5 line: a slash command's `›`.
    pub glyph_line: TextStyle,
    /// `text-xs tabular-nums`: the find bar's `n/N`, a reply's time and a peer message's.
    pub tabular: TextStyle,
}

/// Spacing steps, already scaled by the density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Comfortable,
    Compact,
}

impl Density {
    /// `comfortable` or `compact`; anything else reads as comfortable.
    pub fn from_setting(s: &str) -> Density {
        if s == "compact" { Density::Compact } else { Density::Comfortable }
    }

    fn scale(self) -> f32 {
        match self {
            Density::Comfortable => COMFORTABLE,
            Density::Compact => COMPACT,
        }
    }
}

const COMFORTABLE: f32 = 1.0;
/// Tailwind's `--spacing` under the Tauri app's compact density.
const COMPACT: f32 = 0.75;
const REGULAR: f32 = 400.0;
pub const MEDIUM: f32 = 500.0;
pub const SEMIBOLD: f32 = 600.0;
/// Styles step from the body size by these points.
const SMALLER: f32 = 2.0;
/// Styles sized in ems of the body size, as the Tauri app's rem-relative and pixel sizes are at its 14-point root.
const ITEM_EM: f32 = 0.875;
const CONTROL_EM: f32 = 0.75;
const DETAIL_EM: f32 = 11.0 / 14.0;
const CAPTION_EM: f32 = 10.0 / 14.0;
const BADGE_EM: f32 = 9.0 / 14.0;
/// Tailwind's `tracking-wide` and `leading-relaxed`, in ems of their own size.
const TRACKING_WIDE_EM: f32 = 0.025;
const LEADING_RELAXED: f32 = 1.625;
const SPACE: [f32; 6] = [2.0, 4.0, 8.0, 12.0, 16.0, 24.0];

/// The configured size in points, clamped to `FONT_SIZE_RANGE` as Settings stores it.
pub fn base_size(t: &Typography) -> f32 {
    t.font_size.clamp(FONT_SIZE_RANGE.0, FONT_SIZE_RANGE.1) as f32
}

pub fn fonts(t: &Typography) -> Fonts {
    let (ui, mono) = (ui_family(&t.ui_font), mono_family(&t.mono_font));
    let size = base_size(t);
    let style = |points: f32, weight: f32| TextStyle::new(points, weight).family(ui);
    let code = |points: f32| TextStyle::new(points, REGULAR).family(mono);
    let caption = size * CAPTION_EM;
    // Each on the line Tailwind gives it at the Tauri app's 14-point root: `text-sm` 17.5, `text-xs` 14, and the
    // pixel sizes (`text-[11px]`, `text-[10px]`) the body's 1.5.
    let (item, xs, detail) = (size * ITEM_EM, size * CONTROL_EM, size * DETAIL_EM);
    let sm = |weight: f32| style(item, weight).lh(item * LEADING_SM);
    let xs_on = |weight: f32| style(xs, weight).lh(xs * LEADING_XS);
    let caption_on = style(caption, REGULAR).lh(caption * LEADING_BODY);
    Fonts {
        body: style(size, REGULAR),
        small: style(size - SMALLER, REGULAR),
        item: sm(REGULAR),
        item_strong: sm(SEMIBOLD),
        control: xs_on(REGULAR),
        control_strong: xs_on(MEDIUM),
        control_bold: xs_on(SEMIBOLD),
        detail: style(detail, REGULAR).lh(detail * LEADING_BODY),
        name: style(size, MEDIUM),
        caption: caption_on,
        badge: style(size * BADGE_EM, SEMIBOLD),
        dialog_title: sm(MEDIUM),
        section: caption_on.tracking(caption * TRACKING_WIDE_EM),
        hint: style(caption, REGULAR).lh(caption * LEADING_RELAXED),
        mono_small: code(size - SMALLER),
        mono_control: code(size * CONTROL_EM),
        t: transcript(size, ui, mono),
    }
}

/// Line heights as the Tauri app's Tailwind classes set them, in ems of their own size.
const LEADING_XS: f32 = 4.0 / 3.0;
const LEADING_SM: f32 = 10.0 / 7.0;
const LEADING_PROSE: f32 = 12.0 / 7.0;
const LEADING_CODE: f32 = 5.0 / 3.0;
const LEADING_TABLE: f32 = 1.5;
const LEADING_BODY: f32 = 1.5;
const LEADING_NONE: f32 = 1.0;
const BOLD: f32 = 700.0;
const EXTRABOLD: f32 = 800.0;
/// `prose-sm`'s heading sizes and line heights over its 12.25 body: h1 2.143em on 1.2, h2 1.429em on 1.4, h3 1.286em on
/// 1.556, h4 1em on 1.429.
const H_EM: [f32; 4] = [15.0 / 7.0, 10.0 / 7.0, 9.0 / 7.0, 1.0];
const H_LEADING: [f32; 4] = [1.2, 1.4, 14.0 / 9.0, 10.0 / 7.0];
const H_WEIGHT: [f32; 4] = [EXTRABOLD, BOLD, SEMIBOLD, SEMIBOLD];
const PROSE_BOX_EM: f32 = 13.0 / 16.0;
const TICK_EM: f32 = 8.0 / 14.0;
const TRACKING_WIDER_EM: f32 = 0.05;
/// Figures at one width, so a count does not shift as it changes.
const TABULAR_NUMS: &str = "'tnum' 1";

fn transcript(size: f32, ui: Family, mono: Family) -> TranscriptFonts {
    let style = |points: f32, weight: f32| TextStyle::new(points, weight).family(ui);
    let code = |points: f32, weight: f32| TextStyle::new(points, weight).family(mono);
    let (item, xs, detail, caption) = (size * ITEM_EM, size * CONTROL_EM, size * DETAIL_EM, size * CAPTION_EM);
    let heading = [0, 1, 2, 3].map(|h| style(item * H_EM[h], H_WEIGHT[h]).lh(item * H_EM[h] * H_LEADING[h]));
    TranscriptFonts {
        prose: style(item, REGULAR).lh(item * LEADING_PROSE),
        heading,
        code_block: code(xs, REGULAR).lh(xs * LEADING_CODE),
        table: style(xs, REGULAR).lh(xs * LEADING_TABLE),
        prose_box: style(size * PROSE_BOX_EM, REGULAR).lh(size * PROSE_BOX_EM * LEADING_RELAXED),
        mono_body: code(xs, REGULAR).lh(xs * LEADING_XS),
        bubble: style(item, REGULAR).lh(item * LEADING_SM),
        meta: style(xs, REGULAR).lh(xs * LEADING_XS),
        meta_strong: style(xs, MEDIUM).lh(xs * LEADING_XS),
        tool_name: style(item, SEMIBOLD).lh(item * LEADING_SM),
        mono_item_strong: code(item, MEDIUM).lh(item * LEADING_SM),
        chip: style(detail, REGULAR).lh(xs * LEADING_XS),
        mono_chip: code(detail, REGULAR).lh(xs * LEADING_XS),
        narration: style(detail, REGULAR),
        caption_caps: style(caption, REGULAR).tracking(caption * TRACKING_WIDER_EM),
        detail_caps: style(detail, REGULAR).tracking(detail * TRACKING_WIDER_EM),
        tick: style(size * TICK_EM, BOLD).lh(size * TICK_EM * LEADING_NONE),
        glyph_line: style(size, REGULAR).lh(size * LEADING_BODY),
        tabular: TextStyle { features: TABULAR_NUMS, ..style(xs, REGULAR).lh(xs * LEADING_XS) },
    }
}

/// The UI font's (ascent − descent) / 2 per point of size (SF Pro's hhea metrics), which places a line's baseline.
const BASELINE_PER_POINT: f32 = 0.355;
/// Rune's line height when a style sets none.
const DEFAULT_LEADING: f32 = 1.25;

/// How far `small`'s first baseline sits above `big`'s when both lines start at one top: the padding that puts a small
/// label on a bigger body's baseline, as the Tauri app's `items-baseline` rows do (Rune rows align boxes, not text).
pub fn baseline_drop(small: TextStyle, big: TextStyle) -> f32 {
    let lh = |s: TextStyle| if s.line_height > 0.0 { s.line_height } else { s.size * DEFAULT_LEADING };
    // A line's baseline is half its leading plus the ascent: lh / 2 + (ascent − descent) / 2 × size.
    let baseline = |s: TextStyle| lh(s) / 2.0 + s.size * BASELINE_PER_POINT;
    (baseline(big) - baseline(small)).max(0.0)
}

pub fn space(density: Density) -> Space {
    let [xxs, xs, sm, md, lg, xl] = SPACE.map(|s| s * density.scale());
    Space { xxs, xs, sm, md, lg, xl }
}

/// A row-like height at `density`.
pub fn dense(points: f32, density: Density) -> f32 {
    (points * density.scale()).round()
}

/// A font Settings offers by name: its stored key, what the menu calls it, and the family it draws with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontPreset {
    pub key: &'static str,
    pub label: &'static str,
    pub family: Family,
}

const fn preset(key: &'static str, label: &'static str, family: Family) -> FontPreset {
    FontPreset { key, label, family }
}

/// Settings' UI fonts; any other stored value is a custom family name.
pub const UI_FONTS: [FontPreset; 3] = [
    preset("system", "System", Family::Sans),
    preset("inter", "Inter", Family::Named("Inter")),
    preset("helvetica", "Helvetica Neue", Family::Named("Helvetica Neue")),
];

/// Settings' Mono fonts; any other stored value is a custom family name, tried before Menlo.
pub const MONO_FONTS: [FontPreset; 5] = [
    preset("system", "System", Family::SystemMono),
    preset("menlo", "Menlo", Family::Named("Menlo")),
    preset("monaco", "Monaco", Family::Named("Monaco")),
    preset("jetbrains-mono", "JetBrains Mono", Family::Named("JetBrains Mono")),
    preset("fira-code", "Fira Code", Family::Named("Fira Code")),
];

/// The preset `setting` names, if it names one.
pub fn font_preset(presets: &[FontPreset], setting: &str) -> Option<FontPreset> {
    presets.iter().find(|p| p.key == setting).copied()
}

/// Settings' UI font: a preset, or a custom family (an empty one, just picked, draws as the system font).
pub fn ui_family(setting: &str) -> Family {
    match (font_preset(&UI_FONTS, setting), setting.trim()) {
        (Some(p), _) => p.family,
        (None, "") => Family::Sans,
        (None, custom) => Family::Named(intern(custom.to_owned())),
    }
}

/// Settings' Mono font: a preset, or a custom family tried before Menlo.
pub fn mono_family(setting: &str) -> Family {
    match (font_preset(&MONO_FONTS, setting), setting.trim()) {
        (Some(p), _) => p.family,
        (None, "") => Family::SystemMono,
        (None, custom) => Family::Named(intern(format!("\"{custom}\", Menlo"))),
    }
}

/// Rune names a family by `&'static str`; each distinct custom family is leaked once, so the leak is bounded by how
/// many families the user ever types.
fn intern(name: String) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(name.as_str()) {
        return known;
    }
    let leaked: &'static str = Box::leak(name.into_boxed_str());
    names.insert(leaked);
    leaked
}
