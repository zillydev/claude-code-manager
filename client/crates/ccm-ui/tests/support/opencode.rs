//! OpenCode for a `TestApp`: a database of the sessions it once recorded, and a background service that plays what ccm's own
//! driver once asked the real one. No test starts `opencode`.

use std::path::Path;

use ccm_core::opencode::Home;
use ccm_core::testkit::opencode::{FakeService, Store, home, next_state_file, sql, state_file, trace};

use super::fixtures::{Ids, NOW_MS};

/// Each recorded session a test names: its name, the database it is in, and its title there.
const SESSIONS: [(&str, &str, &str); 7] = [
    ("opencode-tools", "tools", "Every tool"),
    ("opencode-patches", "tools", "Patches"),
    ("opencode-ends", "ends", "Bad ends"),
    ("opencode-parent", "fork", "Stub title"),
    ("opencode-fork", "fork", "Stub title (fork #1)"),
    ("opencode-images", "media", "Pictures"),
    ("opencode-subagents", "subagents", "Parent"),
];

/// Under a test's root, as `CCM_OPENCODE_HOME` names it.
pub fn home_in(root: &Path) -> Home {
    home(&root.join("opencode"))
}

/// The recordings are newer than the backend's clock, so each of their times is this much earlier here: hours before that
/// clock, among the newest of the other sessions.
const EARLIER_MS: i64 = 22 * 24 * 60 * 60 * 1000;

/// `sql` with every epoch time in it `EARLIER_MS` earlier.
fn dated(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut rest = sql;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let digits = rest[at..].find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len() - at);
        let number = &rest[at..at + digits];
        let word = rest[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(&rest[..at]);
        match number.parse::<i64>().ok().filter(|ms| !word && digits == 13 && *ms > NOW_MS) {
            Some(ms) => out.push_str(&(ms - EARLIER_MS).to_string()),
            None => out.push_str(number),
        }
        rest = &rest[at + digits..];
    }
    out + rest
}

/// Lays the recorded sessions out as `<dir>/opencode`, one database as OpenCode keeps it.
pub fn lay_out_opencode(dir: &Path, ids: &mut Ids) {
    let store = Store::at(&dir.join("opencode"));
    let mut databases: Vec<&str> = SESSIONS.iter().map(|(_, database, _)| *database).collect();
    databases.dedup();
    for database in databases {
        store.writer.execute_batch(&dated(&sql(database))).unwrap_or_else(|e| panic!("{database}: {e}"));
    }
    for (name, _, title) in SESSIONS {
        ids.insert(name.to_owned(), store.titled(title).id);
    }
}

/// The user switched `root`'s service off, so whatever a test does, ccm neither starts it nor reads the shell of whoever
/// runs the test for its environment.
pub fn switch_off(root: &Path) {
    let folder = home_in(root).config;
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
    std::fs::write(folder.join("service.json"), r#"{"disabled":true}"#).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
}

/// The service of `root`'s OpenCode, which plays `recording`; and what `opencode` does, which starts the service again
/// once that crashed or was stopped.
pub fn serve(root: &Path, recording: &str) -> (FakeService, String) {
    let service = FakeService::play(&trace(recording), &root.join("opencode")).unwrap_or_else(|e| panic!("{recording}: {e}"));
    // The user's home, in which each showing of a session asks what OpenCode offers.
    service.browsed(root);
    let home = home_in(root);
    (service, format!("mv '{}' '{}'", next_state_file(&home).display(), state_file(&home).display()))
}
