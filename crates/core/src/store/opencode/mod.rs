//! OpenCode's sessions, read-only: every session is rows of one SQLite database, which OpenCode's own service writes
//! while ccm reads it.

pub mod call;
mod db;
pub(crate) mod discover;
mod family;
pub mod ids;
mod read;
mod registered;
pub mod transcript;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;

use super::agy::SessionFiles;

pub(crate) use family::subagents;
pub use family::{descendants, listing, top_of, unfinished, Listed, Subagent};
pub use read::{read, Reading};
pub use registered::{registered, Registered};

/// Moves every OpenCode folder at once, for tests; `opencode` itself does not know it.
pub const HOME_VAR: &str = "CCM_OPENCODE_HOME";
/// OpenCode's own variable for its database, relative to its data folder.
pub const DB_VAR: &str = "OPENCODE_DB";
/// OpenCode's own variable for its settings folder, over `XDG_CONFIG_HOME`: the folder itself, not a base for one.
pub const CONFIG_VAR: &str = "OPENCODE_CONFIG_DIR";

/// The command line program that OpenCode's desktop app carries.
pub const BUNDLED: &str = "opencode-cli";

/// Where that program lies once the desktop app is installed for every user.
pub(crate) const BUNDLED_AT: &str = if cfg!(target_os = "macos") {
    "/Applications/OpenCode.app/Contents/Resources/opencode-cli"
} else {
    "/usr/share/opencode/opencode-cli"
};

/// Whether a program of this name is OpenCode's command line: npm's ends in `.exe` everywhere, and Nix wraps its own. The
/// desktop app's window, `OpenCode` or `opencode-desktop`, is none: it runs no turn.
pub fn is_cli(name: &str) -> bool {
    let name = name.strip_prefix('.').and_then(|name| name.strip_suffix("-wrapped")).unwrap_or(name);
    matches!(name.strip_suffix(".exe").unwrap_or(name), "opencode" | "opencode2" | "opencode2-node" | BUNDLED)
}

/// Each folder `opencode` keeps: its XDG variable, that base under the home, and its name in a [`HOME_VAR`] folder.
const DATA: Base = Base("XDG_DATA_HOME", ".local/share", "data");
const STATE: Base = Base("XDG_STATE_HOME", ".local/state", "state");
const CONFIG: Base = Base("XDG_CONFIG_HOME", ".config", "config");

/// What the user's own shell can export that moves [`Home`].
pub const LOGIN_VARS: [&str; 5] = [DB_VAR, CONFIG_VAR, DATA.0, STATE.0, CONFIG.0];

struct Base(&'static str, &'static str, &'static str);

/// Where OpenCode keeps its sessions (`db`), the files beside them, its service's state file and its settings.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Home {
    pub db: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
    pub config: PathBuf,
}

impl Home {
    /// The folders `opencode` uses in the environment `var` answers. `None` with no home to default to, and for a
    /// database kept in memory, which nobody else can read.
    pub fn from_vars(var: impl Fn(&str) -> Option<OsString>, home: Option<&Path>) -> io::Result<Option<Home>> {
        let set = |key: &str| var(key).filter(|v| !v.is_empty());
        let sandbox = set(HOME_VAR).map(PathBuf::from);
        let folder = |Base(key, default, name): Base| {
            let base = match &sandbox {
                Some(dir) => Some(dir.join(name)),
                None => set(key).map(PathBuf::from).or_else(|| home.map(|h| h.join(default))),
            };
            base.map(|b| std::path::absolute(b.join("opencode"))).transpose()
        };
        // A sandbox that inherits the user's own variables must still never reach the database or settings they name.
        let own = |key: &str| set(key).filter(|_| sandbox.is_none());
        let config = match own(CONFIG_VAR) {
            Some(dir) => Some(std::path::absolute(dir)?),
            None => folder(CONFIG)?,
        };
        let (Some(data), Some(state), Some(config)) = (folder(DATA)?, folder(STATE)?, config) else { return Ok(None) };
        let db = match own(DB_VAR) {
            Some(db) if db == ":memory:" => return Ok(None),
            Some(db) => data.join(db),
            None => data.join("opencode.db"),
        };
        Ok(Some(Home { db, data, state, config }))
    }

