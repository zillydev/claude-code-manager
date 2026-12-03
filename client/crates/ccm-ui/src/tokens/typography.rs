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
const MEDIUM: f32 = 500.0;
const SEMIBOLD: f32 = 600.0;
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
    Fonts {
        body: style(size, REGULAR),
        small: style(size - SMALLER, REGULAR),
        item: style(size * ITEM_EM, REGULAR),
        item_strong: style(size * ITEM_EM, SEMIBOLD),
        control: style(size * CONTROL_EM, REGULAR),
        control_strong: style(size * CONTROL_EM, MEDIUM),
        control_bold: style(size * CONTROL_EM, SEMIBOLD),
        detail: style(size * DETAIL_EM, REGULAR),
        name: style(size, MEDIUM),
        caption: style(caption, REGULAR),
        badge: style(size * BADGE_EM, SEMIBOLD),
        dialog_title: style(size * ITEM_EM, MEDIUM),
        section: style(caption, REGULAR).tracking(caption * TRACKING_WIDE_EM),
        hint: style(caption, REGULAR).lh(caption * LEADING_RELAXED),
        mono_small: code(size - SMALLER),
        mono_control: code(size * CONTROL_EM),
    }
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
