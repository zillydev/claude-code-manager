//! The composer's one action button (`Composer.tsx` `buttonRole`), its placeholder and the toolbar's context figure.
//! The role is read when the press starts (`pressed`), so a press that began on Stop stops even if a keystroke turned
//! the button into Queue before it ended.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{HostPhase, RunState};

use super::card::Answering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Send,
    Stop,
    /// Claude queues a mid-turn prompt (and an Agy older than 1.5 holds it until the turn ends).
    Queue,
    /// Agy from 1.5 steers the running turn with it.
    Steer,
    Answer,
}

/// What the button shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    ArrowUp,
    /// A filled square, on the inverted round button.
    Square,
    /// After a pill's label: ⏎.
    CornerDownLeft,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub role: Role,
    /// A pill's words; Send and Stop are round and show only their glyph.
    pub label: Option<String>,
    pub glyph: Glyph,
    pub tooltip: String,
    pub enabled: bool,
}

/// A turn runs or the host is starting: what a send would queue behind.
pub fn running(phase: HostPhase, run: RunState) -> bool {
    run != RunState::Idle || phase == HostPhase::Starting
}

/// The button's role. `steers`: the CLI takes a mid-turn prompt into the running turn (`Capabilities.writes_mid_turn`
/// on Agy).
pub fn role(running: bool, has_text: bool, answering: Option<&Answering>, steers: bool) -> Role {
    match (answering, running, has_text) {
        (Some(a), _, _) => {
            if a.ready {
                Role::Answer
            } else {
                Role::Stop
            }
        }
        (None, true, true) if steers => Role::Steer,
        (None, true, true) => Role::Queue,
        (None, true, false) => Role::Stop,
        (None, false, _) => Role::Send,
    }
}

/// The button for `role`; Send is disabled over an empty box.
pub fn button(role: Role, has_text: bool, answering: Option<&Answering>) -> Button {
    let pill = |label: &str| Button {
        role,
        label: Some(label.to_owned()),
        glyph: Glyph::CornerDownLeft,
        tooltip: format!("{label} (Enter)"),
        enabled: true,
    };
    match role {
        Role::Send => Button { role, label: None, glyph: Glyph::ArrowUp, tooltip: "Send (Enter)".into(), enabled: has_text },
        Role::Stop => Button { role, label: None, glyph: Glyph::Square, tooltip: "Stop (Esc)".into(), enabled: true },
        Role::Queue => pill("Queue"),
        Role::Steer => pill("Steer"),
        Role::Answer => pill(answering.map_or("Answer", |a| a.label.as_str())),
    }
}

/// The role a press acts on: the one under the pointer when it went down, else the current one.
pub fn pressed(down: Option<Role>, now: Role) -> Role {
    down.unwrap_or(now)
}

/// The box's placeholder: a waiting card's, else what a send would do.
pub fn placeholder(provider: Provider, running: bool, steers: bool, answering: Option<&Answering>) -> String {
    let w = provider.who();
    match (answering, running, steers) {
        (Some(a), _, _) => a.placeholder.clone(),
        (None, true, true) => format!("Message {w} — it will steer the reply…"),
        (None, true, false) => format!("Message {w} — it will be queued…"),
        (None, false, _) => format!("Message {w}…"),
    }
}

pub const CONTEXT_TOOLTIP: &str = "Tokens of context this session uses";

/// The toolbar's context figure, `347k context`; a narrow pane keeps only the figure.
pub fn context_label(tokens: u64, narrow: bool) -> String {
    if narrow { compact_num(tokens) } else { format!("{} context", compact_num(tokens)) }
}

/// `950`, `1.2k`, `30k`, `1.5M`: one decimal under ten thousand and in millions, a trailing `.0` dropped.
pub fn compact_num(n: u64) -> String {
    let tenths = |unit: u64| (n * 10 + unit / 2) / unit;
    let decimal =
        |t: u64, suffix: &str| if t.is_multiple_of(10) { format!("{}{suffix}", t / 10) } else { format!("{}.{}{suffix}", t / 10, t % 10) };
    match n {
        0..1_000 => n.to_string(),
        1_000..10_000 => decimal(tenths(1_000), "k"),
        10_000..1_000_000 => format!("{}k", (n + 500) / 1_000),
        _ => decimal(tenths(1_000_000), "M"),
    }
}

#[cfg(test)]
mod tests;
