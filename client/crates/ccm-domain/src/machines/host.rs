//! The unified host & turn lifecycle, for both CLIs:
//!
//! - [`HostRegistry`]: one host per session app-wide. Windows claim a session's host (spawn lazily on the first send,
//!   reuse their own, busy when another window owns it, wait while the old one is torn down), every spawn gets a new
//!   generation, and the registry numbers each host's events and authors its `ChatEvent::Phase`s.
//! - [`Floors`]: a window's filter over those envelopes, so an event at or below its snapshot, or of an older
//!   generation, never applies.
//! - [`LiveTurn`]: a window's fold of the live stream (blocks, taken prompts, command outputs) and its 1-to-1 join with the settled
//!   transcript turns, so nothing draws twice and nothing jumps when the file catches up.
//! - [`AgyContinuation`] and [`classify_agy_turn`]: Agy's detached post-settle work and its `end_turn` error trap.
//! - [`TurnClock`]: the host's half of the activity row (the turn's clock and end, detached work).

mod agy;
mod clock;
mod floor;
mod live;
mod registry;
mod view;

#[cfg(test)]
mod tests;

pub use agy::{AgyContinuation, AgyWire, classify_agy_turn};
pub use clock::{BACKGROUND, TurnClock, between_turns};
pub use floor::{Floor, Floors};
pub use live::{LiveBlock, LiveOutput, LivePrompt, LiveTurn};
pub use registry::{Claim, Closing, HostRegistry, HostSlot};
pub use view::{PromptItem, ViewItem};
