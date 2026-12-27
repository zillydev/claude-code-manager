//! Colours the transcript mixes from the palette, each a palette colour at some share over transparent: diff line tints, chip
//! borders, an answer's picked row, the Insight callout's rules, the mark lane's and find
//! ruler's ticks by role, and terminal output's styled runs.

use ccm_domain::ansi::{Ink, Run};
use ccm_domain::details::ToolTokenTier;
use rune::color::hex;
use rune::{Color, Span};

use super::opacity::{ANSI_DIM, DESCRIPTION};
use super::size;

use super::palette::Palette;

/// A status chip's border, on a tool card or a turn's blocks.
const CHIP_BORDER_ALPHA: f32 = 0.45;
/// Soft tinted fill for warning/danger tool-token chips.
const TOKEN_CHIP_FILL_ALPHA: f32 = 0.10;
/// An answered question's picked row and a question body's picked line.
const PICKED_ALPHA: f32 = 0.14;
const WAITING_ALPHA: f32 = 0.14;
const ASK_LINE_ALPHA: f32 = 0.12;
/// The ★ Insight callout's rules.
const INSIGHT_RULE_ALPHA: f32 = 0.5;
/// The composer's Interrupt pill under the pointer.
const DANGER_HOVER_ALPHA: f32 = 0.12;

impl Palette {
    /// A status chip's border in `tone`'s colour.
    pub fn chip_border(&self, status: ChipTone) -> Color {
        match status {
            ChipTone::Running => self.accent.alpha(CHIP_BORDER_ALPHA),
            ChipTone::Failed => self.danger.alpha(CHIP_BORDER_ALPHA),
            ChipTone::Completed => self.assistant.alpha(CHIP_BORDER_ALPHA),
            ChipTone::Other => self.border,
        }
    }

    /// A status chip's text.
    pub fn chip_ink(&self, status: ChipTone) -> Color {
        match status {
            ChipTone::Running => self.accent,
            ChipTone::Failed => self.danger,
            ChipTone::Completed => self.assistant,
            ChipTone::Other => self.muted,
        }
    }

    /// A count of the workers at work, amber once one of them waits.
    pub fn at_work(&self, waiting: bool) -> Color {
        if waiting { self.warning } else { self.working_text }
    }

    /// The one colour a workers count and its glyph share, muted while none is active.
    pub fn worker_count(&self, active: usize, waiting: usize) -> Color {
        if active > 0 { self.at_work(waiting > 0) } else { self.muted }
    }

    /// A worker's line in the popover while it waits for the user.
    pub fn waiting_row(&self) -> Color {
        self.warning.alpha(WAITING_ALPHA)
    }

    /// The composer's Interrupt pill: its border, as a failed chip's, and its fill under the pointer.
    pub fn interrupt_border(&self) -> Color {
        self.danger.alpha(CHIP_BORDER_ALPHA)
    }

    pub fn interrupt_hover(&self) -> Color {
        self.danger.alpha(DANGER_HOVER_ALPHA)
    }

    pub fn ask_picked(&self) -> Color {
        self.accent.alpha(PICKED_ALPHA)
    }

    /// An answer option's description after its label, softened (`opacity-75`).
    pub fn described(&self, c: Color) -> Color {
        c.alpha(c.a * DESCRIPTION)
    }

    pub fn ask_line(&self) -> Color {
        self.accent.alpha(ASK_LINE_ALPHA)
    }

    pub fn insight_rule(&self) -> Color {
        self.accent.alpha(INSIGHT_RULE_ALPHA)
    }

    /// A peer sender's colour: a session's in `user`, a teammate's team colour, anyone else's in `tool`.
    pub fn peer(&self, session: bool, team: Option<&str>) -> Color {
        if session {
            return self.user;
        }
        team.and_then(super::palette::team).unwrap_or(self.tool)
    }

    /// Mark lane ticks: a fork's, a bookmark's and where this fork began.
    pub fn mark_fork(&self) -> Color {
        self.accent
    }

    pub fn mark_bookmark(&self) -> Color {
        self.assistant
    }

    pub fn mark_origin(&self) -> Color {
        self.muted
    }

    /// The find ruler's tick for another match: the system tone.
    pub fn ruler_tick(&self) -> Color {
        self.warning
    }

    /// The ring round every ruler tick: the canvas, so a tick reads against it wherever it crosses the scroll thumb.
    pub fn ruler_ring(&self) -> Color {
        self.bg
    }

