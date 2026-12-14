//! Store layouts for other crates' tests, built by the shared store's own testkit so they match what discovery and the
//! hosts read, without the test naming the shared store's types.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use claude_code_manager_core::store::agy::testkit::Fixture;
use rusqlite::Connection;

/// A step agy writes into a conversation's database.
pub enum AgyStep<'a> {
    /// The user step of a prompt typed.
    Prompt(&'a str),
    /// The planner step of a reply that says this.
    Reply(&'a str),
    /// The planner step of a reply a Stop cut short at this.
    Stopped(&'a str),
    /// The API error a failed planner step carries in error_details.
    Failed(&'a str),
}

/// The rows agy writes into conversation `id`'s database, worked on in `cwd`, as databases under `root` that
/// `ccm-replay --append` copies in one by one: one per batch of `batches`, the first holding every table and the
/// metadata blob naming `cwd`, each only its own batch's steps.
pub fn agy_appends(root: &Path, id: &str, cwd: &Path, batches: &[&[AgyStep]]) -> Result<Vec<PathBuf>, String> {
    let cid = uuid::Uuid::parse_str(id).map_err(|e| format!("{id}: {e}"))?;
    let mut session = Fixture::new(root, cid, &cwd.to_string_lossy());
    session.git_branch = None;
    // Ten seconds a step, ending now, as a session just run does.
    let count = batches.iter().map(|b| b.len()).sum::<usize>();
    session.start = (SystemTime::now() - Duration::from_secs(10).saturating_mul(u32::try_from(count).unwrap_or(u32::MAX))).into();
    let mut ranges = Vec::new();
    for batch in batches {
        let first = session.next();
        for step in *batch {
            match step {
                AgyStep::Prompt(text) => session.user(text),
                AgyStep::Reply(text) => session.planner(text, &[]),
                AgyStep::Failed(error) => session.planner("", &[]).status("ERROR").step(|s| s.error = Some(error.to_string())),
                AgyStep::Stopped(text) => session.planner(text, &[]).status("CANCELED"),
            };
        }
        ranges.push(first..session.next());
    }
    let whole = session.write().db;
    let each = ranges.into_iter().enumerate().map(|(k, rows)| {
        let out = root.join(format!("append-{k}.db"));
        append_db(&whole, &out, k == 0, rows).map(|()| out.clone()).map_err(|e| format!("{}: {e}", out.display()))
    });
    each.collect()
}

/// Writes `out` holding `whole`'s steps `rows`, and every other table of it when `first`.
fn append_db(whole: &Path, out: &Path, first: bool, rows: Range<u64>) -> rusqlite::Result<()> {
    let db = Connection::open(whole)?;
    let out = out.to_string_lossy();
    if first {
        db.execute("VACUUM INTO ?1", [&out])?;
        Connection::open(out.as_ref())?.execute(&format!("DELETE FROM steps WHERE idx >= {}", rows.end), [])?;
    } else {
        db.execute("ATTACH DATABASE ?1 AS batch", [&out])?;
        db.execute(
            &format!("CREATE TABLE batch.steps AS SELECT * FROM main.steps WHERE idx >= {} AND idx < {}", rows.start, rows.end),
            [],
        )?;
    }
    Ok(())
}
