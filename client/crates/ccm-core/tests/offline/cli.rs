//! `ccm-replay` as the CLI a driver, host or backend runs: a recorded trace's path, a FIFO hold and its release, a
//! `/bin/sh` wrapper where only a program path can be given, Codex's under `--strict` with its report, and the stdin
//! lines `--log` kept.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

use crate::NEVER;

#[path = "../shared/replay_copy.rs"]
pub mod replay_copy;

/// `ccm-replay`, as this binary's own CLIs start it.
pub fn replay() -> &'static str {
    static REPLAY: OnceLock<String> = OnceLock::new();
    REPLAY.get_or_init(|| path(&replay_copy::copy_of(Path::new(env!("CARGO_BIN_EXE_ccm-replay")), Path::new(env!("CARGO_TARGET_TMPDIR")))))
}

/// `tests/fixtures/claude-wire/<name>.jsonl`.
pub fn claude_trace(name: &str) -> String {
    format!("{}/tests/fixtures/claude-wire/{name}.jsonl", env!("CARGO_MANIFEST_DIR"))
}

/// `tests/fixtures/agy-wire/<name>.jsonl`.
pub fn agy_trace(name: &str) -> String {
    format!("{}/tests/fixtures/agy-wire/{name}.jsonl", env!("CARGO_MANIFEST_DIR"))
}

/// A `steps` row: `idx`, `step_type`, `status`, `error_details`, `step_payload`.
pub type AgyRow = (i64, i64, i64, Option<Vec<u8>>, Option<Vec<u8>>);

/// A database at `at` holding `rows` as agy writes them, for a replay's `--append`.
pub fn agy_steps(at: &Path, rows: &[AgyRow]) -> String {
    let db = rusqlite::Connection::open(at).unwrap_or_else(|e| panic!("{e}"));
    let schema = "CREATE TABLE steps (idx integer PRIMARY KEY, step_type integer, status integer, error_details blob, step_payload blob)";
    db.execute(schema, []).unwrap_or_else(|e| panic!("{e}"));
    for (idx, step_type, status, details, payload) in rows {
        let insert = "INSERT INTO steps (idx, step_type, status, error_details, step_payload) VALUES (?1, ?2, ?3, ?4, ?5)";
        db.execute(insert, rusqlite::params![idx, step_type, status, details, payload]).unwrap_or_else(|e| panic!("{e}"));
    }
    path(at)
}

/// `tests/fixtures/codex-wire/<name>.jsonl`.
pub fn codex_trace(name: &str) -> String {
    format!("{}/tests/fixtures/codex-wire/{name}.jsonl", env!("CARGO_MANIFEST_DIR"))
}

/// A `codex` at `at` that plays `trace` under `ccm-replay --strict`, run `n` (from 0) with `runs[n]`'s flags (the last
/// for every later run). Each run claims `<at>.run.<n>/` with `mkdir`, which only one run can win, so two runs
/// started at once never share a number; there it reports (`report`) and, once the replay exits, writes its exit
/// status (`exit`). What every run reads goes to `<at>.stdin`, its argv to `<at>.argv` and its `CODEX_HOME` to
/// `<at>.home`.
pub fn codex_replay(at: &Path, trace: &str, runs: &[Vec<String>]) -> PathBuf {
    let quoted = |flags: &[String]| -> String { flags.iter().map(|f| format!(" '{f}'")).collect() };
    let last = runs.len().saturating_sub(1);
    let cases: String = runs
        .iter()
        .enumerate()
        .map(|(n, f)| format!("  {}) set --{} \"$@\" ;;\n", if n == last { "*".into() } else { n.to_string() }, quoted(f)))
        .collect();
    // The wrapper ignores the host's SIGTERM, as the strict replay does, so it outlives the replay to note its exit.
    let body = format!(
        "echo \"$@\" > '{at}.argv'\necho \"$CODEX_HOME\" > '{at}.home'\nn=0\n\
         while ! mkdir \"{at}.run.$n\" 2>/dev/null; do n=$((n + 1)); done\n\
         case $n in\n{cases}esac\ntrap '' TERM\n\
         '{replay}' '{trace}' --strict \"{at}.run.$n/report\" --log '{at}.stdin' \"$@\"\necho $? > \"{at}.run.$n/exit\"",
        at = at.display(),
        replay = replay()
    );
    script(at, &body)
}

/// The lines a `codex_replay` at `at` read, as JSON.
pub fn codex_heard(at: &Path) -> Vec<Value> {
    logged(Path::new(&format!("{}.stdin", at.display())))
}

/// How run `n` of the `codex_replay` at `at` ended, once its replay exited: its report and exit status.
pub fn codex_run(at: &Path, n: usize) -> (String, i32) {
    let run = PathBuf::from(format!("{}.run.{n}", at.display()));
    let mut status = None;
    let ended = ccm_core::timing::poll_until(NEVER, || {
        status = std::fs::read_to_string(run.join("exit")).ok().and_then(|s| s.trim().parse().ok());
        status.is_some()
    });
    let report = std::fs::read_to_string(run.join("report")).unwrap_or_default();
    match status {
        Some(status) if ended => (report, status),
        _ => panic!("Codex run {n} at {} never exited: {report}", at.display()),
    }
}