    /// An ANSI colour by its SGR index (0–15); out of range reads as the text colour.
    pub fn ansi(&self, index: usize) -> Color {
        self.ansi.get(index).copied().unwrap_or(self.text)
    }

    /// A terminal run's span over text drawn in `base`: inverse swaps the colours (a default foreground becomes `base`,
    /// a default background the tool body's), and dim fades both.
    pub fn term_span(&self, run: &Run, base: Color) -> Span {
        let s = run.style;
        let ink = |i: Ink| match i {
            Ink::Slot(n) => self.ansi(usize::from(n)),
            Ink::Rgb([r, g, b]) => hex(&format!("#{r:02x}{g:02x}{b:02x}")).unwrap_or(base),
        };
        let (fg, bg) = (s.fg.map(ink), s.bg.map(ink));
        let (fg, bg) = if s.inverse { (bg.unwrap_or(self.tool_body), Some(fg.unwrap_or(base))) } else { (fg.unwrap_or(base), bg) };
        let fade = |c: Color| if s.dim { c.alpha(c.a * ANSI_DIM) } else { c };
        let mut span = Span::new(run.start, run.end).color(fade(fg));
        if let Some(bg) = bg {
            span = span.bg(fade(bg), size::ZERO);
        }
        if s.bold {
            span = span.bold();
        }
        if s.italic {
            span = span.italic();
        }
        if s.underline {
            span = span.underline(fade(fg));
        }
        span
    }
}

/// The fill a clamped body's box draws on, which its fade ends in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    /// A tool's or task's body box.
    ToolBody,
    /// A compaction summary, a command's terminal output.
    Bg,
    /// A `!` command's output in its bubble.
    Surface,
}

impl Palette {
    pub fn ground(&self, g: Ground) -> Color {
        match g {
            Ground::ToolBody => self.tool_body,
            Ground::Bg => self.bg,
            Ground::Surface => self.surface,
        }
    }

    /// A clamp's fade over the cut: from clear to the box's fill.
    pub fn fade(&self, g: Ground) -> (Color, Color) {
        let c = self.ground(g);
        (c.alpha(FADE_CLEAR), c)
    }
}

/// Where a clamp's fade starts: the box's fill at no opacity.
const FADE_CLEAR: f32 = 0.0;

/// A chip's text and border colours together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    pub ink: Color,
    pub edge: Color,
}

impl Palette {
    /// A status chip's colours.
    pub fn status_pair(&self, status: ChipTone) -> Pair {
        Pair { ink: self.chip_ink(status), edge: self.chip_border(status) }
    }

    /// A plain chip: dim text in a border.
    pub fn plain_pair(&self) -> Pair {
        Pair { ink: self.muted, edge: self.border }
    }

    /// A slash command's `/name` pill over the prompt it carries.
    pub fn command_pair(&self) -> Pair {
        Pair { ink: self.accent, edge: self.chip_border(ChipTone::Running) }
    }

    /// A peer sender's chip, all in the sender's colour.
    pub fn peer_pair(&self, session: bool, team: Option<&str>) -> Pair {
        let c = self.peer(session, team);
        Pair { ink: c, edge: c }
    }

    /// A tool-call token chip's text, border, and optional tinted fill by severity tier.
    pub fn token_chip(&self, tier: ToolTokenTier) -> (Pair, Option<Color>) {
        match tier {
            ToolTokenTier::Small => (Pair { ink: self.dim, edge: self.border }, None),
            ToolTokenTier::Normal => (Pair { ink: self.muted, edge: self.border }, None),
            ToolTokenTier::Warning => {
                (Pair { ink: self.warning, edge: self.warning.alpha(CHIP_BORDER_ALPHA) }, Some(self.warning.alpha(TOKEN_CHIP_FILL_ALPHA)))
            }
            ToolTokenTier::Danger => {
                (Pair { ink: self.danger, edge: self.danger.alpha(CHIP_BORDER_ALPHA) }, Some(self.danger.alpha(TOKEN_CHIP_FILL_ALPHA)))
            }
        }
    }
}

/// What a status chip says, by colour: `in_progress`/`running`, `failed`, `completed`, anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipTone {
    Running,
    Failed,
    Completed,
    Other,
}

impl ChipTone {
    pub fn of(status: &str) -> ChipTone {
        match status {
            "in_progress" | "running" => ChipTone::Running,
            "failed" => ChipTone::Failed,
            "completed" => ChipTone::Completed,
            _ => ChipTone::Other,
        }
    }
}
