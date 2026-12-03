//! The four state machines behind the recurring-bug subsystems, each a pure reducer with proptest invariants.

pub mod focus;
pub mod host;
pub mod queue;
pub mod request;
