//! The GitHub Dark and Light themes, by role, and `Tone`:
//! how views name a text colour by meaning. Every colour the views draw comes from here.

use std::sync::LazyLock;

use rune::Color;
use rune::color::hex;

/// One appearance's colours, by role.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// The main pane's canvas, the sort header's band and a bordered control's fill.
    pub bg: Color,
    /// The sidebar, the session header's band and cards.
    pub surface: Color,
    /// Menus, popovers and dialogs.
    pub raised: Color,
    /// Text fields.
    pub inset: Color,
    /// Under a script's output: past the canvas, so it reads as another program's.
    pub terminal: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub dim: Color,
    pub accent: Color,
    /// Text on an accent fill.
    pub on_accent: Color,
    /// The fills `on_accent` text sits on (a primary or destructive button, a chosen segment): `accent` and `danger`
    /// are foreground tones, too light in GitHub Dark for white text.
    pub accent_emphasis: Color,
    pub danger_emphasis: Color,
    /// A primary button under the pointer (`brightness-110` over `accent_emphasis`).
    pub accent_emphasis_hover: Color,
    /// An accent fill under the pointer.
    pub on_accent_hover: Color,
    /// The open session's row (the accent at 16%).
    pub selection: Color,
    /// A picked row in the sessions list (the accent at 9%).
    pub picked: Color,
    /// A quieter accent for a row's fork count, opaque so it reads at AA contrast on every row's ground.
    pub accent_soft: Color,
    /// Selected text, in a field or a selectable value; visible on every surface of its appearance.
    pub text_selection: Color,
    /// Selected text in the composer box (the accent at 35%).
    pub composer_selection: Color,
    /// A control or row under the pointer, and the selected sidebar tab.
    pub hover: Color,
    /// The row a menu's keys are on (the model panel, `+ New`'s folders): a step past `hover`, so the keyboard's place
    /// reads against a popup's raised ground; `highlight_muted` keeps a dim line on it at AA contrast.
    pub highlight: Color,
    pub highlight_muted: Color,
    /// A scroll bar's thumb at rest and under the pointer.
    pub scroll_thumb: Color,
    pub scroll_thumb_hover: Color,
    pub danger: Color,
    pub warning: Color,
    /// A CLI mid-turn: the running dot and the Open tab's badge, Tailwind's green-500 in both appearances.
    pub working: Color,
    /// `working` as text, darkened in Light until it reads at AA contrast on every row's ground.
    pub working_text: Color,
    /// Only background tasks or detached work running with no active foreground turn: cyan/teal in both appearances.
    pub background: Color,
    /// No colour: a border kept only so its `hover_border` can show (the task panel's Stop).
    pub clear: Color,
    /// Text on a `working` fill: dark, as white on the bright green reads at barely 2:1.
    pub on_working: Color,
    pub scrim: Color,
    pub shadow: Color,
    /// Transcript roles: who wrote a message.
    pub user: Color,
    pub assistant: Color,
    /// Under a find hit's matched text: the system tone at 35%.
    pub match_bg: Color,
    /// Tag chips whose stored colour does not parse, picked by the tag's name.
    pub tags: [Color; 8],
    /// A tool's name and chevron, a tool input's rule, `$` and a `!` command.
    pub tool: Color,
    /// A tool body's fill: the canvas in GitHub Dark, the hover grey in Light (`--color-tool-result-bg`).
    pub tool_body: Color,
    /// A narration's `· summary` (`--color-thinking`).
    pub thinking: Color,
    /// In-session find's current match: its fill and the text on it.
    pub find_active: Color,
    pub find_active_text: Color,
    /// The find ruler's tick for the current match: the find colour, darker in Light so it reads on the canvas.
    pub ruler_current: Color,
    /// The transcript's scroll thumb: the dim text at 40%, 65% under the pointer.
    pub thumb: Color,
    pub thumb_hover: Color,
    /// The lineage tree's backdrop (black at 50%), the image lightbox's (black at 80%) and the chat keys sheet's
    /// (black at 30%).
    pub scrim_dim: Color,
    pub scrim_dark: Color,
    pub scrim_faint: Color,
    /// The small shadow under a jump button (`shadow-md`) and the lightbox image's (`shadow-2xl`).
    pub shadow_small: Color,
    pub shadow_deep: Color,
    /// Highlighted code's colours, by token kind.
    pub syn: Syntax,
    /// The 16 ANSI colours in SGR order (black … bright white), indexed by an SGR colour number.
    pub ansi: [Color; 16],
}

