//! Store layouts for other crates' tests, built by the shared store's own testkit so they match what discovery and the
//! hosts read, without the test naming the shared store's types.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use claude_code_manager_core::store::agy::testkit::Fixture;
/// OpenCode's homes, its service as a recording plays it, and a scripted model for the real one.
pub use claude_code_manager_core::store::opencode::testkit as opencode;
use rusqlite::Connection;

/// `automation.toml`'s `text` as `ccm automation apply` stores it.
pub fn applied_automation(text: &str) -> Result<serde_json::Value, String> {
    use claude_code_manager_core::automations::config::Snapshot;
    let snapshot = Snapshot::parse(text, Default::default()).map_err(|e| format!("{e:#}"))?;
    serde_json::to_value(snapshot).map_err(|e| e.to_string())
}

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

/// What an agy session runs in the background, as `agy_background` writes it.
pub enum AgyBackground<'a> {
    /// `tool`'s call (`run_command`, `schedule`) still running `command`; a `daemon` is never waited on.
    Task { tool: &'a str, command: &'a str, title: &'a str, daemon: bool },
    /// A subagent still running.
    Subagent { type_name: &'a str, role: &'a str },
}

/// Conversation `id`'s database under agy store `root` holding `items` as agy runs them, ten seconds apart from
/// `start_ms` (epoch ms): running steps, and each subagent's manifest and summary row.
pub fn agy_background(root: &Path, id: &str, cwd: &Path, items: &[AgyBackground], start_ms: i64) -> Result<(), String> {
    use claude_code_manager_core::store::agy::testkit::{SummaryFixture, Task, add_summaries};
    let cid = uuid::Uuid::parse_str(id).map_err(|e| format!("{id}: {e}"))?;
    let mut session = Fixture::new(root, cid, &cwd.to_string_lossy());
    let since_epoch = Duration::from_millis(u64::try_from(start_ms).map_err(|e| format!("{start_ms}: {e}"))?);
    session.start = (SystemTime::UNIX_EPOCH + since_epoch).into();
    let mut children = Vec::new();
    for (n, item) in items.iter().enumerate() {
        let call = format!("call_{n}");
        match item {
            AgyBackground::Task { tool, command, title, daemon } => {
                let task = Task { description: (*command).to_owned(), title: (*title).to_owned(), daemon: *daemon };
                session.background(&call, tool, task);
            }
            AgyBackground::Subagent { type_name, role } => {
                let spawned = session.next();
                session.background(&call, "invoke_subagent", Task { description: String::new(), title: (*role).to_owned(), daemon: false });
                session.step(|s| s.task = None);
                children.push((uuid::Uuid::new_v4(), *type_name, *role, spawned));
            }
        }
    }
    session.write();
    let running = "CASCADE_RUN_STATUS_RUNNING";
    let mut rows: Vec<SummaryFixture> = children
        .iter()
        .map(|(child, ..)| SummaryFixture { id: *child, parent: Some(cid), nesting_depth: 1, status: running, ..SummaryFixture::default() })
        .collect();
    for (child, type_name, role, spawned) in children {
        session.subagent(child, type_name, role, spawned);
    }
    let waiting = items.iter().any(|i| !matches!(i, AgyBackground::Task { daemon: true, .. }));
    rows.push(SummaryFixture { id: cid, not_fully_idle: waiting, ..SummaryFixture::default() });
    add_summaries(root, &rows);
    Ok(())
}
