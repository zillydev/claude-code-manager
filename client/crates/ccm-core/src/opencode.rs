//! OpenCode, spoken to through its own background service, which runs every turn of every client's.
//!
//! - `service`: the service found, and started when the user's own act asks for it.
//! - `translate`: the sans-IO translator, the service's events and answers in, `ChatEvent`s and calls out.
//! - `driver`: `OpenCodeDriver`, the translator over the service.
//! - `calls`: what is asked with no session hosted: models, limits, fork, archive, the guard's state.
//! - `api` and `lists`: the calls as data, and what a folder's lists say. `rules` and `whose`: the permission rules ccm
//!   keeps on a session, and who runs its open turn.

mod api;
mod calls;
mod driver;
mod lists;
pub mod rules;
pub mod service;
pub mod translate;
pub mod whose;

use std::path::Path;

pub use calls::{WORKING, native, probe, unguarded, usage};
pub use claude_code_manager_core::store::opencode::{CONFIG_VAR, HOME_VAR, Home, Locator};
pub use driver::OpenCodeDriver;

/// Why a listed session whose row went takes no prompt: a new one would carry it on under a new id, unrelated to it.
pub const GONE: &str = "This OpenCode session was archived or deleted; it can't be continued here.";

/// Why there is no [`Home`] to run OpenCode on.
pub const NO_HOME: &str = "OpenCode keeps its sessions in memory here (OPENCODE_DB is :memory:), where ccm can't find them";

/// Why nothing is done about a session that is in ccm's database, `db`, and not in the service's, or the other way round.
fn elsewhere(db: &Path) -> String {
    let db = db.display();
    format!("OpenCode's service keeps its sessions in another database than the one ccm reads ({db}); check OPENCODE_DB.")
}

/// Why nothing is done about a session the service does not have; `listed`: ccm's database, `db`, has it.
fn unknown(db: &Path, listed: bool) -> String {
    if listed { elsewhere(db) } else { GONE.to_owned() }
}
