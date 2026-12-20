//! The composer's action buttons (their `role`s), its placeholder and the toolbar's context figure. While a turn runs
//! and the box has text, Steer is the primary pill (Queue when the CLI cannot steer) and Interrupt and Queue sit beside
//! it. A role is read when the press starts (`pressed`), so a press that began on Stop stops even if a keystroke turned
//! the button into Steer before it ended.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{HostPhase, RunState, SendMode};
use ccm_domain::details::compact_tokens;

use super::card::Answering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Send,
    Stop,
    /// Join the running turn at its next model step (Enter).
    Steer,
    /// Wait for the whole running turn, then run (⌘Enter, or Enter when the CLI cannot steer).
    Queue,
    /// Stop the running turn and run next, ahead of the queue (⌃Enter).
    Interrupt,
    Answer,
}

impl Role {
    /// What a send through this role does mid-turn; none for a role that sends nothing.
    pub fn mode(self) -> Option<SendMode> {
        match self {
            Role::Send | Role::Steer => Some(SendMode::Steer),
            Role::Queue => Some(SendMode::Queue),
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
    /// A compact pane's Queue.
    ListPlus,
}

/// How a button draws beside the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The accent fill: Send, Steer, Queue (when primary), Answer.
    Primary,
    /// The inverted round Stop.
    Inverted,
    /// A bordered pill: Queue.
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

/// A turn runs or the host is starting: what a send would join or queue behind.
pub fn running(phase: HostPhase, run: RunState) -> bool {
    run != RunState::Idle || phase == HostPhase::Starting
}

/// The primary button's role.
pub fn role(running: bool, has_text: bool, steers: bool, answering: Option<&Answering>) -> Role {
    match (answering, running, has_text) {
        (Some(a), _, _) => {
            if a.ready {
                Role::Answer
            } else {
                Role::Stop
            }
        }
        (None, true, true) => {
            if steers {
                Role::Steer
            } else {
                Role::Queue
            }
        }
        (None, true, false) => Role::Stop,
        (None, false, _) => Role::Send,
    }
}

/// The primary button for `role`; Send is disabled over an empty box.
pub fn button(role: Role, has_text: bool, answering: Option<&Answering>) -> Button {
    let pill = |label: &str, tooltip: String| Button {
        role,
        label: Some(label.to_owned()),
        glyph: Glyph::CornerDownLeft,
        keys: None,
        tooltip,
        enabled: true,
        look: Look::Primary,
    };
    let round =
        |glyph, tooltip: &str, enabled, look| Button { role, label: None, glyph, keys: None, tooltip: tooltip.into(), enabled, look };
    match role {
        Role::Send => round(Glyph::ArrowUp, "Send (Enter)", has_text, Look::Primary),
        Role::Stop => round(Glyph::Square, "Stop (Esc)", true, Look::Inverted),
        Role::Steer => pill("Steer", "Steer the running reply (Enter)".into()),
        Role::Queue => pill("Queue", "Queue (Enter)".into()),
        Role::Interrupt => side(role, false),
        Role::Answer => {
            let label = answering.map_or("Answer", |a| a.label.as_str());
            pill(label, format!("{label} (Enter)"))
        }
    }
}

/// The buttons beside Steer (or Queue when the CLI cannot steer), left to right: Interrupt, then Queue beside Steer;
/// their glyphs alone in a `compact` pane. None beside any other role.
pub fn beside(primary: Role, compact: bool) -> Vec<Button> {
    match primary {
        Role::Steer => vec![side(Role::Interrupt, compact), side(Role::Queue, compact)],
        Role::Queue => vec![side(Role::Interrupt, compact)],
        _ => Vec::new(),
    }
}

/// Interrupt or Queue: labelled with its shortcut, or its glyph alone in a `compact` pane.
fn side(role: Role, compact: bool) -> Button {
    let (label, keys, glyph, tooltip, look) = match role {
        Role::Interrupt => ("Interrupt", "⌃↵", Glyph::Zap, "Interrupt and send now (⌃Enter)", Look::Danger),
        _ => ("Queue", "⌘↵", Glyph::ListPlus, "Queue behind the running reply (⌘Enter)", Look::Ghost),
    };
    let (label, keys) = if compact { (None, None) } else { (Some(label.to_owned()), Some(keys)) };
    Button { role, label, glyph, keys, tooltip: tooltip.to_owned(), enabled: true, look }
}

/// The role a press acts on: the one under the pointer when it went down, else the current one.
pub fn pressed(down: Option<Role>, now: Role) -> Role {
    down.unwrap_or(now)
}

/// The box's placeholder: a waiting card's, else who answers. The same mid-turn, so the box never changes height as a
/// turn starts and ends; the pills beside Steer name Interrupt and Queue.
pub fn placeholder(provider: Provider, answering: Option<&Answering>) -> String {
    answering.map_or_else(|| format!("Message {}…", provider.who()), |a| a.placeholder.clone())
}

pub const CONTEXT_TOOLTIP: &str = "Tokens of context this session uses";

/// The toolbar's context figure, `347k context`; a narrow pane keeps only the figure.
pub fn context_label(tokens: u64, narrow: bool) -> String {
    let count = compact_tokens(tokens);
    if narrow { count } else { format!("{count} context") }
}

#[cfg(test)]
mod tests;