/// Code colours by role.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Syntax {
    pub keyword: Color,
    pub func: Color,
    pub string: Color,
    pub comment: Color,
    pub constant: Color,
    pub tag: Color,
}

/// Which palette colour a text takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Text,
    Muted,
    Accent,
    Danger,
    Warning,
    /// A tool's name and chevron.
    Tool,
    /// A reply's role, and what is finished.
    Assistant,
}

impl Palette {
    pub fn tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Text => self.text,
            Tone::Muted => self.muted,
            Tone::Accent => self.accent,
            Tone::Danger => self.danger,
            Tone::Warning => self.warning,
            Tone::Tool => self.tool,
            Tone::Assistant => self.assistant,
        }
    }

    /// The fill under `on_accent` text in `tone`: the emphasis variant of an accent or danger tone.
    pub fn emphasis(&self, tone: Tone) -> Color {
        match tone {
            Tone::Accent => self.accent_emphasis,
            Tone::Danger => self.danger_emphasis,
            other => self.tone(other),
        }
    }

    /// A find card's role label: the user's in `user`, anyone else's in `assistant`.
    pub fn role(&self, role: &str) -> Color {
        if role == "user" { self.user } else { self.assistant }
    }

    /// A tag's chip colour: its stored `#rrggbb`, else one of `tags` chosen by its name.
    pub fn tag(&self, stored: &str, name: &str) -> Color {
        hex(stored).unwrap_or_else(|| {
            let at = name.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(usize::from(b)));
            self.tags[at % self.tags.len()]
        })
    }

    /// A tag's name and × on its chip: the tag's hue, lightened in GitHub Dark or darkened in Light until it reads at
    /// AA contrast on its chip over every ground a chip sits on (the surfaces, a hovered, picked or open row). A stored
    /// colour is any `#rrggbb`, so its ink is found, not listed.
    pub fn tag_ink(&self, tag: Color) -> Color {
        let fill = self.tag_fill(tag);
        let rows = [self.selection, self.picked].map(|tint| drawn_over(tint, self.surface));
        let grounds = [self.surface, self.raised, self.bg, self.hover, self.highlight, rows[0], rows[1]].map(|g| drawn_over(fill, g));
        let [l, a, b, _] = tag.to_oklab();
        let step = if self.dark { TAG_INK_STEP } else { -TAG_INK_STEP };
        (0..=TAG_INK_STEPS)
            .map(|i| Color::from_oklab([(l + step * i as f32).clamp(0.0, 1.0), a, b, 1.0]))
            .find(|ink| grounds.iter().all(|g| contrast(*ink, *g) >= AA_TEXT + TAG_INK_MARGIN))
            .unwrap_or(self.text)
    }

    /// A dim line's ink on a row the keyboard is on (`lit`) or not.
    pub fn muted_on(&self, lit: bool) -> Color {
        if lit { self.highlight_muted } else { self.muted }
    }

    /// A tag chip's fill under its text.
    pub fn tag_fill(&self, tag: Color) -> Color {
        tag.alpha(TAG_FILL_ALPHA)
    }

    /// A tag chip's border.
    pub fn tag_border(&self, tag: Color) -> Color {
        tag.alpha(TAG_BORDER_ALPHA)
    }
}