/// Asserts the `codex_replay` at `at` ran `runs` times and each run, once exited, kept its contract and exited 0.
/// A strict replay keeps its contract only once stdin closes, so this follows the host's close or the backend's
/// shutdown.
pub fn codex_kept(at: &Path, runs: usize) {
    for n in 0..runs {
        assert_eq!(codex_run(at, n), ("kept\n".to_owned(), 0), "Codex run {n} at {}", at.display());
    }
    let more = PathBuf::from(format!("{}.run.{runs}", at.display()));
    assert!(!more.exists(), "Codex ran more than {runs} times at {}", at.display());
}

/// `trace` with each `(recorded, live)` made the test's own (a folder the trace names, an id it must hold), written
/// to `to`; an edit that finds nothing fails the test.
pub fn edited(trace: &str, swaps: &[(&str, &str)], to: &Path) -> String {
    let mut text = std::fs::read_to_string(trace).unwrap_or_else(|e| panic!("{trace}: {e}"));
    for (recorded, live) in swaps {
        assert!(text.contains(recorded), "{trace} has no `{recorded}` to edit");
        text = text.replace(recorded, live);
    }
    std::fs::write(to, text).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    path(to)
}

/// The thread process `proc` of a Codex trace opened.
pub fn codex_thread(trace: &str, proc: &str) -> String {
    let text = std::fs::read_to_string(trace).unwrap_or_else(|e| panic!("{trace}: {e}"));
    let records = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap_or_else(|e| panic!("{e}")));
    let mut opened = records
        .filter(|r| r["proc"] == proc)
        .filter_map(|r| r["msg"].pointer("/result/thread/id").and_then(Value::as_str).map(str::to_owned));
    opened.next().unwrap_or_else(|| panic!("{trace}: process {proc} opened no thread"))
}

/// The output `agy models` gave on agy 1.5.23.
pub fn agy_models() -> String {
    format!("{}/tests/fixtures/agy-wire/models-1.5.23.txt", env!("CARGO_MANIFEST_DIR"))
}

pub fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A FIFO for one hold in `dir`.
pub fn fifo(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let made = std::process::Command::new("mkfifo").arg(&path).status().unwrap_or_else(|e| panic!("mkfifo: {e}"));
    assert!(made.success());
    path
}

/// `--hold-before MATCH --release FIFO`.
pub fn hold(at: &str, fifo: &Path) -> Vec<String> {
    vec!["--hold-before".into(), at.into(), "--release".into(), path(fifo)]
}

/// A replay waiting at a hold; dropping this writes the byte that releases it. A replay that left the hold another way
/// has closed the FIFO, and the write fails unread.
pub struct Release(std::fs::File);

impl Drop for Release {
    fn drop(&mut self) {
        drop(self.0.write_all(b"\n"));
    }
}

/// Waits until the replay waits at the hold `fifo` releases: a non-blocking open fails (ENXIO) until it does, so a
/// replay that never gets there leaves no thread behind.
pub fn at_hold(fifo: &Path) -> Release {
    let mut writer = None;
    let open = || std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(fifo);
    let reached = ccm_core::timing::poll_until(NEVER, || {
        writer = open().ok();
        writer.is_some()
    });
    match writer {
        Some(writer) if reached => Release(writer),
        _ => panic!("the replay never reached its hold at {}", fifo.display()),
    }
}

/// An executable `/bin/sh` script at `at` running `body`.
pub fn script(at: &Path, body: &str) -> PathBuf {
    std::fs::write(at, format!("#!/bin/sh\n{body}\n")).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| panic!("{e}"));
    at.to_path_buf()
}

/// A script at `at` replaying `trace` with `flags` ahead of the arguments the driver gives it.
pub fn replay_script(at: &Path, trace: &str, flags: &[String]) -> PathBuf {
    let args: String = std::iter::once(trace.to_owned()).chain(flags.iter().cloned()).map(|a| format!(" '{a}'")).collect();
    script(at, &format!("exec '{}'{args} \"$@\"", replay()))
}

/// Every line `--log` kept so far, as JSON.
pub fn logged(log: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect()
}

/// The logged lines once one of them is a line `done` accepts: the replay logs a line before it acts on it, so every
/// line written ahead of that one is there too.
pub fn logged_until(log: &Path, what: &str, done: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut lines = Vec::new();
    let found = ccm_core::timing::poll_until(NEVER, || {
        lines = logged(log);
        lines.iter().any(&done)
    });
    assert!(found, "no {what} in {}: {lines:#?}", log.display());
    lines
}

/// A logged control request of `subtype`.
pub fn asked(line: &Value, subtype: &str) -> bool {
    line["type"] == "control_request" && line["request"]["subtype"] == subtype
}
