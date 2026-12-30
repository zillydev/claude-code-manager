use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use proptest::prelude::*;
use rusqlite::Connection;
use uuid::Uuid;

use super::*;
use crate::store::lineage::DerivedFork;
use crate::store::paths::Roots;
use crate::store::{discover, Discovery, Provider};

/// The tripwire `DiscoverCache::in_dir` runs in tests: no test caches in the user's own cache dir.
pub(super) fn assert_not_the_real_cache(dir: &Path) {
    if let Some(real) = dirs::cache_dir().map(|d| d.join("claude-code-manager")) {
        assert!(!dir.starts_with(&real), "a test cached in the real {}; use a temp dir or in_memory()", real.display());
    }
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cm-dcache-{tag}-{}", std::process::id()));
    fs::remove_dir_all(&d).ok();
    fs::create_dir_all(&d).unwrap();
    d
}

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn user(id: Uuid, parent: Option<Uuid>, text: &str, cwd: Option<&str>) -> String {
    let parent = parent.map_or("null".to_string(), |p| format!("\"{p}\""));
    let cwd = cwd.map_or(String::new(), |c| format!(r#""cwd":"{c}","#));
    format!(
        r#"{{"type":"user","uuid":"{id}","parentUuid":{parent},"isSidechain":false,{cwd}"message":{{"role":"user","content":"{text}"}},"timestamp":"2026-06-17T00:00:00Z"}}"#
    )
}

fn assistant(id: Uuid, parent: Uuid, tools: &[&str]) -> String {
    let calls: Vec<String> =
        tools.iter().enumerate().map(|(i, t)| format!(r#"{{"type":"tool_use","id":"t{i}","name":"{t}","input":{{}}}}"#)).collect();
    format!(
        r#"{{"type":"assistant","uuid":"{id}","parentUuid":"{parent}","isSidechain":false,"message":{{"role":"assistant","stop_reason":"end_turn","content":[{}]}},"timestamp":"2026-06-17T00:00:01Z"}}"#,
        calls.join(",")
    )
}

fn write(dir: &Path, id: Uuid, lines: &[String]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{id}.jsonl"));
    fs::write(&path, lines.join("\n") + "\n").unwrap();
    path
}

/// Appends a line, then puts the mtime back: a write within the mtime's resolution.
fn append_keeping_mtime(path: &Path, line: &str) {
    let mtime = fs::metadata(path).unwrap().modified().unwrap();
    let mut text = fs::read_to_string(path).unwrap();
    text.push_str(line);
    text.push('\n');
    fs::write(path, text).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(mtime).unwrap();
}

/// A root with two plain sessions in one project; returns the root and the session paths.
fn two_sessions(at: &Path) -> (PathBuf, Vec<PathBuf>) {
    let root = at.join("claude");
    let proj = root.join("projects").join("-work-app");
    let a = write(&proj, uuid(0xa), &[user(uuid(1), None, "first a", Some("/work/app")), assistant(uuid(2), uuid(1), &["Bash"])]);
    let b = write(&proj, uuid(0xb), &[user(uuid(3), None, "first b", Some("/work/app"))]);
    (root, vec![a, b])
}

fn run(root: &Path, cache: &DiscoverCache) -> Discovery {
    discover(&Roots { claude: Some(root.to_path_buf()), ..Roots::default() }, cache).unwrap()
}

/// What discovery returns, as the bench hashes it.
fn json(d: &Discovery) -> String {
    serde_json::to_string(&(&d.sessions, &d.tool_counts, &d.warnings)).unwrap()
}

fn db(cache_dir: &Path) -> Connection {
    Connection::open(cache_dir.join(FILE_NAME)).unwrap()
}

fn rows(cache_dir: &Path, filter: &str) -> i64 {
    db(cache_dir).query_row(&format!("select count(*) from claude_files where {filter}"), [], |r| r.get(0)).unwrap()
}

fn with_fp(dir: &Path, fp: &str) -> DiscoverCache {
    DiscoverCache::with(Db::Pending, Some(dir.join(FILE_NAME)), fp)
}

#[test]
fn a_hit_skips_the_parse() {
    let at = scratch("hit");
    let (root, files) = two_sessions(&at);
    let cache_dir = at.join("cache");
    let cold = DiscoverCache::in_dir(&cache_dir);
    let first = run(&root, &cold);
    assert_eq!(cold.take_stats().written, 2);
    drop(cold);

    // Same length and mtime, different bytes: only a parse would notice, and the cache must not parse.
    let mtime = fs::metadata(&files[0]).unwrap().modified().unwrap();
    let len = fs::metadata(&files[0]).unwrap().len() as usize;
    fs::write(&files[0], "x".repeat(len)).unwrap();
    fs::File::options().write(true).open(&files[0]).unwrap().set_modified(mtime).unwrap();

    let warm = DiscoverCache::in_dir(&cache_dir);
    assert_eq!(json(&run(&root, &warm)), json(&first));
    let stats = warm.take_stats();
    assert_eq!((stats.loaded, stats.hits, stats.parsed, stats.written), (2, 2, 0, 0), "{stats:?}");
    fs::remove_dir_all(&at).ok();
}

#[test]
fn a_same_second_length_change_invalidates() {
    let at = scratch("len");
    let (root, files) = two_sessions(&at);
    let cache_dir = at.join("cache");
    let cache = DiscoverCache::in_dir(&cache_dir);
    run(&root, &cache);
    cache.take_stats();
    let prompt = |d: &Discovery| d.sessions.iter().find(|s| s.id == uuid(0xa).to_string()).unwrap().latest_prompt.clone();

    append_keeping_mtime(&files[0], &user(uuid(4), Some(uuid(2)), "second a", None));
    let d = run(&root, &cache);
    assert_eq!(prompt(&d).as_deref(), Some("second a"), "the memory entry is keyed by length too");
    assert_eq!(cache.take_stats().parsed, 1);

    append_keeping_mtime(&files[0], &user(uuid(5), Some(uuid(4)), "third a", None));
    let fresh = DiscoverCache::in_dir(&cache_dir);
    let d = run(&root, &fresh);
    assert_eq!(prompt(&d).as_deref(), Some("third a"), "so is the row");
    assert_eq!(fresh.take_stats().parsed, 1);
    assert_eq!(json(&d), json(&run(&root, &DiscoverCache::in_memory())));
    fs::remove_dir_all(&at).ok();
}

#[test]
fn a_schema_version_bump_rebuilds() {
    let at = scratch("schema");
    let (root, _) = two_sessions(&at);
    let cache_dir = at.join("cache");
    run(&root, &DiscoverCache::in_dir(&cache_dir));
    db(&cache_dir).execute_batch("pragma user_version = 999").unwrap();

    let next = DiscoverCache::in_dir(&cache_dir);
    run(&root, &next);
    let stats = next.take_stats();
    assert!(stats.rebuilt, "{stats:?}");
    assert_eq!((stats.loaded, stats.parsed, stats.written), (0, 2, 2), "{stats:?}");
    let version: i32 = db(&cache_dir).query_row("pragma user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    let auto_vacuum: i32 = db(&cache_dir).query_row("pragma auto_vacuum", [], |r| r.get(0)).unwrap();
    assert_eq!(auto_vacuum, 2, "incremental, so collected rows give their pages back");

    let after = DiscoverCache::in_dir(&cache_dir);
    run(&root, &after);
    assert_eq!(after.take_stats().parsed, 0);
    fs::remove_dir_all(&at).ok();
}

#[test]
fn rows_of_another_parser_are_ignored_and_kept() {
    let at = scratch("fp");
    let (root, _) = two_sessions(&at);
    let cache_dir = at.join("cache");
    run(&root, &with_fp(&cache_dir, "fp-a"));
    let b = with_fp(&cache_dir, "fp-b");
    run(&root, &b);
    let stats = b.take_stats();
    assert_eq!((stats.loaded, stats.parsed), (0, 2), "{stats:?}");
    assert_eq!(rows(&cache_dir, "fp = 'fp-a'"), 2, "another build's rows stay for it");
    assert_eq!(rows(&cache_dir, "fp = 'fp-b'"), 2);
    let a = with_fp(&cache_dir, "fp-a");
    run(&root, &a);
    assert_eq!(a.take_stats().parsed, 0);

    // The running build and the two seen most recently keep their rows.
    run(&root, &with_fp(&cache_dir, "fp-c"));
    db(&cache_dir).execute_batch("update builds set last_seen = case fp when 'fp-a' then 1 when 'fp-b' then 3 else 2 end").unwrap();
    run(&root, &with_fp(&cache_dir, "fp-d"));
    assert_eq!(rows(&cache_dir, "fp = 'fp-a'"), 0, "the build seen longest ago goes");
    for fp in ["fp-b", "fp-c", "fp-d"] {
        assert_eq!(rows(&cache_dir, &format!("fp = '{fp}'")), 2, "{fp}");
    }
    fs::remove_dir_all(&at).ok();
}

#[test]
fn a_long_running_build_keeps_its_rows_while_newer_builds_start() {
    let at = scratch("long-running");
    let (root, files) = two_sessions(&at);
    let cache_dir = at.join("cache");
    let installed = with_fp(&cache_dir, "fp-a");
    run(&root, &installed);
    // The installed app started long before the dev builds that follow, and keeps discovering after they start.
    db(&cache_dir).execute_batch("update builds set last_seen = 1 where fp = 'fp-a'").unwrap();
    run(&root, &with_fp(&cache_dir, "fp-b"));
    run(&root, &with_fp(&cache_dir, "fp-c"));
    append_keeping_mtime(&files[0], &user(uuid(4), Some(uuid(2)), "second a", None));
    run(&root, &installed);
    run(&root, &with_fp(&cache_dir, "fp-d"));
    assert_eq!(rows(&cache_dir, "fp = 'fp-a'"), 2, "a build still writing counts as seen when it writes");
    fs::remove_dir_all(&at).ok();
}

#[test]
fn a_corrupt_db_recovers() {
    let at = scratch("corrupt");
    let root = at.join("claude");
    let proj = root.join("projects").join("-work-app");
    // Enough rows to span many pages, so a truncated file loses some of the table.
    for n in 0..40u128 {
        let lines: Vec<String> = (0..60).map(|k| user(uuid(n * 1000 + k + 1), None, &format!("prompt {n} {k}"), Some("/work/app"))).collect();
        write(&proj, uuid(0xc000 + n), &lines);
    }
    let cold = json(&run(&root, &DiscoverCache::in_memory()));
    let cache_dir = at.join("cache");
    let path = cache_dir.join(FILE_NAME);
    let populate = || {
        sql::remove(&path).unwrap();
        run(&root, &DiscoverCache::in_dir(&cache_dir));
        assert!(fs::metadata(&path).unwrap().len() > 64 * 1024);
    };
    // Whether the file is replaced: SQLite itself discards a WAL whose header does not check out.
    type Damage<'a> = (&'a str, bool, Box<dyn Fn() + 'a>);
    let damage: [Damage; 3] = [
        ("garbage", true, Box::new(|| fs::write(&path, vec![0x5a; 4096]).unwrap())),
        ("truncated", true, Box::new(|| {
            let f = fs::File::options().write(true).open(&path).unwrap();
            f.set_len(f.metadata().unwrap().len() / 2).unwrap();
        })),
        ("garbage wal", false, Box::new(|| fs::write(cache_dir.join(format!("{FILE_NAME}-wal")), vec![0xa5; 8192]).unwrap())),
    ];
    for (what, replaced, damage) in damage {
        populate();
        damage();
        let cache = DiscoverCache::in_dir(&cache_dir);
        let d = run(&root, &cache);
        assert!(d.warnings.is_empty(), "{what}: {:?}", d.warnings);
        assert_eq!(json(&d), cold, "{what}");
        let stats = cache.take_stats();
        assert!(!stats.disabled && stats.recreated == replaced, "{what}: {stats:?}");
        let next = DiscoverCache::in_dir(&cache_dir);
        assert_eq!(json(&run(&root, &next)), cold, "{what}");
        assert_eq!(next.take_stats().parsed, 0, "{what}: the replaced file holds every row");
    }
    fs::remove_dir_all(&at).ok();
}

#[test]
fn a_deleted_file_is_pruned() {
    let at = scratch("prune");
    let (root, files) = two_sessions(&at);
    let (other, _) = two_sessions(&at.join("other"));
    let locked_dir = root.join("projects").join("-work-locked");
    let locked = write(&locked_dir, uuid(0xc), &[user(uuid(6), None, "locked", None)]);
    let cache_dir = at.join("cache");
    let cache = DiscoverCache::in_dir(&cache_dir);
    run(&root, &cache);
    run(&other, &cache);
    assert_eq!(rows(&cache_dir, "1"), 5);
    cache.take_stats();

    fs::remove_file(&files[0]).unwrap();
    let d = run(&root, &cache);
    assert!(d.sessions.iter().all(|s| s.id != uuid(0xa).to_string()));
    assert_eq!(cache.take_stats().pruned, 1);
    assert!(cache.lock().file(&files[0]).is_none());
    assert_eq!(rows(&cache_dir, &format!("path = '{}'", files[0].display())), 0);
    assert_eq!(rows(&cache_dir, &format!("projects like '{}%'", other.display())), 2, "another root's rows stay");

    // A directory that can't be read may still hold its sessions.
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000)).unwrap();
    let d = run(&root, &cache);
    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
    assert_eq!(cache.take_stats().pruned, 0);
    assert!(cache.lock().file(&locked).is_some());
    assert_eq!(rows(&cache_dir, &format!("path = '{}'", locked.display())), 1);
    fs::remove_dir_all(&at).ok();
}

#[test]
fn a_symlinked_session_is_read_again_when_its_target_grows() {
    let at = scratch("symlink");
    let root = at.join("claude");
    let proj = root.join("projects").join("-work-app");
    fs::create_dir_all(&proj).unwrap();
    let target = write(&at.join("elsewhere"), uuid(0xa), &[user(uuid(1), None, "first", Some("/work/app"))]);
    std::os::unix::fs::symlink(&target, proj.join(format!("{}.jsonl", uuid(0xa)))).unwrap();
    let cache_dir = at.join("cache");
    let prompt = |d: &Discovery| d.sessions[0].latest_prompt.clone();
    let cache = DiscoverCache::in_dir(&cache_dir);
    assert_eq!(prompt(&run(&root, &cache)).as_deref(), Some("first"));

    append_keeping_mtime(&target, &user(uuid(2), Some(uuid(1)), "second", None));
    assert_eq!(prompt(&run(&root, &cache)).as_deref(), Some("second"), "the memory entry is the target's");
    append_keeping_mtime(&target, &user(uuid(3), Some(uuid(2)), "third", None));
    assert_eq!(prompt(&run(&root, &DiscoverCache::in_dir(&cache_dir))).as_deref(), Some("third"), "so is the row");
    fs::remove_dir_all(&at).ok();
}

#[test]
fn warm_output_is_byte_identical_to_cold() {
    let at = scratch("identical");
    let root = at.join("claude");
    let proj = root.join("projects").join("-work-app");
    // A and its copy B (B's head is a message of A), an explicit fork of A, tool calls, ANSI text.
    write(&proj, uuid(0xa), &[user(uuid(1), None, "origin", Some("/work/app")), user(uuid(2), Some(uuid(1)), "shared", None), assistant(uuid(3), uuid(2), &["Bash", "Read", "Bash"])]);
    write(&proj, uuid(0xb), &[user(uuid(2), None, "shared", Some("/work/app")), user(uuid(4), Some(uuid(2)), "\\u001b[31mred\\u001b[0m", None)]);
    let fork = format!(
        r#"{{"type":"user","uuid":"{}","parentUuid":null,"isSidechain":false,"forkedFrom":{{"sessionId":"{}","messageUuid":"{}"}},"message":{{"role":"user","content":"origin"}},"timestamp":"2026-06-17T00:00:00Z"}}"#,
        uuid(7),
        uuid(0xa),
        uuid(1)
    );
    write(&proj, uuid(0xf), &[fork, user(uuid(8), Some(uuid(7)), "forked on", None)]);
    // No cwd anywhere: labelled from the directory name.
    write(&root.join("projects").join("-work-nocwd"), uuid(0xd), &[user(uuid(9), None, "where am i", None)]);
    // A directory named like a session: a parse error, reported the same way every time.
    fs::create_dir_all(proj.join(format!("{}.jsonl", uuid(0xe)))).unwrap();

    let cold = run(&root, &DiscoverCache::in_memory());
    let b = cold.sessions.iter().find(|s| s.id == uuid(0xb).to_string()).unwrap();
    assert_eq!(b.copied_from, Some(uuid(0xa).to_string()), "the fixture has a copy");
    assert!(cold.sessions.iter().find(|s| s.id == uuid(0xf).to_string()).unwrap().forked_from.is_some(), "and a fork");
    assert_eq!(cold.warnings.len(), 1, "{:?}", cold.warnings);

    let cache_dir = at.join("cache");
    let first = DiscoverCache::in_dir(&cache_dir);
    assert_eq!(json(&run(&root, &first)), json(&cold));
    assert_eq!(json(&run(&root, &first)), json(&cold), "from memory");
    let warm = DiscoverCache::in_dir(&cache_dir);
    assert_eq!(json(&run(&root, &warm)), json(&cold), "from the file");
    let stats = warm.take_stats();
    assert_eq!((stats.hits, stats.parsed), (4, 1), "only the unparseable one is tried again: {stats:?}");
    fs::remove_dir_all(&at).ok();
}

#[test]
fn a_locked_db_never_blocks() {
    let at = scratch("locked");
    let (root, files) = two_sessions(&at);
    let cache_dir = at.join("cache");
    run(&root, &DiscoverCache::in_dir(&cache_dir));
    append_keeping_mtime(&files[1], &user(uuid(10), Some(uuid(3)), "more b", None));

    let holder = db(&cache_dir);
    holder.execute_batch("begin exclusive").unwrap();
    let cache = DiscoverCache::in_dir(&cache_dir);
    let start = Instant::now();
    let d = run(&root, &cache);
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    assert_eq!(json(&d), json(&run(&root, &DiscoverCache::in_memory())));
    let stats = cache.take_stats();
    assert!(stats.write_deferred && stats.written == 0, "{stats:?}");

    holder.execute_batch("commit").unwrap();
    run(&root, &cache);
    assert_eq!(cache.take_stats().written, 1, "the deferred row is written once the file is free");
    fs::remove_dir_all(&at).ok();
}

#[test]
fn an_unusable_cache_dir_is_memory_only() {
    let at = scratch("unusable");
    let (root, _) = two_sessions(&at);
    let not_a_dir = at.join("cache");
    fs::write(&not_a_dir, "a file").unwrap();
    let cache = DiscoverCache::in_dir(&not_a_dir);
    let d = run(&root, &cache);
    assert_eq!(json(&d), json(&run(&root, &DiscoverCache::in_memory())));
    assert!(cache.take_stats().disabled);
    run(&root, &cache);
    assert_eq!(cache.take_stats().hits, 2, "the memory cache still serves polls");
    fs::remove_dir_all(&at).ok();
}

#[test]
fn the_schema_is_pinned_to_its_version() {
    let hash = SCHEMA_SQL_HASH;
    let actual = sql::SCHEMA.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    assert_eq!(
        (SCHEMA_VERSION, actual),
        (5, hash),
        "schema SQL changed: bump SCHEMA_VERSION and update SCHEMA_SQL_HASH in discover_cache/tests.rs"
    );
}

const SCHEMA_SQL_HASH: u64 = 0xedb9_2178_c79d_eace;

/// A bulk delete of transcripts sends thousands of paths through these in one transaction; a table scan each would
/// stall discovery for seconds.
#[test]
fn per_row_deletes_use_an_index() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(sql::SCHEMA).unwrap();
    for statement in [sql::DELETE_GONE, sql::DELETE_DIR] {
        let plan: Vec<String> = conn
            .prepare(&format!("explain query plan {statement}"))
            .unwrap()
            .query_map(["x"], |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!plan.iter().any(|step| step.starts_with("SCAN claude_files")), "{statement}: {plan:?}; index the column it filters on");
    }
}

/// Every module the fingerprinted sources take from is fingerprinted too, or listed here with why it need not be.
#[test]
fn the_parser_fingerprint_covers_what_the_parse_imports() {
    const NOT_FINGERPRINTED: &[(&str, &str)] = &[
        ("src/session/render.rs", "summary.rs takes only the Heading struct from it"),
        ("src/store/mod.rs", "Provider and Found: names, not parsing"),
        ("src/store/discover_cache/mod.rs", "the cache's own types; their stored form is codec.rs"),
        ("src/store/par.rs", "runs the parse, in order, without changing it"),
        ("src/store/codex/mod.rs", "paths.rs resolves Codex ids with it; no Claude Code line is parsed there"),
        ("src/store/opencode/mod.rs", "paths.rs names OpenCode sessions with it; no Claude Code line is parsed there"),
    ];
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let build = fs::read_to_string(crate_dir.join("build.rs")).unwrap();
    let listed: Vec<String> = build.lines().filter_map(|l| l.trim().strip_prefix('"')?.strip_suffix("\",")).map(String::from).collect();
    assert!(listed.len() > 5, "build.rs SOURCES not found: {listed:?}");
    let mut missing = Vec::new();
    for src in &listed {
        let text = fs::read_to_string(crate_dir.join(src)).unwrap();
        let prod = text.split("#[cfg(test)]").next().unwrap();
        let here = Path::new(src).parent().unwrap();
        for (prefix, name) in modules_named(prod) {
            let base = match prefix {
                "super" => here.to_path_buf(),
                "crate::session" => PathBuf::from("src/session"),
                _ => PathBuf::from("src/store"),
            };
            let file = [base.join(format!("{name}.rs")), base.join(name).join("mod.rs")]
                .into_iter()
                .find(|f| crate_dir.join(f).exists())
                .unwrap_or_else(|| base.join("mod.rs"));
            let file = file.to_str().unwrap().to_string();
            if !listed.contains(&file) && !NOT_FINGERPRINTED.iter().any(|(f, _)| *f == file) && !missing.contains(&file) {
                missing.push(file);
            }
        }
    }
    assert!(missing.is_empty(), "add {missing:?} to SOURCES in crates/core/build.rs, or to NOT_FINGERPRINTED with why");
}

/// The modules `text` takes from `super`, `crate::session` and `crate::store`, as (prefix, module), nested `use`
/// groups included.
fn modules_named(text: &str) -> Vec<(&str, &str)> {
    let prefix = regex::Regex::new(r"\b(super|crate::session|crate::store)::").unwrap();
    let mut out = Vec::new();
    for cap in prefix.captures_iter(text) {
        let rest = &text[cap.get(0).unwrap().end()..];
        let items = match rest.strip_prefix('{') {
            Some(group) => top_level_items(group),
            None => vec![&rest[..rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len())]],
        };
        let names = items.into_iter().map(|item| item.trim().split("::").next().unwrap().trim());
        out.extend(names.filter(|n| n.starts_with(|c: char| c.is_ascii_lowercase())).map(|n| (cap.get(1).unwrap().as_str(), n)));
    }
    out
}

/// The comma-separated items of a `use` group, given the text after its `{`; a nested group stays inside its item.
fn top_level_items(group: &str) -> Vec<&str> {
    let (mut depth, mut start, mut items) = (0usize, 0, Vec::new());
    for (i, c) in group.char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth == 0 => {
                items.push(&group[start..i]);
                break;
            }
            '}' => depth -= 1,
            ',' if depth == 0 => {
                items.push(&group[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items
}

#[test]
fn a_module_after_a_nested_use_group_is_seen() {
    let text = "use super::{\n    lineage::{self, SessionUuids},\n    par,\n};\nuse crate::store::paths::projects_dir;\nlet t = Stamp::of(&m);";
    assert_eq!(modules_named(text), [("super", "lineage"), ("super", "par"), ("crate::store", "paths")]);
}

fn arb_text() -> impl Strategy<Value = Option<String>> {
    prop_oneof![Just(None), Just(Some(String::new())), ".{0,12}".prop_map(Some)]
}

fn arb_time() -> impl Strategy<Value = SystemTime> {
    (-2_000_000_000_000_000_000i64..4_000_000_000_000_000_000).prop_map(codec::from_ns)
}

proptest! {
    /// A row decodes to exactly the entry that was written, with the fields that are not stored rebuilt.
    #[test]
    fn an_entry_round_trips_through_its_row(
        texts in proptest::collection::vec(arb_text(), 10),
        label in ".{0,12}",
        title in ".{0,12}",
        has_generated_title: bool,
        mtime in arb_time(),
        last_event in proptest::option::of(arb_time()),
        awaiting_input: bool,
        total_tokens: u64,
        len: u64,
        head in proptest::option::of(any::<u128>()),
        uuids in proptest::collection::vec(any::<u128>(), 0..20),
        tools in proptest::collection::hash_map(".{0,8}", 0usize..1 << 40, 0..5),
        derived in proptest::option::of((any::<u128>(), proptest::collection::vec(any::<u128>(), 0..6), proptest::collection::vec((any::<u32>(), arb_text()), 0..4), proptest::option::of(0u32..u32::MAX))),
    ) {
        let id = uuid(0x1d);
        let path = PathBuf::from(format!("/r/projects/-p/{id}.jsonl"));
        let summary = SessionSummary {
            id: id.to_string(),
            file_path: path.clone(),
            project_label: label,
            cwd: texts[0].clone(),
            git_branch: texts[1].clone(),
            title,
            has_generated_title,
            latest_prompt: texts[2].clone(),
            mtime,
            last_event_at: last_event,
            awaiting_input,
            open_asks: Vec::new(),
            total_tokens,
            model: texts[8].clone(),
            effort: texts[9].clone(),
            forked_from: texts[3].clone(),
            copied_from: None,
            copied_overlap: None,
            forked_from_message: texts[4].clone(),
            copied_from_message: None,
            fork_boundary: texts[5].clone(),
            fork_label: texts[6].clone(),
            provider: Provider::Claude,
        };
        let derived = derived.map(|(parent, messages, labels, copied_through)| DerivedFork {
            parent: Uuid::from_u128(parent),
            messages: messages.into_iter().map(Uuid::from_u128).collect(),
            labels: labels.into(),
            copied_through,
        });
        let forked = SessionUuids::names_parent(summary.forked_from.is_some(), derived.as_ref());
        let mut session_uuids = SessionUuids::new(id, head.map(Uuid::from_u128), uuids.into_iter().map(Uuid::from_u128), forked);
        session_uuids.derived = derived;
        let file = CachedFile { stamp: Stamp { len, mtime }, summary, uuids: session_uuids, tools };
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(sql::SCHEMA).unwrap();
        prop_assert_eq!(sql::write(&mut conn, "fp", &[(&path, &file)], &Default::default(), false), Ok(1));
        let mut back = sql::load(&conn, "fp", Path::new("/r/projects")).unwrap();
        prop_assert_eq!(back.len(), 1);
        let (got_path, got) = back.pop().unwrap();
        let got = got.expect("the row decodes");
        prop_assert_eq!(got_path, path);
        prop_assert_eq!(format!("{:?}", got.summary), format!("{:?}", file.summary));
        prop_assert_eq!(got.stamp, file.stamp);
        prop_assert_eq!(got.uuids, file.uuids);
        prop_assert_eq!(got.tools, file.tools);
    }
}

#[test]
fn a_damaged_row_is_a_miss_and_is_deleted() {
    let at = scratch("row");
    let (root, files) = two_sessions(&at);
    let unsorted = write(files[0].parent().unwrap(), uuid(0xc), &[user(uuid(11), None, "c", None), user(uuid(12), Some(uuid(11)), "c", None)]);
    let cache_dir = at.join("cache");
    run(&root, &DiscoverCache::in_dir(&cache_dir));
    db(&cache_dir).execute("update claude_files set uuids = x'00' where path = ?1", [files[0].to_str().unwrap()]).unwrap();
    db(&cache_dir).execute("update claude_files set title = 7, tools = 'text' where path = ?1", [files[1].to_str().unwrap()]).unwrap();
    let swapped = format!("{:032x}{:032x}", 12, 11);
    db(&cache_dir).execute(&format!("update claude_files set uuids = x'{swapped}' where path = ?1"), [unsorted.to_str().unwrap()]).unwrap();
    let cache = DiscoverCache::in_dir(&cache_dir);
    assert_eq!(json(&run(&root, &cache)), json(&run(&root, &DiscoverCache::in_memory())));
    let stats = cache.take_stats();
    assert_eq!((stats.loaded, stats.parsed, stats.written, stats.disabled), (0, 3, 3, false), "{stats:?}");
    let next = DiscoverCache::in_dir(&cache_dir);
    run(&root, &next);
    assert_eq!(next.take_stats().parsed, 0, "the damaged rows were written again");
    fs::remove_dir_all(&at).ok();
}
