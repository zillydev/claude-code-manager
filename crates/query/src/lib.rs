//! Questions across sessions: every session's rows in a SQLite store, kept current per file.
//! The transcripts stay the only source of truth: deleting the store loses nothing.

pub mod check;
pub mod derive;
pub mod facts;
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

use std::path::Path;

use anyhow::Result;

pub use scope::{Header, Scope};
pub use store::Store;

/// The store for a root, synced, with the views of one scope ready to query.
pub struct Sessions {
    pub store: Store,
    pub scope: Scope,
    pub header: Header,
}

impl Sessions {
    /// Sync the store under `cache_dir` with the transcripts under `root` and narrow the views to `scope`.
    pub fn open(root: &Path, cache_dir: &Path, scope: Scope) -> Result<Sessions> {
        let mut store = Store::open(root, cache_dir)?;
        store.sync()?;
        sql::register_functions(&store.conn)?;
        scope::attach(&store.conn, &scope)?;
        let header = scope::header(&store.conn)?;
        Ok(Sessions { store, scope, header })
    }

    pub fn conn(&self) -> &rusqlite::Connection {
        &self.store.conn
    }
}
