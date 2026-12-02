//! Every design value the views use: colours for both appearances, spacing, sizes, radii and type.
//! Views read these, never literals, so one edit here restyles the app.

use rune::tok::{TextStyle, radius, space, type_};
use rune::{Color, oklch, tok};

/// The window's opening and smallest sizes, in points.
pub const WINDOW: (f32, f32) = (960.0, 640.0);
pub const MIN_WINDOW: (f32, f32) = (640.0, 420.0);

pub mod spacing {
    use super::space;

    pub const XS: f32 = space::S1;
    pub const SM: f32 = space::S2;
    pub const MD: f32 = space::S3;
    pub const LG: f32 = 16.0;
}

pub mod radii {
    use super::radius;

    pub const CONTROL: f32 = radius::SM;
    pub const CARD: f32 = radius::MD;
}

pub mod size {
    /// The session list's width beside the detail pane.
    pub const LIST_W: f32 = 320.0;
    /// The height the list-changes diff gets; it scrolls inside it.
    pub const DIFF_H: f32 = 180.0;
    pub const BORDER: f32 = 1.0;
    /// A flex child's minimum, so a scrolling pane can shrink below its content.
    pub const ZERO: f32 = 0.0;
    /// `grow` weight for the pane that takes the remaining room.
    pub const FILL: f32 = 1.0;
}

pub mod font {
    use super::{TextStyle, type_};

    pub const BODY: TextStyle = type_::BODY;
    pub const LABEL: TextStyle = type_::LABEL;
    pub const TITLE: TextStyle = type_::TITLE;
    pub const CAPTION: TextStyle = type_::MONO_CAPTION.mono();
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color,
    pub card: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub control: Color,
    pub selected: Color,
    /// A running or waiting session, and the notice a blocked close shows.
    pub busy: Color,
}

/// Which palette colour a text takes, for views that pick one by meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Text,
    Muted,
    Busy,
}

impl Palette {
    pub fn tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Text => self.text,
            Tone::Muted => self.muted,
            Tone::Busy => self.busy,
        }
    }
}

pub fn palette(dark: bool) -> Palette {
    let t = tok::theme(dark);
    Palette {
        bg: t.bg,
        card: t.card,
        border: t.card_border,
        text: t.text,
        muted: t.text_secondary,
        control: t.control_off,
        selected: t.press,
        busy: if dark { oklch(0.75, 0.15, 65.0) } else { oklch(0.58, 0.16, 55.0) },
    }
}

/// rune-kit's tokens for the Markdown and diff views.
pub fn kit(dark: bool) -> rune_kit::Kit {
    rune_kit::Kit::neutral(dark)
}
