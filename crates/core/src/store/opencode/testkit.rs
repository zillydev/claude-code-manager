//! OpenCode homes for tests, holding rows OpenCode 2.6.7 wrote (`testdata/opencode/`) under its own schema.

// Fixture builders run only in tests (here and through other crates' `testkit` feature): a bad fixture panics.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod http;
pub mod model;
pub mod real;
mod rows;
mod service;

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tempfile::TempDir;

use super::{Home, Locator, HOME_VAR};

pub use rows::{done, failed, Talk};
pub use service::{FakeService, Hold};

/// The version whose rows and answers the test kit holds.
const VERSION: &str = "2.6.7";

/// Every recorded database.
pub const FIXTURES: [&str; 24] = [
    "asking",
    "background",
    "children_running",
    "compacted",
    "cut_off",
    "ends",
    "failures",
    "folders",
    "fork",
    "fork_cuts",
    "fork_midturn",
    "legacy",
    "media",
    "media_blob",
    "multi",
    "quit_midturn",
    "reverts",
    "running_text",
    "running_tool",
    "skills",
    "steer",
    "subagents",
    "tools",
    "whole",
];

/// The statements in `testdata/opencode/<name>.sql`: a recorded database's rows, or `schema`.
pub fn sql(name: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/opencode").join(format!("{name}.sql"));
    std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// The recording `testdata/opencode/<name>.jsonl`, for `FakeService::play`.
pub fn trace(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/opencode").join(format!("{name}.jsonl"))
}

/// Where the service of `home` says how it is reached.
pub fn state_file(home: &Home) -> PathBuf {
    home.state.join("service.json")
}

/// The state file of the run that follows one which crashed or was stopped. Nobody but `opencode service start` puts it in
/// the other's place, so a test's script for that does.
pub fn next_state_file(home: &Home) -> PathBuf {
    home.state.join("service.json.started")
}

/// Writes the state file of a service that is process `pid` to `file`, in one step, as a client may be reading it.
fn register(file: &Path, id: &str, url: &str, password: &str, version: &str, pid: u32) {
    let service = serde_json::json!({ "id": id, "url": url, "password": password, "pid": pid, "version": version });
    let next = file.with_extension("next");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&next, service.to_string()).unwrap();
    std::fs::rename(next, file).unwrap();
}

/// The home whose folders are all under `dir`.
pub fn home(dir: &Path) -> Home {
    Home::from_vars(|key| (key == HOME_VAR).then(|| dir.into()), None).unwrap().unwrap()
}

pub struct Store {
    pub home: Home,
    /// The connection the rows were written through. It keeps the WAL open and full, as a running service does.
    pub writer: Connection,
    _dir: Option<TempDir>,
}

impl Store {
    /// A home of its own, removed when dropped, its database holding the rows of every fixture in `names`.
    pub fn of(names: &[&str]) -> Store {
        let dir = TempDir::new().unwrap();
        let store = Store::at(&dir.path().canonicalize().unwrap());
        for name in names {
            store.writer.execute_batch(&sql(name)).unwrap();
        }
        Store { _dir: Some(dir), ..store }
    }

    /// [`home`] in `dir`, made with an empty database when it is not there yet.
    pub fn at(dir: &Path) -> Store {
        let home = home(dir);
        let new = !home.db.exists();
        for folder in [&home.data, &home.state, &home.config] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let writer = Connection::open(&home.db).unwrap();
        if new {
            writer.execute_batch(&format!("pragma journal_mode = wal; {}", sql("schema"))).unwrap();
        }
        Store { home, writer, _dir: None }
    }

    /// The session whose title is `title`.
    pub fn titled(&self, title: &str) -> Locator {
        let id: rusqlite::Result<String> = self.writer.query_row("select id from session_v2 where title = ?1", [title], |r| r.get(0));
        self.session(&id.unwrap_or_else(|e| panic!("no session is titled {title}: {e}")))
    }

    pub fn session(&self, id: &str) -> Locator {
        Locator { db: self.home.db.clone(), id: id.to_owned() }
    }

    /// The state file of a service that this process is.
    pub fn serve(&self) {
        register(&state_file(&self.home), "one", "http://127.0.0.1:1", "p", VERSION, std::process::id());
    }
}
