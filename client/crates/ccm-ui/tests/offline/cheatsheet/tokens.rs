//! The one module where colour and size literals live.
use rune::{Color, Spring, TextStyle, oklch, tok};

pub mod space {
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const SM: f32 = rune::tok::space::S2;
    pub const MD: f32 = rune::tok::space::S3;
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const LG: f32 = rune::tok::space::S6;
}
pub mod size {
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const ROW_ESTIMATE: f32 = 48.0;
    pub const WINDOW: (f32, f32) = (1280.0, 800.0);
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const PANE: (f32, f32) = (480.0, 320.0);
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const MENU_GAP: f32 = 4.0;
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const ZERO: f32 = 0.0;
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const FILL: f32 = 1.0;
}
pub mod type_ {
    use rune::TextStyle;
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0);
    pub const TITLE: TextStyle = TextStyle::new(15.0, 600.0);
    pub const CODE: TextStyle = TextStyle::new(12.0, 400.0).mono();
}
#[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
pub const SNAP: Spring = tok::motion::SNAPPY;

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    #[expect(dead_code, reason = "quoted in docs/rune-cheatsheet.md, never called")]
    pub running: Color,
}
pub fn palette(dark: bool) -> Palette {
    let t = tok::theme(dark);
    Palette { bg: t.bg, text: t.text, muted: t.text_secondary, accent: tok::accent(0, dark), running: oklch(0.72, 0.17, 150.0) }
}
pub fn code_font() -> TextStyle {
    type_::CODE
}