/// A tag chip: its colour at 12% under the name and 40% round it.
const TAG_FILL_ALPHA: f32 = 0.12;
const TAG_BORDER_ALPHA: f32 = 0.4;
/// How far a tag's ink moves in OKLab lightness per try, and at most how many tries (the whole range).
const TAG_INK_STEP: f32 = 0.01;
const TAG_INK_STEPS: u16 = 100;
/// Contrast to spare past AA, so the drawn ink's 8-bit rounding never takes it under.
const TAG_INK_MARGIN: f32 = 0.1;

/// WCAG AA's least contrast for text, and for a mark that is not text (a ruler tick).
pub const AA_TEXT: f32 = 4.5;
pub const AA_MARK: f32 = 3.0;

/// WCAG's contrast ratio between two opaque colours (Rune's are linear sRGB, so luminance is a weighted sum).
pub fn contrast(a: Color, b: Color) -> f32 {
    let (hi, lo) = (a.luminance().max(b.luminance()), a.luminance().min(b.luminance()));
    (hi + 0.05) / (lo + 0.05)
}

/// `top` composited on opaque `ground` as Rune's gamma-space (`srgb_blend`) targets draw it.
pub fn drawn_over(top: Color, ground: Color) -> Color {
    let [r, g, b, _] = rune::color::over(top.premul_srgb(1.0), ground.premul_srgb(1.0));
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    c(&format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)))
}

/// A Primer hex; every one below is well formed, so the fallback never draws.
fn c(s: &str) -> Color {
    hex(s).unwrap_or(Color::BLACK)
}

static DARK: LazyLock<Palette> = LazyLock::new(|| Palette {
    dark: true,
    bg: c("#0d1117"),
    surface: c("#161b22"),
    raised: c("#161b22"),
    inset: c("#0d1117"),
    terminal: c("#010409"),
    border: c("#30363d"),
    text: c("#c9d1d9"),
    muted: c("#8b949e"),
    dim: c("#6e7681"),
    accent: c("#58a6ff"),
    on_accent: c("#ffffff"),
    accent_emphasis: c("#1f6feb"),
    danger_emphasis: c("#da3633"),
    accent_emphasis_hover: c("#227aff"),
    on_accent_hover: c("#ffffff1a"),
    selection: c("#58a6ff29"),
    picked: c("#58a6ff17"),
    accent_soft: c("#5a9fea"),
    text_selection: c("#388bfd66"),
    composer_selection: c("#58a6ff59"),
    hover: c("#1c2128"),
    highlight: c("#242a33"),
    highlight_muted: c("#8b949e"),
    scroll_thumb: c("#6e768166"),
    scroll_thumb_hover: c("#8b949e99"),
    danger: c("#f85149"),
    warning: c("#d29922"),
    working: c("#00c950"),
    working_text: c("#00c950"),
    background: c("#39c5cf"),
    clear: Color::TRANSPARENT,
    on_working: c("#0d1117"),
    scrim: c("#010409b3"),
    shadow: c("#010409cc"),
    user: c("#79c0ff"),
    assistant: c("#7ee787"),
    match_bg: c("#d2992259"),
    tags: ["#f85149", "#db6d28", "#d29922", "#3fb950", "#39c5cf", "#58a6ff", "#a371f7", "#db61a2"].map(c),
    tool: c("#d2a8ff"),
    tool_body: c("#0d1117"),
    thinking: c("#484f58"),
    find_active: c("#f0883e"),
    find_active_text: c("#0d1117"),
    ruler_current: c("#f0883e"),
    thumb: c("#8b949e66"),
    thumb_hover: c("#8b949ea6"),
    scrim_dim: c("#00000080"),
    scrim_dark: c("#000000cc"),
    scrim_faint: c("#0000004d"),
    shadow_small: c("#0000001a"),
    shadow_deep: c("#00000040"),
    syn: Syntax {
        keyword: c("#ff7b72"),
        func: c("#d2a8ff"),
        string: c("#a5d6ff"),
        comment: c("#8b949e"),
        constant: c("#79c0ff"),
        tag: c("#7ee787"),
    },
    ansi: [
        "#484f58", "#ff7b72", "#3fb950", "#d29922", "#58a6ff", "#bc8cff", "#39c5cf", "#b1bac4", "#6e7681", "#ffa198", "#56d364", "#e3b341",
        "#79c0ff", "#d2a8ff", "#56d4dd", "#f0f6fc",
    ]
    .map(c),
});

