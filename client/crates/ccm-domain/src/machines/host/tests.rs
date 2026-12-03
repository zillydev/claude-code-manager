//! The host & turn lifecycle's unit tests and proptest invariants.

mod agy;
mod alias;
mod live;
mod registry;
mod script;

use crate::session::SessionId;

fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}
