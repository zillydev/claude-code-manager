//! Questions across the sessions of every CLI: their rows in a SQLite store, kept current per session.
//! The transcripts stay the only source of truth: deleting the store loses nothing.

pub mod analytics;
mod archived;
pub mod check;
pub mod children;
pub mod derive;
pub mod facts;
pub mod family;
pub mod find;
pub mod list;
pub mod out;
pub mod pack;
pub mod prompts;
pub mod report;
pub mod rows;
pub mod scope;
pub mod sql;
pub mod store;
mod width;
mod workers;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_core::registry::Registry;
use claude_code_manager_core::store::session_meta::Marks;

pub use archived::Archived;
pub use scope::{Header, Scope};
pub use store::Store;

/// The store for a root, synced, with the views of one scope ready to query.
pub struct Sessions {
    pub store: Store,
    pub scope: Scope,
    pub header: Header,
}

impl Sessions {
    /// Sync the store under `cache_dir` with the sessions under `roots` and narrow the views to `scope`.
    pub fn open(roots: &Roots, cache_dir: &Path, scope: Scope) -> Result<Sessions> {
        Self::open_in(roots, cache_dir, scope, &Registry::default())
    }

    pub fn open_in(roots: &Roots, cache_dir: &Path, scope: Scope, registry: &Registry) -> Result<Sessions> {
        Self::open_with(roots, cache_dir, scope, registry, &BTreeMap::new(), &Marks::default())
    }

    /// `parents` maps each spawned worker's id to the id of the session that spawned it; `marks` are the user's own.
    pub fn open_with(
        roots: &Roots,
        cache_dir: &Path,
        scope: Scope,
        registry: &Registry,
        parents: &BTreeMap<String, String>,
        marks: &Marks,
    ) -> Result<Sessions> {
        let mut store = Store::open(roots, cache_dir)?;
        store.sync()?;
        sql::register_functions(&store.conn)?;
        scope::attach(&store.conn, &scope, registry, parents, marks)?;
        let header = scope::header(&store.conn)?;
        Ok(Sessions { store, scope, header })
    }

    pub fn conn(&self) -> &rusqlite::Connection {
        &self.store.conn
    }
}
