//! The composer's action buttons (their `role`s), its placeholder and the toolbar's context figure. While a turn runs
//! and the box has text, Queue is the primary pill and Interrupt and Steer sit beside it. A role is read when the press
//! starts (`pressed`), so a press that began on Stop stops even if a keystroke turned the button into Queue before it
//! ended.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{HostPhase, RunState, SendMode};
use ccm_domain::details::compact_tokens;

use super::card::Answering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Send,
    Stop,
    /// Wait for the whole running turn, then run (Enter).
    Queue,
    /// Join the running turn at its next model step (⌘Enter).
    Steer,
    /// Stop the running turn and run next, ahead of the queue (⌃Enter).
    Interrupt,
    Answer,
}

impl Role {
    /// What a send through this role does mid-turn; none for a role that sends nothing.
    pub fn mode(self) -> Option<SendMode> {
        match self {
            Role::Send | Role::Queue => Some(SendMode::Queue),
            Role::Steer => Some(SendMode::Steer),
            Role::Interrupt => Some(SendMode::Interrupt),
            Role::Stop | Role::Answer => None,
        }
    }
}

/// What the button shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    ArrowUp,
    /// A filled square, on the inverted round button.
    Square,
    /// After a pill's label: ⏎.
    CornerDownLeft,
    /// A compact pane's Interrupt.
    Zap,
    /// A compact pane's Steer.
    TurnRight,
}

/// How a button draws beside the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The accent fill: Send, Queue, Answer.
    Primary,
    /// The inverted round Stop.
    Inverted,
    /// A bordered pill: Steer.
    Ghost,
    /// A bordered pill in the danger tone: Interrupt.
    Danger,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub role: Role,
    /// A pill's words; Send, Stop and a compact pane's side buttons are round and show only their glyph.
    pub label: Option<String>,
    pub glyph: Glyph,
    /// The shortcut a labelled side pill names after its label (`⌘↵`).
    pub keys: Option<&'static str>,
    pub tooltip: String,
    pub enabled: bool,
    pub look: Look,
}

/// A turn runs or the host is starting: what a send would queue behind.
pub fn running(phase: HostPhase, run: RunState) -> bool {
    run != RunState::Idle || phase == HostPhase::Starting
}

/// The primary button's role.
pub fn role(running: bool, has_text: bool, answering: Option<&Answering>) -> Role {
    match (answering, running, has_text) {
        (Some(a), _, _) => {
            if a.ready {
                Role::Answer
            } else {
                Role::Stop
            }
        }
        (None, true, true) => Role::Queue,
        (None, true, false) => Role::Stop,
        (None, false, _) => Role::Send,
    }
}

/// The primary button for `role`; Send is disabled over an empty box.
pub fn button(role: Role, has_text: bool, answering: Option<&Answering>) -> Button {
    let pill = |label: &str| Button {
        role,
        label: Some(label.to_owned()),
        glyph: Glyph::CornerDownLeft,
        keys: None,
        tooltip: format!("{label} (Enter)"),
        enabled: true,
        look: Look::Primary,
    };
    let round =
        |glyph, tooltip: &str, enabled, look| Button { role, label: None, glyph, keys: None, tooltip: tooltip.into(), enabled, look };
    match role {
        Role::Send => round(Glyph::ArrowUp, "Send (Enter)", has_text, Look::Primary),
        Role::Stop => round(Glyph::Square, "Stop (Esc)", true, Look::Inverted),
        Role::Queue => pill("Queue"),
        Role::Steer | Role::Interrupt => side(role, false),
        Role::Answer => pill(answering.map_or("Answer", |a| a.label.as_str())),
    }
}

/// The buttons beside Queue, left to right: Interrupt, then Steer where the CLI `steers`; their glyphs alone in a
/// `compact` pane. None beside any other role.
pub fn beside(primary: Role, steers: bool, compact: bool) -> Vec<Button> {
    if primary != Role::Queue {
        return Vec::new();
    }
    let steer = steers.then(|| side(Role::Steer, compact));
    std::iter::once(side(Role::Interrupt, compact)).chain(steer).collect()
}

/// Interrupt or Steer: labelled with its shortcut, or its glyph alone in a `compact` pane.
fn side(role: Role, compact: bool) -> Button {
    let (label, keys, glyph, tooltip, look) = match role {
        Role::Interrupt => ("Interrupt", "⌃↵", Glyph::Zap, "Interrupt and send now (⌃Enter)", Look::Danger),
        _ => ("Steer", "⌘↵", Glyph::TurnRight, "Steer the running reply (⌘Enter)", Look::Ghost),
    };
    let (label, keys) = if compact { (None, None) } else { (Some(label.to_owned()), Some(keys)) };
    Button { role, label, glyph, keys, tooltip: tooltip.to_owned(), enabled: true, look }
}

/// The role a press acts on: the one under the pointer when it went down, else the current one.
pub fn pressed(down: Option<Role>, now: Role) -> Role {
    down.unwrap_or(now)
}

/// The box's placeholder: a waiting card's, else what Enter would do. Short enough never to wrap in a narrow pane, so
/// the box keeps its height as a turn starts and ends; the pills beside Queue name Steer and Interrupt.
pub fn placeholder(provider: Provider, running: bool, answering: Option<&Answering>) -> String {
    let w = provider.who();
    match (answering, running) {
        (Some(a), _) => a.placeholder.clone(),
        (None, true) => format!("Message {w} — Enter queues…"),
        (None, false) => format!("Message {w}…"),
    }
}

pub const CONTEXT_TOOLTIP: &str = "Tokens of context this session uses";

/// The toolbar's context figure, `347k context`; a narrow pane keeps only the figure.
pub fn context_label(tokens: u64, narrow: bool) -> String {
    let count = compact_tokens(tokens);
    if narrow { count } else { format!("{count} context") }
}

#[cfg(test)]
mod tests;