static LIGHT: LazyLock<Palette> = LazyLock::new(|| Palette {
    dark: false,
    bg: c("#ffffff"),
    surface: c("#f6f8fa"),
    raised: c("#f6f8fa"),
    inset: c("#ffffff"),
    terminal: c("#f6f8fa"),
    border: c("#d0d7de"),
    text: c("#1f2328"),
    muted: c("#656d76"),
    dim: c("#6e7781"),
    accent: c("#0969da"),
    on_accent: c("#ffffff"),
    accent_emphasis: c("#0969da"),
    danger_emphasis: c("#cf222e"),
    accent_emphasis_hover: c("#0a74f0"),
    on_accent_hover: c("#ffffff1a"),
    selection: c("#0969da29"),
    picked: c("#0969da17"),
    accent_soft: c("#0a5cc2"),
    text_selection: c("#0969da40"),
    composer_selection: c("#0969da59"),
    hover: c("#eaeef2"),
    highlight: c("#e3e8ed"),
    highlight_muted: c("#59636e"),
    scroll_thumb: c("#8c959f66"),
    scroll_thumb_hover: c("#6e7781aa"),
    danger: c("#cf222e"),
    warning: c("#9a6700"),
    working: c("#00c950"),
    working_text: c("#116329"),
    background: c("#1b7c83"),
    clear: Color::TRANSPARENT,
    on_working: c("#1f2328"),
    scrim: c("#1f232866"),
    shadow: c("#1f232833"),
    user: c("#0550ae"),
    assistant: c("#1a7f37"),
    match_bg: c("#9a670059"),
    tags: ["#cf222e", "#bc4c00", "#9a6700", "#1a7f37", "#1b7c83", "#0969da", "#8250df", "#bf3989"].map(c),
    tool: c("#8250df"),
    tool_body: c("#eaeef2"),
    thinking: c("#afb8c1"),
    find_active: c("#fb8f44"),
    find_active_text: c("#1f2328"),
    ruler_current: c("#bc4c00"),
    thumb: c("#656d7666"),
    thumb_hover: c("#656d76a6"),
    scrim_dim: c("#00000080"),
    scrim_dark: c("#000000cc"),
    scrim_faint: c("#0000004d"),
    shadow_small: c("#0000001a"),
    shadow_deep: c("#00000040"),
    syn: Syntax {
        keyword: c("#cf222e"),
        func: c("#8250df"),
        string: c("#0a3069"),
        comment: c("#6e7781"),
        constant: c("#0550ae"),
        tag: c("#116329"),
    },
    ansi: [
        "#24292f", "#cf222e", "#116329", "#4d2d00", "#0969da", "#8250df", "#1b7c83", "#6e7781", "#57606a", "#a40e26", "#1a7f37", "#633c01",
        "#218bff", "#a475f9", "#3192aa", "#8c959f",
    ]
    .map(c),
});

/// GitHub Dark or GitHub Light.
pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

/// An agent team's colours, the same in both appearances, by the name a teammate's config gives.
const TEAM: [(&str, &str); 8] = [
    ("red", "#f85149"),
    ("blue", "#58a6ff"),
    ("green", "#7ee787"),
    ("yellow", "#d29922"),
    ("purple", "#d2a8ff"),
    ("orange", "#ffa657"),
    ("pink", "#f778ba"),
    ("cyan", "#76e3ea"),
];

/// A teammate's team colour by name; `None` for a name the team palette lacks.
pub fn team(name: &str) -> Option<Color> {
    TEAM.iter().find(|(n, _)| n.eq_ignore_ascii_case(name.trim())).map(|(_, hex)| c(hex))
}