    /// What an `opencode` with the environment `var` answers needs set to use these folders. Only what it lacks, since
    /// these variables move other programs' folders too in the commands it runs.
    pub fn env(&self, var: impl Fn(&str) -> Option<OsString>, home: Option<&Path>) -> Vec<(String, String)> {
        let set = |key: &str| var(key).filter(|v| !v.is_empty()).map(PathBuf::from);
        let theirs = |Base(key, default, _): Base| set(key).or_else(|| home.map(|h| h.join(default))).map(|b| b.join("opencode"));
        let mut out = Vec::new();
        for (base, ours) in [(DATA, &self.data), (STATE, &self.state)] {
            let key = base.0;
            if theirs(base).as_ref() != Some(ours) {
                out.extend(ours.parent().map(|base| (key.to_owned(), base.display().to_string())));
            }
        }
        if set(CONFIG_VAR).or_else(|| theirs(CONFIG)).as_ref() != Some(&self.config) {
            out.push((CONFIG_VAR.to_owned(), self.config.display().to_string()));
        }
        let db = var(DB_VAR).unwrap_or_else(|| "opencode.db".into());
        if self.data.join(db) != self.db {
            out.push((DB_VAR.to_owned(), self.db.display().to_string()));
        }
        if let Some(dir) = self.data.ancestors().nth(2).filter(|_| var(HOME_VAR).is_some_and(|v| !v.is_empty())) {
            out.push(("XDG_CACHE_HOME".to_owned(), dir.join("cache").display().to_string()));
        }
        out
    }
}

/// One session of a database, written as the path `<database>/<session id>`, since every session shares one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locator {
    pub db: PathBuf,
    pub id: String,
}

impl Locator {
    /// The session `path` names, by its form alone. `None` for any other provider's file or child, and for an id
    /// holding what no `ccm` session id may.
    pub fn parse(path: &Path) -> Option<Locator> {
        let (db, id) = (path.parent()?, path.file_name()?.to_str()?);
        // OpenCode takes any id opening with `ses`, but so does a folder called `sessions`, which no database holds.
        let opens = id.starts_with("ses_") || (id.starts_with("ses") && db.extension().is_some());
        // `<session file>/<child>` names another provider's subagent, which may be called `session-…`.
        let child = db.extension().is_some_and(|ext| ext == "jsonl") || SessionFiles::from_db(db).is_some();
        (opens && is_plain(id) && !child && !db.as_os_str().is_empty()).then(|| Locator { db: db.to_path_buf(), id: id.to_owned() })
    }

    pub fn path(&self) -> PathBuf {
        self.db.join(&self.id)
    }

    /// Whether the database holds the session, an archived one included.
    pub fn exists(&self) -> bool {
        self.ask("select 1 from session_v2 where id = ?1").is_some()
    }

    /// The number of the session's newest stored change; `None` for a session with none.
    pub fn stamp(&self) -> Option<i64> {
        self.ask("select seq from event_sequence where aggregate_id = ?1")
    }

    /// `sql`'s one number about the session; `None` also when the database can't be read.
    fn ask(&self, sql: &str) -> Option<i64> {
        db::open(&self.db).ok()?.query_row(sql, [&self.id], |row| row.get(0)).optional().ok().flatten()
    }
}

/// Whether `id` can name a session in a path and to `ccm session`. OpenCode takes any id a user makes up.
fn is_plain(id: &str) -> bool {
    id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The sessions of `db` a user can name: with no parent, not archived, and used at least once. None when it can't be
/// read.
pub fn sessions(db: &Path) -> Vec<Locator> {
    let rows = db::snapshot(db, db::listed).unwrap_or_default();
    rows.into_iter().map(|row| Locator { db: db.to_path_buf(), id: row.id }).collect()
}

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

#[cfg(test)]
mod tests;
